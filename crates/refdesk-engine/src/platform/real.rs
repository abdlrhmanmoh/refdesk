//! Where a path given by a client really leads, and opening exactly that.
use anyhow::{Result, ensure};
use std::{
    ffi::OsString,
    fs::{self, File},
    path::{Component, Path, PathBuf, Prefix},
};

/// Links followed by hand before a path counts as going in circles.
const LINKS: usize = 40;

/// `path` without `.` and `..`, taken by the names alone, so that nothing on
/// the way is looked at. Windows shares get the form `fs::canonicalize` uses.
pub fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::UNC(server, share) => {
                    let mut name = OsString::from(r"\\?\UNC\");
                    name.push(server);
                    name.push(r"\");
                    name.push(share);
                    out.push(name);
                }
                _ => out.push(part),
            },
            Component::CurDir => {}
            Component::ParentDir => drop(out.pop()),
            Component::RootDir | Component::Normal(_) => out.push(part),
        }
    }
    out
}

/// Where the absolute `path` really is, with `..` and all links resolved and in
/// the form of `fs::canonicalize`. A path that leads nowhere gets the place
/// where its file would be, so that the caller can treat both alike.
pub fn resolve(path: &Path) -> PathBuf {
    let mut path = plain(path);
    // The names below what is there, last one first.
    let mut missing = Vec::new();
    let mut links = 0;
    let mut real = loop {
        if let Ok(real) = fs::canonicalize(&path) {
            break real;
        }
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            break path;
        };
        // `canonicalize` gives up on a link to something that is not there.
        if links < LINKS
            && let Ok(target) = fs::read_link(&path)
        {
            links += 1;
            let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
            path = plain(&dir.join(target));
            continue;
        }
        missing.push(name.to_owned());
        path = dir.to_owned();
    };
    real.extend(missing.into_iter().rev());
    real
}

/// On Windows, whether merely looking at `path` may sign in to the server it
/// names, or talk to a device. Only a path on a drive with a letter does not:
/// `\\?\GLOBALROOT\Device\Mup\server\share` is a server too.
pub fn is_remote(path: &Path) -> bool {
    matches!(path.components().next(), Some(Component::Prefix(p))
        if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

/// Open the file at `path`, which [`resolve`] returned. Fails if a link has
/// been put anywhere on the way since, so that no other file is opened.
pub fn open_resolved(path: &Path) -> Result<File> {
    // Opening a pipe or a device can do things by itself.
    ensure!(fs::symlink_metadata(path)?.is_file(), "expected a file");
    let file = open_without_links(path)?;
    ensure!(file.metadata()?.is_file(), "expected a file");
    Ok(file)
}

/// Folder by folder, each from the one before, so that there is no moment in
/// which another can take its place.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn open_without_links(path: &Path) -> Result<File> {
    use anyhow::Context;
    use rustix::fs::{Mode, OFlags, open, openat};
    let none = Mode::empty();
    let folder = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    // Enough to go through a folder that may not be listed.
    #[cfg(target_os = "linux")]
    let folder = folder | OFlags::PATH;
    let name = path.file_name().context("missing filename")?;
    let mut dir = open("/", folder, none)?;
    for part in path.parent().into_iter().flat_map(Path::components) {
        if let Component::Normal(name) = part {
            dir = openat(&dir, name, folder, none)?;
        }
    }
    // A pipe that has just taken the file's place must not hold this up.
    let file = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    Ok(openat(&dir, name, file, none)?.into())
}

/// Here the path can only be checked again once the file is open.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_without_links(path: &Path) -> Result<File> {
    use super::stamp;
    let file = File::open(path)?;
    ensure!(
        fs::canonicalize(path)? == path && stamp(&fs::metadata(path)?) == stamp(&file.metadata()?),
        "the file was replaced meanwhile"
    );
    Ok(file)
}

