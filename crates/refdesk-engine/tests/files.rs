//! What a save leaves on disk besides the content: who may read the new file,
//! and what a crashed save left beside it.
mod common;

use common::*;
use refdesk_engine::{archive, board::Board, platform};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// What a crash in the middle of saving `target` leaves behind.
fn crashed_save(target: &Path) -> PathBuf {
    platform::temp_beside(target).unwrap().keep().unwrap().1
}

#[test]
fn opening_a_packed_board_removes_only_its_own_leftovers() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    let root = board.root.clone();
    let other = dir.path().join("Other.refdesk");
    archive::create(&other, &board).unwrap();
    let mut others = Board::open(other.clone()).unwrap();
    board.edit(vec![rect(0.)], PERSON).unwrap();
    drop(board);

    let mine = crashed_save(&root);
    // The other board is open: this stands for its save in progress.
    let theirs = crashed_save(&other);
    // Names that say nothing about their board, and the person's own files.
    let kept = [
        ".refdesk-save-Ab12Cd",
        ".refdesk-save-notes",
        ".refdesk-save-0123456789abcdef-notes.txt",
        "Study.refdesk.bak",
    ]
    .map(|name| dir.path().join(name));
    for path in &kept {
        fs::write(path, "keep").unwrap();
    }
    let _board = Board::open(root).unwrap();
    assert!(!mine.exists(), "{} was left", mine.display());
    assert!(theirs.exists(), "another board's save was removed");
    for path in &kept {
        assert!(path.exists(), "{} was removed", path.display());
    }
    others.edit(vec![rect(1.)], PERSON).unwrap();
}

#[test]
fn a_board_someone_else_has_open_is_not_cleaned() {
    let dir = tempfile::tempdir().unwrap();
    let board = packed(dir.path());
    let saving = crashed_save(&board.root);
    assert!(Board::open(board.root.clone()).is_err());
    let _reader = Board::open_read_only(&board.root).unwrap();
    assert!(saving.exists());
}

#[test]
fn opening_a_folder_board_removes_its_leftovers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("folder");
    let mut board = Board::open(root.clone()).unwrap();
    board.edit(vec![rect(0.)], PERSON).unwrap();
    drop(board);
    let json = root.join("board.json");
    let document = crashed_save(&json);
    fs::create_dir_all(root.join("posters")).unwrap();
    let poster = crashed_save(&root.join("posters/3.png"));
    // A packed board somebody keeps inside the folder.
    let inside = crashed_save(&root.join("Inside.refdesk"));
    // The folder need not be Refdesk's alone, not even `posters/` in it.
    let among = crashed_save(&root.join("posters/Among.refdesk"));
    // Through `board.json`, which names the same board.
    let _board = Board::open(json).unwrap();
    assert!(!document.exists());
    assert!(!poster.exists());
    assert!(inside.exists());
    assert!(among.exists());
}

