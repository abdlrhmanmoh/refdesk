//! Always on top is a property of the current window, not the board. Read
//! the native state when the menu opens: the desktop can change it too.
use gtk::gdk;
#[cfg(any(target_os = "linux", windows))]
use gtk::prelude::*;

#[cfg(target_os = "linux")]
const ABOVE: &str = "_NET_WM_STATE_ABOVE";

// Only bind the two exported GDK functions we need. The high-level 0.10
// Win32 bindings also link private cursor/screen symbols absent from MSYS2.
#[cfg(windows)]
fn window_handle(surface: &gdk::Surface) -> Option<windows_sys::Win32::Foundation::HWND> {
    use gdk4_win32_sys::{gdk_win32_surface_get_handle, gdk_win32_surface_get_type};
    use gtk::glib::translate::from_glib;
    // SAFETY: check the backend type before casting. GTK keeps the surface
    // alive on the calling thread; neither caller retains the borrowed HWND.
    unsafe {
        if !surface
            .type_()
            .is_a(from_glib(gdk_win32_surface_get_type()))
        {
            return None;
        }
        let handle = gdk_win32_surface_get_handle(surface.as_ptr().cast());
        (handle != 0).then_some(handle as _)
    }
}

/// None means the window manager owns this control, or doesn't expose it.
pub fn active(surface: &gdk::Surface) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        use gdk4_x11::{X11Display, X11Surface, x11_get_xatom_by_name_for_display as atom};
        use x11::xlib::*;
        let window = surface.downcast_ref::<X11Surface>()?;
        let display = window.display().downcast::<X11Display>().ok()?;
        if !display.screen().supports_net_wm_hint(ABOVE) {
            return None;
        }
        // GTK 4 can leave GdkToplevelState::ABOVE unset even when the WM
        // has acknowledged it. Read the actual property, only on menu use.
        let (mut kind, mut format, mut len, mut left) = (0, 0, 0, 0);
        let mut bytes = std::ptr::null_mut();
        // SAFETY: GDK owns this live surface on the GTK thread. Xlib returns
        // 32-bit ATOM properties as an array of native unsigned longs. Only
        // inspect that type, and free the Xlib allocation before returning.
        unsafe {
            let result = XGetWindowProperty(
                display.xdisplay(),
                window.xid(),
                atom(&display, "_NET_WM_STATE"),
                0,
                256,
                False,
                XA_ATOM,
                &mut kind,
                &mut format,
                &mut len,
                &mut left,
                &mut bytes,
            );
            let active = if result != Success as i32 || left != 0 {
                None
            } else if kind == 0 {
                Some(false) // missing property: no states set
            } else if kind == XA_ATOM && format == 32 && !bytes.is_null() {
                let states = std::slice::from_raw_parts(bytes.cast::<Atom>(), len as usize);
                Some(states.contains(&atom(&display, ABOVE)))
            } else {
                None
            };
            if !bytes.is_null() {
                XFree(bytes.cast());
            }
            active
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let hwnd = window_handle(surface)?;
        // SAFETY: GTK owns the mapped window and we are on its UI thread.
        let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
        Some(style as u32 & WS_EX_TOPMOST != 0)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = surface;
        None
    }
}

#[cfg(target_os = "linux")]
pub fn set(surface: &gdk::Surface, enabled: bool) -> bool {
    use gdk4_x11::{X11Display, X11Surface, x11_get_xatom_by_name_for_display as atom};
    use x11::xlib::*;
    let Some(window) = surface.downcast_ref::<X11Surface>() else {
        return false;
    };
    let display = window.display().downcast::<X11Display>().unwrap();
    // EWMH: ask the WM to add/remove ABOVE without overwriting other states.
    let mut data = ClientMessageData::new();
    data.set_long(0, enabled.into());
    data.set_long(1, atom(&display, ABOVE) as _);
    data.set_long(3, 1); // source: application
    // SAFETY: GDK keeps the display and XID alive for this synchronous Xlib
    // call on the GTK thread. The event has the XClientMessageEvent layout.
    unsafe {
        let dpy = display.xdisplay();
        let mut event = XEvent {
            client_message: XClientMessageEvent {
                type_: ClientMessage,
                serial: 0,
                send_event: True,
                display: dpy,
                window: window.xid(),
                message_type: atom(&display, "_NET_WM_STATE"),
                format: 32,
                data,
            },
        };
        XSendEvent(
            dpy,
            display.xrootwindow(),
            False,
            SubstructureRedirectMask | SubstructureNotifyMask,
            &mut event,
        ) != 0
    }
}

#[cfg(windows)]
pub fn set(surface: &gdk::Surface, enabled: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let Some(hwnd) = window_handle(surface) else {
        return false;
    };
    let order = if enabled {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: use GTK's live window handle on its UI thread. Change only the
    // stacking order, not the size, position or keyboard focus.
    unsafe {
        SetWindowPos(
            hwnd,
            order,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        ) != 0
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn set(_: &gdk::Surface, _: bool) -> bool {
    false
}

pub fn help() -> &'static str {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop
        .split(':')
        .any(|d| d.eq_ignore_ascii_case("umbriel"))
    {
        "With Refdesk focused, press Mod+P (Umbriel’s default) to pin or unpin this window. If you changed the shortcut, use the one assigned to window-toggle-pinned."
    } else if cfg!(target_os = "linux") {
        "Your desktop controls window stacking. Right-click the title bar and look for Always on Top or Keep Above Others. If your desktop supports window rules, match the application ID io.refdesk.Refdesk."
    } else {
        "This window doesn’t support pinning from Refdesk. Check whether your window manager offers an Always on Top option."
    }
}
