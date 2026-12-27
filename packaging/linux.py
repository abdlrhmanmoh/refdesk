"""What the AppImage, the .deb and the .rpm have in common: one program, built on
Ubuntu 24.04, and the files that go with it."""

import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tomllib

import licenses

ROOT = Path(__file__).resolve().parents[1]
APP_ID = "io.refdesk.Refdesk"
# winit, wgpu and our check for an X server open these with dlopen, so ldd on
# the binary never lists them. The same set serves X11 and native Wayland.
# libEGL, libGL and libvulkan are not here: they come with the host's GPU driver.
DLOPEN = {
    "libxkbcommon.so.0": "libxkbcommon0",
    "libxkbcommon-x11.so.0": "libxkbcommon-x11-0",
    "libXcursor.so.1": "libxcursor1",
    "libXi.so.6": "libxi6",
    "libwayland-client.so.0": "libwayland-client0",
    "libwayland-egl.so.1": "libwayland-egl1",
}


def version():
    return tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]


def target_dir():
    return Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()


def dist_dir():
    """Where all downloads go."""
    dist = target_dir() / "dist"
    dist.mkdir(parents=True, exist_ok=True)
    return dist


def check_paths(program):
    """Reject personal build paths before the program is compressed or packaged."""
    data = program.read_bytes()
    for encoding in ("utf-8", "utf-16le"):
        # The desktop client searches this shared installation directory.
        clean = data.replace("/home/linuxbrew/.linuxbrew/bin".encode(encoding), b"")
        if any(prefix.encode(encoding) in clean for prefix in ("/home/", "/Users/", "\\Users\\")):
            raise SystemExit(f"{program.name} contains a home directory path. "
                             "Rebuild with packaging/local.sh or remap the build paths.")


def build():
    """Compile the release program."""
    distro = platform.freedesktop_os_release()
    if (platform.machine(), distro["ID"], distro.get("VERSION_ID")) != ("x86_64", "ubuntu", "24.04"):
        raise SystemExit("Build on Ubuntu 24.04 x86-64 (see docs/DEVELOPMENT.md)")
    os.chdir(ROOT)
    target = target_dir()
    subprocess.run(["cargo", "build", "--release", "--locked", "--target-dir", target], check=True)
    program = target / "release/refdesk"
    check_paths(program)
    return program


def copy(source, dest, mode=0o644):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, dest)
    dest.chmod(mode)


def install(usr, binary, texts):
    """Fill `usr` as /usr of an installed Refdesk, with the licence texts in `texts`."""
    copy(binary, usr / "bin/refdesk", 0o755)
    copy(ROOT / "LICENSE", usr / "share/doc/refdesk/LICENSE")
    licenses.collect("x86_64-unknown-linux-gnu", texts)
    for ext, folder in [("svg", "icons/hicolor/scalable/apps"), ("desktop", "applications"),
                        ("xml", "mime/packages")]:
        copy(ROOT / "assets" / f"{APP_ID}.{ext}", usr / "share" / folder / f"{APP_ID}.{ext}")
    subprocess.run(["desktop-file-validate", usr / f"share/applications/{APP_ID}.desktop"], check=True)


def finish(file, dist):
    """Move a finished download to `dist`, with its checksum beside it."""
    digest = hashlib.sha256(file.read_bytes()).hexdigest()
    shutil.move(file, dist / file.name)
    (dist / f"{file.name}.sha256").write_text(f"{digest}  {file.name}\n")
    print(dist / file.name, flush=True)
