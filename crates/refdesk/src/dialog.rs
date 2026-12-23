//! Telling someone who started Refdesk from an icon why there is no board.
//! Choosing the words is separate from showing them; only the window shows them.
//!
//! Why a board cannot be opened is shown in our own window (`failed`). The
//! system's dialog is for when that window cannot appear either. On Linux it
//! needs `zenity` or `kdialog`; without both, or without a display they can
//! reach, `show` returns at once.

use crate::convert::Refused;
use std::{ffi::OsString, fs, io, path::Path};

/// For a board that could not be opened.
pub fn open_message(path: &Path, error: &anyhow::Error) -> String {
    let name = if path == refdesk_engine::data_dir().join("shared") {
        "The shared board".to_owned()
    } else {
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
    };
    match error.downcast_ref::<Refused>() {
        Some(Refused::Exists(dest)) => {
            let dest = dest.file_name().unwrap_or_default().to_string_lossy();
            return format!(
                "{name} was not converted because {dest} already exists. Open {dest} instead, \
                 or rename it and open {name} again."
            );
        }
        Some(Refused::BadPur) => {
            return format!(
                "Refdesk cannot read {name}. Open it in PureRef, save it again, \
                 and then open the new file."
            );
        }
        Some(Refused::Nothing(left)) => {
            return format!(
                "Nothing in {name} could be converted: {left}. Open it in PureRef, \
                 add the pictures to the board itself, save it and try again."
            );
        }
        None => {}
    }
    // The other crates have no error types, so their words are all there is.
    let text = format!("{error:#}");
    if text.contains("already open or locked") {
        return format!(
            "{name} is already open somewhere else. Close the other Refdesk window or AI \
             session that is using it, then open it again."
        );
    }
    if text.contains("newer version of Refdesk")
        || text.contains("unsupported Refdesk container version")
    {
        return format!(
            "{name} was made by a newer version of Refdesk. Update Refdesk, then open it again."
        );
    }
    if text.contains("No board at") {
        return format!(
            "There is no board at {}. Check that it was not moved, renamed or deleted.",
            path.display()
        );
    }
    let kind = error
        .chain()
        .find_map(|e| e.downcast_ref::<io::Error>())
        .map(io::Error::kind);
    use io::ErrorKind::*;
    let sentence = match kind {
        Some(PermissionDenied | ReadOnlyFilesystem) => format!(
            "Refdesk is not allowed to write here, so it cannot open {name}. Check the \
             permissions of the board and of the folder it is in."
        ),
        Some(StorageFull | QuotaExceeded) => {
            format!("There is not enough disk space to open {name}. Free some space and try again.")
        }
        None | Some(InvalidData | UnexpectedEof) => format!(
            "{name} is damaged or is not a Refdesk board. Restore it from a copy or a backup."
        ),
        Some(_) => format!(
            "Refdesk could not read or write {name}. Check that its disk is connected \
             and try again."
        ),
    };
    format!("{sentence}\n\nDetails: {text}")
}

/// For a window that could not be started.
pub fn window_message(error: &eframe::Error) -> String {
    let sentence = match error {
        eframe::Error::Wgpu(_) => {
            "Refdesk could not start its graphics. It needs a working Vulkan or OpenGL driver; \
             software drivers count (Mesa on Linux). Install or update the graphics driver, then \
             start Refdesk again."
        }
        _ => {
            "Refdesk could not open its window. Log out and in again. If that does not help, \
             install or update the graphics driver: Refdesk needs Vulkan or OpenGL, and software \
             drivers count (Mesa on Linux)."
        }
    };
    format!("{sentence}\n\nDetails: {error}")
}

/// What kept the window from appearing, for a terminal and for `error.log` in
/// `data_dir`, which keeps the last such failure. A script that turned dialogs
/// off reads stderr and gets no file.
pub fn report(data_dir: &Path, message: &str, error: &anyhow::Error) {
    eprintln!("Error: {error:?}");
    if std::env::var_os("REFDESK_NO_DIALOG").is_some_and(|v| !v.is_empty()) {
        return;
    }
    // Best effort: the folder may be what is broken.
    let _ = fs::create_dir_all(data_dir).and_then(|()| {
        fs::write(
            data_dir.join("error.log"),
            format!("{message}\n\n{error:?}\n"),
        )
    });
}

