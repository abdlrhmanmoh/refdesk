//! Whether the system is light or dark. egui knows on Windows and macOS. On Linux
//! the desktop portal is asked, which every desktop answers in the same way.

use egui::{Context, Theme};

/// What the system has now, or `None` where it does not say.
pub fn theme(ctx: &Context) -> Option<Theme> {
    #[cfg(target_os = "linux")]
    if let Some(theme) = portal::said() {
        return Some(theme);
    }
    ctx.system_theme()
}

/// From now on `theme` is what the system says, and the window is woken when that
/// changes. Never waits for the answer.
pub fn follow(ctx: &Context) {
    #[cfg(target_os = "linux")]
    portal::follow(Some(ctx));
    #[cfg(not(target_os = "linux"))]
    let _ = ctx;
}

/// Ask before there is a window, so that it has its colors from the start.
pub fn ask() {
    #[cfg(target_os = "linux")]
    portal::follow(None);
}

#[cfg(target_os = "linux")]
mod portal {
    use egui::{Context, Theme};
    use std::sync::{
        Once, OnceLock,
        atomic::{AtomicU32, Ordering},
    };
    use zbus::{
        blocking::{Connection, Proxy},
        zvariant::{OwnedValue, Value},
    };

    const GROUP: &str = "org.freedesktop.appearance";
    const KEY: &str = "color-scheme";

    /// The number the desktop said last.
    static SAID: AtomicU32 = AtomicU32::new(0);
    static WINDOW: OnceLock<Context> = OnceLock::new();

    pub(super) fn said() -> Option<Theme> {
        match SAID.load(Ordering::SeqCst) {
            1 => Some(Theme::Dark),
            2 => Some(Theme::Light),
            // No preference, or no answer.
            _ => None,
        }
    }

    pub(super) fn follow(ctx: Option<&Context>) {
        static ONCE: Once = Once::new();
        // Never the desktop of whoever runs the tests.
        if cfg!(test) {
            return;
        }
        if let Some(ctx) = ctx {
            WINDOW.get_or_init(|| ctx.clone());
        }
        ONCE.call_once(|| {
            std::thread::spawn(|| {
                let hear = |scheme| {
                    if SAID.swap(scheme, Ordering::SeqCst) != scheme
                        && let Some(window) = WINDOW.get()
                    {
                        window.request_repaint();
                    }
                };
                // Without a portal it stays at what egui knows.
                let _ = Connection::session().and_then(|bus| listen(&bus, hear));
            });
        });
    }

    /// Tell `hear` the color scheme now and whenever it changes. It sleeps in
    /// between: the bus only passes on the changes of this one setting.
    fn listen(bus: &Connection, hear: impl Fn(u32)) -> zbus::Result<()> {
        let settings = Proxy::new(
            bus,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )?;
        // Before reading, so that no change falls in between.
        let changes =
            settings.receive_signal_with_args("SettingChanged", &[(0, GROUP), (1, KEY)])?;
        // Older portals only know `Read`.
        let now: zbus::Result<OwnedValue> = settings
            .call("ReadOne", &(GROUP, KEY))
            .or_else(|_| settings.call("Read", &(GROUP, KEY)));
        if let Ok(now) = now {
            hear(number(&now));
        }
        for change in changes {
            let body = change.body();
            if let Ok((GROUP, KEY, value)) = body.deserialize::<(&str, &str, Value<'_>)>() {
                hear(number(&value));
            }
        }
        Ok(())
    }

    /// `Read` wraps its answer once more than `ReadOne`.
    fn number(value: &Value<'_>) -> u32 {
        match value {
            Value::Value(inner) => number(inner),
            Value::U32(n) => *n,
            _ => 0,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{os::unix::net::UnixStream, sync::mpsc, thread, time::Duration};
        use zbus::blocking::connection::Builder;

        /// A portal; an `old` one does not know `ReadOne`.
        struct Portal {
            old: bool,
        }

        #[zbus::interface(name = "org.freedesktop.portal.Settings")]
        impl Portal {
            fn read_one(&self, group: &str, key: &str) -> zbus::fdo::Result<Value<'static>> {
                assert_eq!((group, key), (GROUP, KEY));
                match self.old {
                    true => Err(zbus::fdo::Error::UnknownMethod("ReadOne".into())),
                    false => Ok(Value::U32(2)),
                }
            }
            fn read(&self, group: &str, key: &str) -> Value<'static> {
                assert_eq!((group, key), (GROUP, KEY));
                Value::Value(Box::new(Value::U32(2)))
            }
            #[zbus(signal)]
            async fn setting_changed(
                emitter: &zbus::object_server::SignalEmitter<'_>,
                group: &str,
                key: &str,
                value: Value<'_>,
            ) -> zbus::Result<()>;
        }

        #[test]
        fn the_portal_is_read_and_followed() {
            for old in [false, true] {
                let (ours, theirs) = UnixStream::pair().unwrap();
                let portal = thread::spawn(move || {
                    Builder::async_io_unix_stream(theirs)
                        .server(zbus::Guid::generate())
                        .unwrap()
                        .p2p()
                        .serve_at("/org/freedesktop/portal/desktop", Portal { old })
                        .unwrap()
                        .build()
                        .unwrap()
                });
                let bus = Builder::async_io_unix_stream(ours).p2p().build().unwrap();
                let portal = portal.join().unwrap();
                let (tell, heard) = mpsc::channel();
                thread::spawn(move || listen(&bus, |scheme| tell.send(scheme).unwrap()));
                let next = || heard.recv_timeout(Duration::from_secs(20)).unwrap();
                assert_eq!(next(), 2, "old: {old}");
                for (key, scheme) in [("contrast", 7_u32), (KEY, 1), (KEY, 0)] {
                    portal
                        .emit_signal(
                            None::<&str>,
                            "/org/freedesktop/portal/desktop",
                            "org.freedesktop.portal.Settings",
                            "SettingChanged",
                            &(GROUP, key, Value::U32(scheme)),
                        )
                        .unwrap();
                }
                assert_eq!([next(), next()], [1, 0]);
            }
        }
    }
}
