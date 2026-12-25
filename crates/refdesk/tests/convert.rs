//! PureRef conversion through the built binary: all or nothing, never over an
//! existing file, and one bad picture does not lose the board.

#[path = "../../refdesk-core/tests/hostile_input/mod.rs"]
mod hostile_input;

use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::{TempDir, tempdir};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../refdesk-pur/tests/fixtures");

fn fixture(name: &str) -> Vec<u8> {
    fs::read(Path::new(FIXTURES).join(name)).unwrap()
}

/// The fixture with its `nth` PNG given a width of 0, which cannot be decoded.
fn broken(name: &str, nth: usize) -> Vec<u8> {
    let mut bytes = fixture(name);
    let at = bytes
        .windows(8)
        .enumerate()
        .filter(|(_, w)| *w == b"\x89PNG\r\n\x1a\n")
        .nth(nth)
        .unwrap()
        .0;
    bytes[at + 16..at + 20].fill(0);
    bytes
}

fn run(dir: &TempDir, args: &[&str]) -> Output {
    command(dir, args).output().unwrap()
}

fn command(dir: &TempDir, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_refdesk"));
    command
        .args(args)
        .current_dir(dir.path())
        .env("REFDESK_HOME", dir.path().join("home"))
        .env("REFDESK_NO_DIALOG", "1")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .stdin(Stdio::null());
    command
}

fn read(dir: &TempDir, board: &str) -> (Value, String) {
    let out = run(dir, &["-b", board, "--read"]);
    assert!(out.status.success(), "{board}: {out:?}");
    (
        serde_json::from_slice(&out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn failure(dir: &TempDir, args: &[&str]) -> String {
    let out = run(dir, args);
    assert!(!out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stderr).unwrap()
}

fn names(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "home")
        .collect();
    names.sort();
    names
}

#[test]
fn a_converted_board_is_one_packed_file() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("old.pur"), fixture("v1.pur")).unwrap();
    let (state, _) = read(&dir, "old.pur");
    assert_eq!(state["total"], 1);
    assert_eq!(state["storage"], "zip");
    assert!(dir.path().join("old.refdesk").is_file());
    assert_eq!(read(&dir, "old.refdesk").0["total"], 1);
}

#[test]
fn rotated_items_make_the_board_version_2() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("turned.pur"), fixture("made1.pur")).unwrap();
    let (state, _) = read(&dir, "turned.pur");
    assert!(
        state["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["rot"].as_f64().is_some_and(|r| r != 0.))
    );
    assert_eq!(state["format"], "refdesk/2");
    assert_eq!(read(&dir, "turned.refdesk").0["format"], "refdesk/2");
    // A board without rotation stays readable by older editors.
    fs::write(dir.path().join("plain.pur"), fixture("v1.pur")).unwrap();
    assert_eq!(read(&dir, "plain.pur").0["format"], "refdesk/1");
}

#[test]
fn an_unreadable_picture_is_left_out_and_reported() {
    let dir = tempdir().unwrap();
    // The first file is shown twice, so two places on the board are lost.
    fs::write(dir.path().join("old.pur"), broken("made1.pur", 0)).unwrap();
    let (state, error) = read(&dir, "old.pur");
    assert_eq!(state["total"], 5, "{error}");
    assert!(
        error.contains(
            "Left out of the PureRef board: 2 unreadable pictures, \
             2 linked pictures (their files are not inside the board)"
        ),
        "{error}"
    );
    assert_eq!(read(&dir, "old.refdesk").0["total"], 5);
}

#[test]
fn a_failed_conversion_leaves_nothing_and_can_be_tried_again() {
    let dir = tempdir().unwrap();
    // The only thing on this board cannot be read.
    fs::write(dir.path().join("old.pur"), broken("v1.pur", 0)).unwrap();
    for _ in 0..2 {
        let error = failure(&dir, &["-b", "old.pur", "--read"]);
        assert!(error.contains("Nothing could be converted"), "{error}");
        assert_eq!(names(&dir), ["old.pur"]);
    }
    fs::write(dir.path().join("old.pur"), fixture("v1.pur")).unwrap();
    assert_eq!(read(&dir, "old.pur").0["total"], 1);
}