/// A resolved path as people write it: without the `\\?\` of Windows.
pub fn shown(path: &Path) -> String {
    dunce::simplified(path).display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_are_taken_by_name_alone() {
        for (path, is) in [
            ("/a/./b/../c", "/a/c"),
            ("/../../a", "/a"),
            ("/a/missing/../../b", "/b"),
        ] {
            assert_eq!(plain(Path::new(path)), Path::new(is), "{path}");
        }
    }

    #[test]
    fn a_missing_file_is_placed_where_it_would_be() {
        let dir = tempfile::tempdir().unwrap();
        let real = fs::canonicalize(dir.path()).unwrap();
        for (name, is) in [
            ("no.png", "no.png"),
            ("no/such/x.png", "no/such/x.png"),
            ("no/../x.png", "x.png"),
        ] {
            assert_eq!(resolve(&dir.path().join(name)), real.join(is), "{name}");
        }
        // A file is no folder, and what is said to be in it is nowhere.
        fs::write(dir.path().join("file"), "").unwrap();
        assert_eq!(resolve(&dir.path().join("file/x")), real.join("file/x"));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_also_to_nothing_and_in_circles() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let real = fs::canonicalize(dir.path()).unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir_all(at("one/two")).unwrap();
        fs::write(at("one/x.png"), "x").unwrap();
        symlink("one/two", at("folder")).unwrap();
        symlink("folder/../x.png", at("up")).unwrap();
        symlink("one/none.png", at("dangling")).unwrap();
        symlink("dangling", at("twice")).unwrap();
        symlink("circle", at("circle")).unwrap();
        assert_eq!(resolve(&at("folder/a.png")), real.join("one/two/a.png"));
        assert_eq!(resolve(&at("up")), real.join("one/x.png"));
        assert_eq!(resolve(&at("twice")), real.join("one/none.png"));
        assert_eq!(resolve(&at("circle")), real.join("circle"));
        assert!(open_resolved(&real.join("circle")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_put_in_the_way_is_not_followed() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let real = fs::canonicalize(dir.path()).unwrap();
        for name in ["mine", "theirs"] {
            fs::create_dir(real.join(name)).unwrap();
            fs::write(real.join(name).join("x"), name).unwrap();
        }
        let decided = resolve(&dir.path().join("mine/x"));
        let read =
            |path: &Path| -> Result<String> { Ok(std::io::read_to_string(open_resolved(path)?)?) };
        assert_eq!(read(&decided).unwrap(), "mine");
        // The file, and then the folder it is in.
        fs::remove_file(&decided).unwrap();
        symlink(real.join("theirs/x"), &decided).unwrap();
        assert!(read(&decided).is_err());
        assert!(open_without_links(&decided).is_err());
        fs::remove_dir_all(real.join("mine")).unwrap();
        symlink(real.join("theirs"), real.join("mine")).unwrap();
        assert_eq!(fs::read_to_string(&decided).unwrap(), "theirs");
        assert!(read(&decided).is_err());
    }

    /// Letter case, short names and slashes are settled by the system.
    #[cfg(windows)]
    #[test]
    fn a_file_has_one_name_however_it_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Picture.png");
        fs::write(&file, "x").unwrap();
        let real = resolve(&file);
        let typed = file.display().to_string();
        for written in [
            typed.to_uppercase(),
            typed.to_lowercase(),
            typed.replace('\\', "/"),
            format!(r"\\?\{typed}"),
        ] {
            assert_eq!(resolve(Path::new(&written)), real, "{written}");
        }
        assert!(open_resolved(&real).is_ok());
        assert!(!shown(&real).starts_with(r"\\?\"));
    }

    #[cfg(windows)]
    #[test]
    fn a_share_is_recognised_without_looking_at_it() {
        let share = Path::new(r"\\server\share\a\..\x.png");
        assert!(is_remote(share) && is_remote(&plain(share)));
        assert_eq!(plain(share), Path::new(r"\\?\UNC\server\share\x.png"));
        for path in [
            r"\\?\GLOBALROOT\Device\Mup\server\share\x.png",
            r"\\?\UNC\server\share\x.png",
            r"\\.\UNC\server\share\x.png",
        ] {
            assert!(is_remote(Path::new(path)), "{path}");
        }
        for path in [r"C:\x.png", r"\\?\C:\x.png"] {
            assert!(!is_remote(Path::new(path)), "{path}");
        }
    }
}
