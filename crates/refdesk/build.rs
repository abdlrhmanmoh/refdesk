//! Puts the icon, the version details and the manifest into refdesk.exe.

use std::{env, path::Path};

fn main() {
    let here = env::var("CARGO_MANIFEST_DIR").unwrap();
    let icon = Path::new(&here).join("../../assets/io.refdesk.Refdesk.ico");
    let manifest = Path::new(&here).join("refdesk.exe.manifest");
    for file in [&icon, &manifest] {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    println!("cargo:rerun-if-changed=build.rs");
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