#[cfg(unix)]
mod permissions {
    use super::*;
    use refdesk_core::AssetKind;
    use refdesk_engine::versions::Versions;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().mode() & 0o7777
    }
    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    /// The mode any new file gets in `dir`, given the umask.
    fn normal(dir: &Path) -> u32 {
        let probe = dir.join("probe");
        fs::write(&probe, "").unwrap();
        let out = mode(&probe);
        fs::remove_file(probe).unwrap();
        out
    }
    fn document(board: &Board) -> PathBuf {
        if board.root.is_file() {
            board.root.clone()
        } else {
            board.root.join("board.json")
        }
    }

    fn a_save_keeps_the_mode(pack: bool) {
        let dir = tempfile::tempdir().unwrap();
        let mut board = common::board(&dir, pack);
        board.edit(vec![rect(0.)], PERSON).unwrap();
        for wanted in [0o664, 0o600, 0o640] {
            chmod(&document(&board), wanted);
            board.edit(vec![rect(1.)], PERSON).unwrap();
            board.request_save().unwrap();
            assert_eq!(mode(&document(&board)), wanted, "{wanted:o}");
        }
    }
    #[test]
    fn a_folder_save_keeps_the_mode() {
        a_save_keeps_the_mode(false);
    }
    #[test]
    fn a_packed_save_keeps_the_mode() {
        a_save_keeps_the_mode(true);
    }

    #[test]
    fn new_files_get_the_normal_mode() {
        let dir = tempfile::tempdir().unwrap();
        let normal = normal(dir.path());
        let mut board = Board::open(dir.path().join("folder")).unwrap();
        board.edit(vec![rect(0.)], PERSON).unwrap();
        assert_eq!(mode(&document(&board)), normal, "board.json");
        let video = add_media(&mut board, AssetKind::Video);
        board.storage.set_poster(video, &png(1)).unwrap();
        let poster = board.root.join(format!("posters/{video}.png"));
        assert_eq!(mode(&poster), normal, "poster");
        let packed = dir.path().join("New.refdesk");
        archive::create(&packed, &board).unwrap();
        assert_eq!(mode(&packed), normal, "packed");
    }

    #[test]
    fn a_replaced_poster_keeps_its_mode() {
        let dir = tempfile::tempdir().unwrap();
        let board = Board::open(dir.path().join("folder")).unwrap();
        board.storage.set_poster(1, &png(1)).unwrap();
        let poster = board.root.join("posters/1.png");
        chmod(&poster, 0o664);
        board.storage.set_poster(1, &png(2)).unwrap();
        assert_eq!(mode(&poster), 0o664);
    }

    #[test]
    fn earlier_versions_are_normal_files_in_a_private_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut board = common::board(&dir, false);
        board.edit(vec![rect(0.)], PERSON).unwrap();
        let versions = Versions::new(dir.path(), &board.root);
        versions.keep(&board.doc, &board.storage).unwrap();
        let folder = fs::read_dir(dir.path().join("versions"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(mode(&folder), 0o700);
        for entry in fs::read_dir(folder).unwrap() {
            assert_eq!(mode(&entry.unwrap().path()), normal(dir.path()));
        }
    }

    /// The copy of a damaged board is as private as the board was.
    #[test]
    fn a_rescue_copy_has_the_mode_of_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let mut board = packed(dir.path());
        board.edit(vec![rect(0.)], PERSON).unwrap();
        let root = board.root.clone();
        drop(board);
        rewrite_document(&root, |doc| {
            doc["items"].as_array_mut().unwrap().push(1.into())
        });
        chmod(&root, 0o640);
        let mut board = Board::open(root.clone()).unwrap();
        assert_eq!(board.lost, 1);
        board.edit(vec![rect(1.)], PERSON).unwrap();
        assert_eq!(mode(board.rescue_copy().unwrap()), 0o640);
        assert_eq!(mode(&root), 0o640);
    }

    /// A group this user is in besides the one new files get.
    #[cfg(target_os = "linux")]
    fn other_group(dir: &Path) -> Option<u32> {
        let probe = dir.join("probe");
        fs::write(&probe, "").unwrap();
        let usual = fs::metadata(&probe).unwrap().gid();
        let status = fs::read_to_string("/proc/self/status").unwrap();
        status
            .lines()
            .find_map(|l| l.strip_prefix("Groups:"))?
            .split_whitespace()
            .filter_map(|g| g.parse().ok())
            .find(|&g| g != usual && std::os::unix::fs::chown(&probe, None, Some(g)).is_ok())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_save_keeps_the_group() {
        for pack in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let Some(group) = other_group(dir.path()) else {
                eprintln!("skipped: this user has one group");
                return;
            };
            let mut board = common::board(&dir, pack);
            board.edit(vec![rect(0.)], PERSON).unwrap();
            std::os::unix::fs::chown(document(&board), None, Some(group)).unwrap();
            board.edit(vec![rect(1.)], PERSON).unwrap();
            assert_eq!(fs::metadata(document(&board)).unwrap().gid(), group);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_save_keeps_extended_attributes() {
        use rustix::fs::{XattrFlags, getxattr, setxattr};
        for pack in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut board = common::board(&dir, pack);
            board.edit(vec![rect(0.)], PERSON).unwrap();
            let file = document(&board);
            if let Err(e) = setxattr(&file, "user.xdg.tags", b"studies", XattrFlags::empty()) {
                eprintln!("skipped: no extended attributes here: {e}");
                return;
            }
            board.edit(vec![rect(1.)], PERSON).unwrap();
            board.request_save().unwrap();
            let mut value = [0; 32];
            let n = getxattr(document(&board), "user.xdg.tags", &mut value[..]).unwrap();
            assert_eq!(&value[..n], b"studies");
        }
    }

    /// An access list as Linux stores it: the owner reads and writes, and so
    /// does or does not user 65534. Written by hand, as running `setfacl` would
    /// fork while other tests hold board locks.
    #[cfg(target_os = "linux")]
    fn access_list(user: u16) -> Vec<u8> {
        let mut out = 2u32.to_le_bytes().to_vec();
        // Owner, that user, group, mask, others.
        for (tag, perm, id) in [
            (1u16, 6u16, u32::MAX),
            (2, user, 65534),
            (4, 0, u32::MAX),
            (16, user, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            out.extend(tag.to_le_bytes());
            out.extend(perm.to_le_bytes());
            out.extend(id.to_le_bytes());
        }
        out
    }

    /// An access list is kept, and one the folder would hand to every new file
    /// is not added to a board that had none.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_save_keeps_the_access_list() {
        use rustix::fs::{XattrFlags, getxattr, removexattr, setxattr};
        const ACCESS: &str = "system.posix_acl_access";
        let acl = |path: &Path| {
            let mut value = [0; 256];
            getxattr(path, ACCESS, &mut value[..])
                .ok()
                .map(|n| value[..n].to_vec())
        };
        for pack in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut board = common::board(&dir, pack);
            board.edit(vec![rect(0.)], PERSON).unwrap();
            let file = document(&board);
            if let Err(e) = setxattr(&file, ACCESS, &access_list(4), XattrFlags::empty()) {
                eprintln!("skipped: no access lists here: {e}");
                return;
            }
            let before = acl(&file);
            assert!(before.is_some());
            board.edit(vec![rect(1.)], PERSON).unwrap();
            assert_eq!(acl(&document(&board)), before);

            removexattr(document(&board), ACCESS).unwrap();
            let folder = file.parent().unwrap();
            let default = "system.posix_acl_default";
            setxattr(folder, default, &access_list(6), XattrFlags::empty()).unwrap();
            let mode = mode(&document(&board));
            board.edit(vec![rect(2.)], PERSON).unwrap();
            assert_eq!(acl(&document(&board)), None);
            assert_eq!(self::mode(&document(&board)), mode);
        }
    }
}
