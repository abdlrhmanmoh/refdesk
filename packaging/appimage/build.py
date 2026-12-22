#!/usr/bin/env python3
"""Build the x86-64 AppImage on Ubuntu 24.04, our glibc baseline."""

import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]
APP_ID = "io.refdesk.Refdesk"
RUNTIME_URL = "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64"
RUNTIME_SHA256 = "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"
# Match host graphics drivers and the host's /etc/fonts configuration.
HOST = {"libc.so.6", "libm.so.6", "libdl.so.2", "libpthread.so.0", "librt.so.1",
        "libstdc++.so.6", "libgcc_s.so.1", "libfontconfig.so.1", "libfreetype.so.6"}
# Host drivers need the host's copy; AppRun uses ours only if there is none.
FALLBACK = {"libwayland-client.so.0"}


def output(*args):
    return subprocess.check_output(args, text=True)


def copy(source, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(source, dest)


def bundle_gtk(usr):
    lib = usr / "lib"
    share = usr / "share"
    system = Path("/usr/lib/x86_64-linux-gnu")
    pixbuf = system / "gdk-pixbuf-2.0"
    svg = pixbuf / "2.10.0/loaders/libpixbufloader-svg.so"
    settings = system / "gio/modules/libdconfsettings.so"
    copy(settings, lib / "gio/modules" / settings.name)
    copy(svg, lib / svg.name)
    # A bare soname is resolved via AppRun's LD_LIBRARY_PATH. The build host's
    # absolute loader path would be wrong at the random AppImage mount point.
    cache = output(pixbuf / "gdk-pixbuf-query-loaders", svg)
    if str(svg) not in cache:
        raise SystemExit("SVG loader missing from GdkPixbuf cache")
    (lib / "loaders.cache").write_text(cache.replace(str(svg), svg.name))

    # ldd resolves transitive dependencies, but not GTK's dynamically loaded modules.
    sources = {svg, settings}
    for line in output("ldd", usr / "bin/refdesk", svg, settings).splitlines():
        if " => " not in line:
            continue
        name, location = line.strip().split(" => ", 1)
        if not location.startswith("/"):
            raise SystemExit(f"Unresolved library: {line}")
        if name not in HOST:
            source = Path(location.split()[0]).resolve()
            copy(source, (lib / "fallback" if name in FALLBACK else lib) / name)
            sources.add(source)

    schemas = share / "glib-2.0/schemas"
    for schema in Path("/usr/share/glib-2.0/schemas").glob("org.gtk.gtk4.*.gschema.xml"):
        copy(schema, schemas / schema.name)
    subprocess.run(["glib-compile-schemas", "--strict", schemas], check=True)
    theme = Path("/usr/share/icons/Adwaita")
    shutil.copytree(theme, share / "icons/Adwaita",
                    ignore=shutil.ignore_patterns("cursors", "cursor.theme", "icon-theme.cache"))
    copy("/usr/share/icons/hicolor/index.theme", share / "icons/hicolor/index.theme")
    copy("/usr/share/mime/mime.cache", share / "mime/mime.cache")

    packages = {"adwaita-icon-theme", "hicolor-icon-theme", "libgtk-4-common", "shared-mime-info"}
    # Ubuntu packages can record either /lib or /usr/lib on merged-usr systems.
    paths = ["*" + str(path).removeprefix("/usr") for path in sorted(sources)]
    for line in output("dpkg-query", "-S", *paths).splitlines():
        packages.add(line.split(":")[0])
    for package in sorted(packages):
        notice = Path("doc") / package / "copyright"
        copy("/usr/share" / notice, share / notice)
    shutil.copytree("/usr/share/common-licenses", share / "common-licenses")


def stage(app, binary):
    usr = app / "usr"
    copy(binary, usr / "bin/refdesk")
    copy("packaging/appimage/AppRun", app / "AppRun")
    copy("LICENSE", usr / "share/doc/refdesk/LICENSE")
    for ext, folder in [("svg", "icons/hicolor/scalable/apps"), ("desktop", "applications"),
                        ("xml", "mime/packages")]:
        name = f"{APP_ID}.{ext}"
        dest = usr / "share" / folder / name
        copy(Path("assets") / name, dest)
        if ext != "xml":
            (app / name).symlink_to(dest.relative_to(app))
    (app / ".DirIcon").symlink_to(f"{APP_ID}.svg")
    subprocess.run(["desktop-file-validate", app / f"{APP_ID}.desktop"], check=True)
    bundle_gtk(usr)


def main():
    os.chdir(ROOT)
    distro = platform.freedesktop_os_release()
    if (platform.machine(), distro["ID"], distro.get("VERSION_ID")) != ("x86_64", "ubuntu", "24.04"):
        raise SystemExit("Build on Ubuntu 24.04 x86-64 (see DEVELOPMENT.md)")
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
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
