//! The folder that an AI app works in, by which the person tells two of the same
//! app apart. Only its name is told to the window, never the way to it.

use refdesk_engine::platform;
use std::{
    env,
    path::{Path, PathBuf},
};

/// Folders of the system, with all that is in them.
#[cfg(not(windows))]
const SYSTEM: [&str; 18] = [
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/lib",
    "/lib64",
    "/nix",
    "/opt",
    "/proc",
    "/run",
    "/sbin",
    "/snap",
    "/sys",
    "/usr",
    "/var",
    "/Applications",
    "/Library",
    "/System",
];
/// Where disks are found that are plugged in.
const DISKS: &str = "/run/media";

/// The name of the folder this process was started in, unless it says nothing of
/// the work.
pub fn name() -> Option<String> {
    let var = |name| env::var_os(name).and_then(|v| platform::canonical(Path::new(&v)).ok());
    let here = platform::canonical(&env::current_dir().ok()?).ok()?;
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let program = env::current_exe().ok();
    let program = program.and_then(|p| platform::canonical(&p).ok());
    #[cfg(windows)]
    let system = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ];
    #[cfg(windows)]
    let system: Vec<PathBuf> = system.into_iter().filter_map(var).collect();
    #[cfg(not(windows))]
    let system = SYSTEM.map(PathBuf::from);
    telling(&here, home.as_deref(), program.as_deref(), &system)
}

fn telling(
    here: &Path,
    home: Option<&Path>,
    program: Option<&Path>,
    system: &[PathBuf],
) -> Option<String> {
    let name = here.file_name()?.to_string_lossy().into_owned();
    // An installed program is in `bin`, and a portable one in its folder.
    let own = |program: &Path| program.ancestors().skip(1).take(2).any(|dir| dir == here);
    if name.starts_with('.') || program.is_some_and(own) {
        return None;
    }
    if let Some(home) = home
        && let Ok(below) = here.strip_prefix(home)
    {
        let first = below.components().next()?.as_os_str().to_string_lossy();
        let settings = first.starts_with('.') || matches!(&*first, "AppData" | "Library");
        return (!settings).then_some(name);
    }
    let system = system.iter().any(|dir| here.starts_with(dir)) && !here.starts_with(DISKS);
    // Such as /home, /tmp or /mnt.
    let top = cfg!(not(windows)) && here.parent().is_some_and(|dir| dir.parent().is_none());
    (!system && !top).then_some(name)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_of_work_is_told() {
        let told = |here: &str| {
            telling(
                Path::new(here),
                Some(Path::new("/var/home/ann")),
                Some(Path::new("/var/home/ann/Refdesk/bin/refdesk")),
                &SYSTEM.map(PathBuf::from),
            )
        };
        for (here, name) in [
            ("/var/home/ann/website", "website"),
            ("/var/home/ann/Work/my game", "my game"),
            ("/var/home/ann/web/.claude/worktrees/blue", "blue"),
            ("/mnt/data/website", "website"),
            ("/run/media/ann/USB/website", "website"),
        ] {
            assert_eq!(told(here).as_deref(), Some(name), "{here}");
        }
        for here in [
            "/",
            "/var/home/ann",
            "/var/home/ann/.config/app",
            "/var/home/ann/website/.vscode",
            "/var/home/ann/Library/Application Support/App",
            "/var/home/ann/Refdesk/bin",
            "/var/home/ann/Refdesk",
            "/var/home",
            "/usr/lib/app",
            "/opt/App",
            "/tmp",
        ] {
            assert_eq!(told(here), None, "{here}");
        }
    }
}