/// Whether there is a person who could see a window or dialog.
/// `REFDESK_NO_DIALOG` is for tests and scripts, above all where no variable
/// says there is no display.
pub fn wanted(var: impl Fn(&str) -> Option<OsString>) -> bool {
    let set = |name| var(name).is_some_and(|v| !v.is_empty());
    let unix = cfg!(all(unix, not(target_os = "macos")));
    !set("REFDESK_NO_DIALOG")
        && (!unix || set("DISPLAY") || set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET"))
}

/// Show an error until it is dismissed. Never call this outside the window.
pub fn show(message: &str) {
    if wanted(|name| std::env::var_os(name)) {
        native(message);
    }
}

/// Run here and not through rfd, which knows only `zenity` for messages and
/// does not say when it is missing. KDE brings `kdialog` instead.
#[cfg(all(unix, not(target_os = "macos")))]
fn native(message: &str) {
    let zenity = [
        "--no-markup",
        "--error",
        "--title",
        "Refdesk",
        "--text",
        message,
    ];
    let kdialog = ["--title", "Refdesk", "--error", message];
    for (program, args) in [("zenity", &zenity[..]), ("kdialog", &kdialog[..])] {
        if std::process::Command::new(program)
            .args(args)
            .status()
            .is_ok()
        {
            return;
        }
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn native(message: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Refdesk")
        .set_description(message)
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open_board;
    use refdesk_engine::{archive, board::Board};
    use std::{fs, path::PathBuf};

    /// What the window would say about opening `path`.
    fn said(path: &Path) -> String {
        match open_board(path) {
            Ok(_) => panic!("{} opened", path.display()),
            Err(e) => open_message(path, &e),
        }
    }

    fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |crc, &b| {
            (0..8).fold(crc ^ u32::from(b), |c, _| {
                (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())
            })
        })
    }

    /// A packed board whose container says it is a later version.
    fn newer_container(dir: &Path) -> PathBuf {
        let path = dir.join("later.refdesk");
        let board = Board::open(dir.join("source")).unwrap();
        archive::create(&path, &board).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        let find = |bytes: &[u8], what: &[u8]| {
            let found = bytes.windows(what.len()).position(|w| w == what);
            found.unwrap()
        };
        let start = find(&bytes, b"manifest.json{") + "manifest.json".len();
        let len = find(&bytes[start..], b"\n}") + 2;
        let old = crc32(&bytes[start..start + len]).to_le_bytes();
        let version = start + find(&bytes[start..], b"refdesk-zip/1") + "refdesk-zip/".len();
        bytes[version] = b'9';
        let new = crc32(&bytes[start..start + len]).to_le_bytes();
        // In the member's own header and in the directory.
        while let Some(at) = bytes.windows(4).position(|w| w == old) {
            bytes[at..at + 4].copy_from_slice(&new);
        }
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn each_failure_to_open_says_what_is_wrong_and_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let damaged = dir.join("bad.refdesk");
        fs::write(&damaged, "not a board").unwrap();
        let message = said(&damaged);
        assert!(
            message.starts_with(
                "bad.refdesk is damaged or is not a Refdesk board. \
                 Restore it from a copy or a backup.\n\nDetails: "
            ),
            "{message}"
        );

        let folder = dir.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("board.json"), "{").unwrap();
        assert!(said(&folder).starts_with("folder is damaged"));
        fs::write(
            folder.join("board.json"),
            r#"{"format":"refdesk/3","items":[]}"#,
        )
        .unwrap();
        let newer = " was made by a newer version of Refdesk. Update Refdesk, then open it again.";
        assert_eq!(said(&folder), format!("folder{newer}"));
        assert_eq!(said(&newer_container(dir)), format!("later.refdesk{newer}"));

        let held = Board::open(dir.join("held")).unwrap();
        assert_eq!(
            said(&held.root),
            "held is already open somewhere else. Close the other Refdesk window or AI \
             session that is using it, then open it again."
        );

        let missing = dir.join("gone.refdesk");
        assert_eq!(
            said(&missing),
            format!(
                "There is no board at {}. Check that it was not moved, renamed or deleted.",
                missing.display()
            )
        );

        let pur = dir.join("old.pur");
        fs::write(&pur, "not a board").unwrap();
        assert!(said(&pur).starts_with("Refdesk cannot read old.pur. Open it in PureRef"));
        fs::write(dir.join("old.refdesk"), "").unwrap();
        assert_eq!(
            said(&pur),
            "old.pur was not converted because old.refdesk already exists. Open old.refdesk \
             instead, or rename it and open old.pur again."
        );
    }

    #[test]
    fn the_system_s_errors_are_not_called_damage() {
        let message = |kind: io::ErrorKind| {
            let error = anyhow::Error::from(io::Error::from(kind)).context("opening");
            open_message(Path::new("a.refdesk"), &error)
        };
        assert!(message(io::ErrorKind::PermissionDenied).starts_with("Refdesk is not allowed"));
        assert!(message(io::ErrorKind::StorageFull).starts_with("There is not enough disk space"));
        assert!(message(io::ErrorKind::TimedOut).starts_with("Refdesk could not read or write"));
        let shared = refdesk_engine::data_dir().join("shared");
        let locked = anyhow::anyhow!("Project is already open or locked: x");
        assert!(open_message(&shared, &locked).starts_with("The shared board is already open"));
    }

    #[test]
    fn graphics_failures_name_the_drivers() {
        let graphics = eframe::Error::Wgpu(egui_wgpu::WgpuError::NoSurfaceFormatsAvailable);
        let message = window_message(&graphics);
        assert!(
            message.contains(
                "needs a working Vulkan or OpenGL driver; software drivers count (Mesa on Linux)"
            ),
            "{message}"
        );
        let other = window_message(&eframe::Error::AppCreation("no".into()));
        assert!(other.starts_with("Refdesk could not open its window."));
    }

    #[test]
    fn a_dialog_needs_a_display_and_can_be_turned_off() {
        let with =
            |names: &'static [&str]| wanted(move |name| names.contains(&name).then(|| "1".into()));
        let needs_variable = cfg!(all(unix, not(target_os = "macos")));
        assert_eq!(with(&[]), !needs_variable);
        for display in [&["DISPLAY"], &["WAYLAND_DISPLAY"], &["WAYLAND_SOCKET"]] {
            assert!(with(display));
        }
        assert!(!with(&["DISPLAY", "REFDESK_NO_DIALOG"]));
    }
}
