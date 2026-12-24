#!/usr/bin/env python3
"""Build the .deb and the .rpm on Ubuntu 24.04, from the program the AppImage has.

They need glibc 2.39: Ubuntu 24.04, Debian 13, Fedora 40, openSUSE Tumbleweed or
newer. Unlike the AppImage they use the libraries of the system.
"""

from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import linux

NAME = "refdesk"
MAINTAINER = "abdlrhmanmoh <68543007+abdlrhmanmoh@users.noreply.github.com>"
URL = "https://github.com/abdlrhmanmoh/refdesk"
SUMMARY = "Reference board and sketch canvas for artists"
DESCRIPTION = """\
Collect pictures, sketches and notes on one large board. Works offline, keeps
the original files in one project file, and needs no account. AI assistants can
work on the open board over MCP."""
# Where the texts for everything compiled into the program go.
TEXTS = f"share/doc/{NAME}/licenses"


def deb(stage, tmp, dist):
    root = tmp / "deb"
    shutil.copytree(stage, root)
    usr = root / "usr"
    # Debian looks for the licence under this name.
    (usr / f"share/doc/{NAME}/LICENSE").rename(usr / f"share/doc/{NAME}/copyright")
    # What the program links against, with the versions it needs.
    (tmp / "debian").mkdir()
    (tmp / "debian/control").write_text(f"Source: {NAME}\n\nPackage: {NAME}\nArchitecture: any\n")
    found = subprocess.check_output(["dpkg-shlibdeps", "-O", usr / "bin/refdesk"], cwd=tmp, text=True)
    depends = found.strip().removeprefix("shlibs:Depends=").split(", ")
    depends += [*linux.DLOPEN.values(), "libx11-xcb1", "libegl1"]
    size = sum(f.stat().st_size for f in usr.rglob("*") if f.is_file()) // 1024
    long = "\n".join(f" {line}" for line in DESCRIPTION.splitlines())
    control = root / "DEBIAN/control"
    control.parent.mkdir()
    control.write_text(f"""\
Package: {NAME}
Version: {linux.version()}
Architecture: amd64
Maintainer: {MAINTAINER}
Installed-Size: {size}
Depends: {", ".join(sorted(set(depends)))}
Recommends: libvulkan1, mesa-vulkan-drivers, libgl1-mesa-dri, xdg-desktop-portal
Suggests: zenity | kdialog
Section: graphics
Priority: optional
Homepage: {URL}
Description: {SUMMARY}
{long}
""")
    file = tmp / f"{NAME}_{linux.version()}_amd64.deb"
    # xz is read by every dpkg; zstd is not.
    subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", root, file], check=True)
    linux.finish(file, dist)


def rpm(stage, tmp, dist):
    spec = tmp / f"{NAME}.spec"
    # `()(64bit)` names a library in the same way on Fedora and openSUSE.
    libraries = [*linux.DLOPEN, "libX11-xcb.so.1", "libEGL.so.1"]
    requires = "\n".join(f"Requires: {library}()(64bit)" for library in libraries)
    spec.write_text(f"""\
Name: {NAME}
Version: {linux.version()}
Release: 1
Summary: {SUMMARY}
License: MIT
URL: {URL}
{requires}
Recommends: libvulkan.so.1()(64bit)
Recommends: mesa-dri-drivers
Recommends: mesa-vulkan-drivers
Recommends: xdg-desktop-portal

%description
{DESCRIPTION}

%install
cp -a {stage}/. %{{buildroot}}/

%files
/usr/bin/refdesk
/usr/share/applications/{linux.APP_ID}.desktop
/usr/share/icons/hicolor/scalable/apps/{linux.APP_ID}.svg
/usr/share/mime/packages/{linux.APP_ID}.xml
%license /usr/share/doc/{NAME}
""")
    # The program is stripped already, and a build id link can belong to one package only.
    defines = {"_topdir": tmp / "rpm", "_build_id_links": "none", "debug_package": "%{nil}",
               "__os_install_post": "%{nil}", "_binary_payload": "w19T0.zstdio",
               "_rpmfilename": f"{NAME}-{linux.version()}-1.x86_64.rpm"}
    options = [arg for key, value in defines.items() for arg in ("--define", f"{key} {value}")]
    subprocess.run(["rpmbuild", "-bb", "--target", "x86_64-linux", *options, spec], check=True)
    linux.finish(tmp / "rpm/RPMS" / defines["_rpmfilename"], dist)


def main():
    os.umask(0o022)
    binary = linux.build()
    dist = linux.dist_dir()
    with tempfile.TemporaryDirectory(dir=dist) as folder:
        tmp = Path(folder)
        stage = tmp / "stage"
        linux.install(stage / "usr", binary, stage / "usr" / TEXTS)
        with ThreadPoolExecutor() as pool:
            for done in [pool.submit(make, stage, tmp, dist) for make in (deb, rpm)]:
                done.result()


if __name__ == "__main__":
    main()
