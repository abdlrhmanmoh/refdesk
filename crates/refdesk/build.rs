//! Puts the icon, the version details and the manifest into refdesk.exe, and the
//! commit into every release build.

use std::{env, fs, path::Path};

/// The commit that is built, by its first letters. Read from the files, as Git may
/// be missing or refuse a folder of someone else. None of it matters elsewhere.
fn commit(repo: &Path) -> Option<String> {
    let git = repo.join(".git");
    let head = git.join("HEAD");
    println!("cargo:rerun-if-changed={}", head.display());
    let head = fs::read_to_string(head).ok()?;
    let id = match head.trim().strip_prefix("ref: ") {
        None => head,
        Some(name) => {
            println!("cargo:rerun-if-changed={}", git.join(name).display());
            fs::read_to_string(git.join(name)).ok()?
        }
    };
    id.get(..7).map(str::to_owned)
}

fn main() {
    let here = env::var("CARGO_MANIFEST_DIR").unwrap();
    let icon = Path::new(&here).join("../../assets/io.refdesk.Refdesk.ico");
    let manifest = Path::new(&here).join("refdesk.exe.manifest");
    for file in [&icon, &manifest] {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    println!("cargo:rerun-if-changed=build.rs");
    // Not while developing: every commit would build the program again.
    let release = env::var("PROFILE").as_deref() == Ok("release");
    let mut version = env::var("CARGO_PKG_VERSION").unwrap();
    if release && let Some(commit) = commit(&Path::new(&here).join("../..")) {
        version += &format!(" ({commit})");
    }
    println!("cargo:rustc-env=REFDESK_VERSION={version}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    winresource::WindowsResource::new()
        .set_icon(icon.to_str().unwrap())
        .set_manifest_file(manifest.to_str().unwrap())
        // The task manager and “Open with” show the description as the name.
        .set("FileDescription", "Refdesk")
        .set("ProductName", "Refdesk")
        .set("LegalCopyright", "MIT license")
        .compile_for("refdesk")
        .expect("the resources of refdesk.exe");
}
