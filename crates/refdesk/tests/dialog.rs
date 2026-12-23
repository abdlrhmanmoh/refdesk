//! Which runs show an error, and where the window goes first. `zenity` and
//! `kdialog` are replaced by scripts that only write down what they were asked,
//! and are the only programs on PATH. The displays are a number no server has
//! and sockets of this test that hang up, so nothing can appear anywhere.
//! One test, so that no other thread forks while the scripts are being written.
#![cfg(target_os = "linux")]

use std::{
    fs,
    net::TcpListener,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::Path,
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::tempdir;

/// No server has this number.
const NO_SERVER: (&str, &str) = ("DISPLAY", ":987");

fn run(dir: &Path, path: &str, env: &[(&str, &str)], args: &[&str]) -> (Output, Option<String>) {
    let record = dir.join("asked");
    let _ = fs::remove_file(&record);
    let _ = fs::remove_file(dir.join("home/error.log"));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_refdesk"));
    cmd.args(args)
        .current_dir(dir)
        .env_clear()
        .env("REFDESK_HOME", dir.join("home"))
        .env("PATH", dir.join(path))
        .env("RECORD", &record)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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

fn script(dir: &Path, name: &str) {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    let body = format!("#!/bin/sh\nprintf '%s\\n' {name} \"$@\" > \"$RECORD\"\n");
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Counts connections and hangs up on each.
fn count<S>(mut accept: impl FnMut() -> std::io::Result<S> + Send + 'static) -> Arc<AtomicUsize> {
    let seen = Arc::new(AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || {
        while let Ok(connection) = accept() {
            count.fetch_add(1, Ordering::SeqCst);
            drop(connection);
        }
    });
    seen
}

#[test]
fn only_the_window_on_a_display_shows_an_error() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    script(&dir.join("fake"), "zenity");
    script(&dir.join("kde"), "kdialog");
    script(&dir.join("both"), "zenity");
    script(&dir.join("both"), "kdialog");
    fs::create_dir(dir.join("none")).unwrap();
    fs::write(dir.join("damaged.refdesk"), "not a board").unwrap();
    let log = || fs::read_to_string(dir.join("home/error.log")).ok();
    let stderr = |out: &Output| String::from_utf8_lossy(&out.stderr).into_owned();
    let damaged = "damaged.refdesk is damaged or is not a Refdesk board.";

    // No window of ours can appear here either, so the system's dialog is used.
    let (out, asked) = run(dir, "both", &[NO_SERVER], &["damaged.refdesk"]);
    let asked = asked.expect("a dialog");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(stderr(&out).contains("Error:"), "{out:?}");
    assert!(
        asked.starts_with("zenity\n--no-markup\n--error\n"),
        "{asked}"
    );
    assert!(asked.contains(damaged), "{asked}");
    assert!(log().unwrap().starts_with(damaged), "{:?}", log());

    let (out, asked) = run(dir, "kde", &[NO_SERVER], &["damaged.refdesk"]);
    let asked = asked.expect("a dialog");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        asked.starts_with("kdialog\n--title\nRefdesk\n--error\n"),
        "{asked}"
    );
    assert!(asked.contains(damaged), "{asked}");

    // No graphics to be had: the window itself fails.
    let (out, asked) = run(dir, "fake", &[NO_SERVER], &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let asked = asked.expect("a dialog");
    assert!(asked.contains("could not open its window"), "{asked}");
    assert!(log().unwrap().contains("could not open its window"));

    for args in [
        &["-b", "damaged.refdesk", "--read"][..],
        &["mcp", "--headless", "damaged.refdesk"],
        &["pack", "damaged.refdesk", "out.refdesk"],
        &["unpack", "damaged.refdesk", "out"],
        &["board_read"],
    ] {
        let (out, asked) = run(dir, "both", &[NO_SERVER], args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
        assert_eq!(asked, None, "{args:?}");
        assert_eq!(log(), None, "{args:?}");
    }

    // Without a display there is nobody to tell, but it is still written down.
    let (out, asked) = run(dir, "both", &[], &["damaged.refdesk"]);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(asked, None);
    assert!(log().unwrap().starts_with(damaged));

    // Without zenity and kdialog the error still ends the program.
    let (out, asked) = run(dir, "none", &[NO_SERVER], &["damaged.refdesk"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(asked, None);
    assert!(log().unwrap().starts_with(damaged));

    // Which display the window is tried on. An X server over TCP and a Wayland
    // socket that both hang up show who was asked.
    let x = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = x.local_addr().unwrap().port();
    let number = port.checked_sub(6000).expect("an ephemeral port");
    let display = format!("127.0.0.1:{number}");
    let x = count(move || x.accept());
    let socket = dir.join("wayland");
    let wayland = UnixListener::bind(&socket).unwrap();
    let wayland = count(move || wayland.accept());
    let both = [
        ("DISPLAY", display.as_str()),
        ("WAYLAND_DISPLAY", socket.to_str().unwrap()),
    ];
    let asked_since = |seen: &AtomicUsize| seen.swap(0, Ordering::SeqCst);

    // The X server does not answer: the window goes to Wayland, not nowhere.
    let (out, _) = run(dir, "fake", &both, &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(asked_since(&x) > 0, "X11 is tried first: {}", stderr(&out));
    assert!(asked_since(&wayland) > 0, "then Wayland: {}", stderr(&out));

    let mut chosen = both.to_vec();
    chosen.push(("REFDESK_WAYLAND", "1"));
    let (out, _) = run(dir, "fake", &chosen, &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(asked_since(&x), 0, "X11 is left alone");
    assert!(asked_since(&wayland) > 0, "{}", stderr(&out));
}
