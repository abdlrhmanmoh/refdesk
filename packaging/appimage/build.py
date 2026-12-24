#!/usr/bin/env python3
"""Build the x86-64 AppImage on Ubuntu 24.04, our glibc baseline."""

import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import licenses
import linux
from linux import APP_ID, DLOPEN, copy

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
SYSTEM = Path("/usr/lib/x86_64-linux-gnu")


def output(*args):
    return subprocess.check_output(args, text=True)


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
    linux.install(usr, binary, usr / "share/licenses")
    copy("packaging/appimage/AppRun", app / "AppRun", 0o755)
    shutil.copytree(licenses.TEXTS / "appimage-runtime", usr / "share/licenses/appimage-runtime")
    for ext, folder in [("svg", "icons/hicolor/scalable/apps"), ("desktop", "applications")]:
        name = f"{APP_ID}.{ext}"
        (app / name).symlink_to(Path("usr/share") / folder / name)
    (app / ".DirIcon").symlink_to(f"{APP_ID}.svg")
    bundle_libs(usr)


def runtime():
    """The start of every AppImage, kept for the next build."""
    kept = linux.target_dir() / f"appimage-runtime-{RUNTIME_SHA256[:12]}"
    if not kept.exists():
        part = kept.with_suffix(".part")
        subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", part, RUNTIME_URL], check=True)
        part.replace(kept)
    found = kept.read_bytes()
    if hashlib.sha256(found).hexdigest() != RUNTIME_SHA256:
        kept.unlink()
        raise SystemExit("AppImage runtime checksum mismatch")
    return found


def main():
    binary = linux.build()
    dist = linux.dist_dir()
    with tempfile.TemporaryDirectory(dir=dist) as tmp:
        app = Path(tmp) / "Refdesk.AppDir"
        stage(app, binary)
        prefix = runtime()
        # Type 2 = a static ELF runtime followed immediately by a SquashFS image.
        image = Path(tmp) / f"Refdesk-{linux.version()}-x86_64.AppImage"
        subprocess.run(["mksquashfs", app, image, "-offset", str(len(prefix)), "-comp", "zstd",
                        "-noappend", "-all-root", "-no-progress"], check=True)
        with image.open("r+b") as f:
            f.write(prefix)
        image.chmod(0o755)
        linux.finish(image, dist)


if __name__ == "__main__":
    main()
