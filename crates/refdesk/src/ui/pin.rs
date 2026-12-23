//! Always on top. It belongs to the window and not to the board, and on Linux
//! the desktop has the last word: it can refuse, or change it by itself.

/// Whether the window is kept above the others. `None` when that is not ours
/// to change: under native Wayland, or when the window manager does not offer
/// it. `ours` is what was asked for last.
#[cfg(target_os = "linux")]
pub(super) fn state(frame: &eframe::Frame, _ours: bool) -> Option<bool> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => above(handle.window),
        RawWindowHandle::Xcb(handle) => above(handle.window.get().into()),
        _ => None,
    }
}

/// Elsewhere nobody but us changes it.
#[cfg(not(target_os = "linux"))]
pub(super) fn state(_: &eframe::Frame, ours: bool) -> Option<bool> {
    Some(ours)
}

/// Asks the X server, on a connection of our own.
#[cfg(target_os = "linux")]
fn above(window: x11_dl::xlib::Window) -> Option<bool> {
    use std::ffi::CStr;
    use x11_dl::xlib::*;

    let x = Xlib::open().ok()?;
    // SAFETY: the calls Xlib documents, on the display they return, which only
    // this thread has. `window` is the live window of the frame being drawn.
    unsafe {
        let display = (x.XOpenDisplay)(std::ptr::null());
        if display.is_null() {
            return None;
        }
        let atom = |name: &CStr| (x.XInternAtom)(display, name.as_ptr(), False);
        // A property that is not there reads as an empty list.
        let atoms = |window, property: &CStr| {
            let (mut kind, mut format, mut count, mut left) = (0, 0, 0, 0);
            let mut data = std::ptr::null_mut();
            let status = (x.XGetWindowProperty)(
                display,
                window,
                atom(property),
                0,
                1024,
                False,
                XA_ATOM,
                &mut kind,
                &mut format,
                &mut count,
                &mut left,
                &mut data,
            );
            let mut found = Vec::new();
            // Xlib hands out 32-bit values as longs, which is what an Atom is.
            if status == i32::from(Success) && kind == XA_ATOM && format == 32 && !data.is_null() {
                found = std::slice::from_raw_parts(data.cast::<Atom>(), count as usize).to_vec();
            }
            if !data.is_null() {
                (x.XFree)(data.cast());
            }
            found
        };
        let above = atom(c"_NET_WM_STATE_ABOVE");
        let root = (x.XDefaultRootWindow)(display);
        let offered = atoms(root, c"_NET_SUPPORTED").contains(&above);
        let state = offered.then(|| atoms(window, c"_NET_WM_STATE").contains(&above));
        (x.XCloseDisplay)(display);
        state
    }
}

/// How to do it when the window cannot.
pub(super) fn help() -> &'static str {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop
        .split(':')
        .any(|d| d.eq_ignore_ascii_case("umbriel"))
    {
        "With Refdesk focused, press Mod+P (Umbriel’s default) to pin or unpin this window. \
         If you changed the shortcut, use the one assigned to window-toggle-pinned."
    } else {
        "Your desktop controls which windows stay on top. Right-click the title bar and look \
         for Always on Top or Keep Above Others. If your desktop supports window rules, match \
         the application ID io.refdesk.Refdesk."
    }
}
