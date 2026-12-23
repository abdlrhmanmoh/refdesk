//! Which runs ask for an error dialog. `zenity`, which shows rfd's message
//! dialogs on Linux, is replaced by a script that only writes down what it was
//! asked, and is the only program on PATH, so nothing can appear anywhere.
//! One test, so that no other thread forks while the script is being written.
#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn run(dir: &Path, path: &str, display: bool, args: &[&str]) -> (Output, Option<String>) {
    let record = dir.join("asked");
    let _ = fs::remove_file(&record);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_refdesk"));
    cmd.args(args)
        .current_dir(dir)
        .env_clear()
        .env("REFDESK_HOME", dir.join("home"))
        .env("PATH", dir.join(path))
        .env("RECORD", &record)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if display {
        // No server has this number.
        cmd.env("DISPLAY", ":987");
    }
    let mut child = cmd.spawn().unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            panic!("{args:?} did not end");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().unwrap();
    (out, fs::read_to_string(record).ok())
}

#[test]
fn only_the_window_on_a_display_asks_for_a_dialog() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    fs::create_dir(dir.join("fake")).unwrap();
    fs::create_dir(dir.join("none")).unwrap();
    let zenity = dir.join("fake/zenity");
    fs::write(&zenity, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$RECORD\"\n").unwrap();
    fs::set_permissions(&zenity, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.join("damaged.refdesk"), "not a board").unwrap();

    let (out, asked) = run(dir, "fake", true, &["damaged.refdesk"]);
    let asked = asked.expect("a dialog");
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Error:"));
    assert!(asked.starts_with("--no-markup\n--error\n"), "{asked}");
    assert!(
        asked.contains("damaged.refdesk is damaged or is not a Refdesk board."),
        "{asked}"
    );

    // No graphics to be had: the window itself fails.
    let (out, asked) = run(dir, "fake", true, &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let asked = asked.expect("a dialog");
    assert!(asked.contains("could not open its window"), "{asked}");

    for args in [
        &["-b", "damaged.refdesk", "--read"][..],
        &["mcp", "--headless", "damaged.refdesk"],
        &["pack", "damaged.refdesk", "out.refdesk"],
        &["unpack", "damaged.refdesk", "out"],
    ] {
        let (out, asked) = run(dir, "fake", true, args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
        assert_eq!(asked, None, "{args:?}");
    }

    // Without a display there is nobody to tell.
    let (out, asked) = run(dir, "fake", false, &["damaged.refdesk"]);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(asked, None);

    // Without zenity the error still ends the program.
    let (out, asked) = run(dir, "none", true, &["damaged.refdesk"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(asked, None);
}