/// The database in it is read from a temporary file.
#[test]
fn a_conversion_leaves_no_temporary_file() {
    let dir = tempdir().unwrap();
    let mut cut = fixture("v2.pur");
    let half = cut.len() / 2;
    // Pages in the middle, so that SQLite is what finds the damage.
    cut[1000..half].fill(0xff);
    fs::write(dir.path().join("good.pur"), fixture("v2.pur")).unwrap();
    fs::write(dir.path().join("bad.pur"), cut).unwrap();
    let temp = tempdir().unwrap();
    let run = |board: &str| {
        let mut command = command(&dir, &["-b", board, "--read"]);
        let command = command.env("TMPDIR", temp.path()).env("TMP", temp.path());
        command.output().unwrap()
    };
    assert!(run("good.pur").status.success());
    assert!(!run("bad.pur").status.success());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    // No place for it is no fault of the board.
    fs::remove_dir(temp.path()).unwrap();
    #[cfg(unix)]
    {
        fs::remove_file(dir.path().join("good.refdesk")).unwrap();
        let out = run("good.pur");
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(said.contains("writing a temporary file"), "{said}");
        assert!(!said.contains("Cannot read this PureRef board"), "{said}");
    }
}

#[test]
fn a_conversion_never_overwrites() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("old.pur"), fixture("v1.pur")).unwrap();
    let taken = dir.path().join("old.refdesk");
    fs::write(&taken, "mine").unwrap();
    let error = failure(&dir, &["-b", "old.pur", "--read"]);
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(fs::read(&taken).unwrap(), b"mine");
    fs::remove_file(&taken).unwrap();
    fs::create_dir(&taken).unwrap();
    let error = failure(&dir, &["-b", "old.pur", "--read"]);
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(fs::read_dir(&taken).unwrap().count(), 0);
    #[cfg(unix)]
    {
        fs::remove_dir(&taken).unwrap();
        std::os::unix::fs::symlink("nowhere", &taken).unwrap();
        let error = failure(&dir, &["-b", "old.pur", "--read"]);
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(fs::read_link(&taken).unwrap(), Path::new("nowhere"));
        assert!(!dir.path().join("nowhere").exists());
    }
}

/// One picture that takes a while to look at, shown very many times.
#[test]
fn a_picture_shown_very_often_is_looked_at_once() {
    let png = png(&vec![0; 8 << 20]);
    let mut file = vec![0; 224];
    file[..12].copy_from_slice(b"\0\0\0\x08\x001\x00.\x001\x000");
    file.extend(&png);
    let uses = 25_000_u32;
    for id in 0..uses {
        let start = file.len();
        file.extend([0; 8]); // where it ends, filled in below
        file.extend(34_u32.to_be_bytes());
        file.extend(
            "GraphicsImageItem"
                .encode_utf16()
                .flat_map(u16::to_be_bytes),
        );
        // It has no name and no source.
        file.extend([0xff; 8]);
        file.extend([0; 8]);
        let matrix = |file: &mut Vec<u8>| {
            for value in [1., 0., 0., 0., 1., 0.] {
                file.extend(f64::to_be_bytes(value));
            }
        };
        matrix(&mut file);
        file.extend(f64::from(id).to_be_bytes());
        file.extend([0; 8 + 8]);
        file.extend(id.to_be_bytes());
        file.extend([0; 8]);
        matrix(&mut file);
        // No crop, and nothing hung on it.
        file.extend([0; 24 + 4 + 21 + 4 + 8]);
        let end = (file.len() as u64).to_be_bytes();
        file[start..start + 8].copy_from_slice(&end);
    }
    // Which picture each of them shows, after a name and some room.
    file.extend([0; 4]);
    for id in 0..uses {
        file.extend(id.to_be_bytes());
        file.extend(224_u64.to_be_bytes());
        file.extend([0; 8]);
    }
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("often.pur"), file).unwrap();
    let start = std::time::Instant::now();
    assert_eq!(read(&dir, "often.pur").0["total"], uses);
    assert!(start.elapsed().as_secs() < 15, "{:?}", start.elapsed());
}

/// A PNG of one pixel, behind a text of its own.
fn png(text: &[u8]) -> Vec<u8> {
    let part = |kind: &[u8], data: &[u8]| {
        let length = (data.len() as u32).to_be_bytes();
        [&length, kind, data, &[0; 4]].concat()
    };
    let mut png = [
        b"\x89PNG\r\n\x1a\n",
        &part(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0])[..],
        &part(b"teXt", text),
        // Stored, with the filter 0 and one black pixel.
        &part(b"IDAT", b"\x78\x01\x01\x02\0\xfd\xff\0\0\0\x02\0\x01"),
        &part(b"IEND", b""),
    ]
    .concat();
    hostile_input::mend_png(&mut png);
    png
}
