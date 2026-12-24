#!/usr/bin/env python3
"""Build the x86-64 AppImage on Ubuntu 24.04, our glibc baseline."""

import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import licenses

APP_ID = "io.refdesk.Refdesk"
# With another version, look whether license-texts/appimage-runtime still fits.
RUNTIME_URL = "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64"
RUNTIME_SHA256 = "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"
# Match host graphics drivers and the host's /etc/fonts configuration.
HOST = {"libc.so.6", "libm.so.6", "libdl.so.2", "libpthread.so.0", "librt.so.1",
        "libstdc++.so.6", "libgcc_s.so.1", "libfontconfig.so.1", "libfreetype.so.6",
        # Host Mesa needs the host's X client libraries.
        "libX11.so.6", "libX11-xcb.so.1", "libxcb.so.1"}
# Host drivers need the host's copy; AppRun uses ours only if there is none.
FALLBACK = {"libwayland-client.so.0"}
# winit, wgpu and our check for an X server open these with dlopen, so ldd on
# the binary never lists them. The same set serves X11 and native Wayland.
# libEGL, libGL and libvulkan are not here: they come with the host's GPU driver.
DLOPEN = ("libxkbcommon.so.0", "libxkbcommon-x11.so.0", "libXcursor.so.1", "libXi.so.6",
          "libwayland-client.so.0", "libwayland-egl.so.1")
SYSTEM = Path("/usr/lib/x86_64-linux-gnu")


def output(*args):
    return subprocess.check_output(args, text=True)


def copy(source, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(source, dest)


def bundle_libs(usr):
    """Copy every library the binary needs that the host cannot be trusted
    to provide, plus the notices for the packages they came from."""
    lib = usr / "lib"
    binary = usr / "bin/refdesk"
    sources = set()

    def bundle(name, source):
        # A name with a slash is the dynamic loader, which is never ours to ship.
        if name not in HOST and "/" not in name:
            source = Path(source).resolve()
            copy(source, (lib / "fallback" if name in FALLBACK else lib) / name)
            sources.add(source)

    for name in DLOPEN:
        if not (SYSTEM / name).exists():
            raise SystemExit(f"Missing library on the build host: {name}")
        bundle(name, SYSTEM / name)
    # ldd adds what the binary and each of those link against.
    for line in output("ldd", binary, *(SYSTEM / name for name in DLOPEN)).splitlines():
        if "not found" in line:
            raise SystemExit(f"Unresolved library: {line}")
        if " => " not in line:
            continue
        name, location = line.strip().split(" => ", 1)
        bundle(name, location.split()[0])

    share = usr / "share"
    packages = set()
    if sources:
        # Ubuntu packages can record either /lib or /usr/lib on merged-usr systems.
        paths = ["*" + str(path).removeprefix("/usr") for path in sorted(sources)]
        for line in output("dpkg-query", "-S", *paths).splitlines():
            packages.add(line.split(":")[0])
    for package in sorted(packages):
        notice = Path("doc") / package / "copyright"
        if (Path("/usr/share") / notice).exists():
            copy("/usr/share" / notice, share / notice)
    licenses = Path("/usr/share/common-licenses")
    if licenses.is_dir():
        shutil.copytree(licenses, share / "common-licenses")


def stage(app, binary):
    usr = app / "usr"
    copy(binary, usr / "bin/refdesk")
    copy("packaging/appimage/AppRun", app / "AppRun")
    copy("LICENSE", usr / "share/doc/refdesk/LICENSE")
    licenses.collect("x86_64-unknown-linux-gnu", usr / "share/licenses")
    shutil.copytree(licenses.TEXTS / "appimage-runtime", usr / "share/licenses/appimage-runtime")
    for ext, folder in [("svg", "icons/hicolor/scalable/apps"), ("desktop", "applications"),
                        ("xml", "mime/packages")]:
        name = f"{APP_ID}.{ext}"
        dest = usr / "share" / folder / name
        copy(Path("assets") / name, dest)
        if ext != "xml":
            (app / name).symlink_to(dest.relative_to(app))
    (app / ".DirIcon").symlink_to(f"{APP_ID}.svg")
    subprocess.run(["desktop-file-validate", app / f"{APP_ID}.desktop"], check=True)
    bundle_libs(usr)


def main():
    os.chdir(ROOT)
    distro = platform.freedesktop_os_release()
    if (platform.machine(), distro["ID"], distro.get("VERSION_ID")) != ("x86_64", "ubuntu", "24.04"):
        raise SystemExit("Build on Ubuntu 24.04 x86-64 (see DEVELOPMENT.md)")
    version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
    dist = target / "appimage"
    dist.mkdir(parents=True, exist_ok=True)
    subprocess.run(["cargo", "build", "--release", "--locked", "--target-dir", target], check=True)
    with tempfile.TemporaryDirectory(dir=dist) as tmp:
        app = Path(tmp) / "Refdesk.AppDir"
        stage(app, target / "release/refdesk")
        runtime = Path(tmp) / "runtime"
        subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", runtime, RUNTIME_URL], check=True)
        prefix = runtime.read_bytes()
        if hashlib.sha256(prefix).hexdigest() != RUNTIME_SHA256:
            raise SystemExit("AppImage runtime checksum mismatch")
        # Type 2 = a static ELF runtime followed immediately by a SquashFS image.
        image = Path(tmp) / f"Refdesk-{version}-x86_64.AppImage"
        subprocess.run(["mksquashfs", app, image, "-offset", str(len(prefix)), "-comp", "zstd",
                        "-noappend", "-all-root", "-no-progress"], check=True)
        with image.open("r+b") as f:
            f.write(prefix)
        image.chmod(0o755)
        digest = hashlib.sha256(image.read_bytes()).hexdigest()
        image.replace(dist / image.name)
        (dist / f"{image.name}.sha256").write_text(f"{digest}  {image.name}\n")
        print(dist / image.name)


if __name__ == "__main__":
    main()
