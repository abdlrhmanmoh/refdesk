#!/usr/bin/env python3
"""Build the portable ZIP and the installer for Windows x64, on Linux.

Needs mingw-w64, NSIS and `rustup target add x86_64-pc-windows-gnu`. The
program is one file that uses nothing but what comes with Windows.
"""

import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import licenses
import linux
from linux import ROOT, copy

TARGET = "x86_64-pc-windows-gnu"
TOOLS = "x86_64-w64-mingw32"
HERE = Path(__file__).resolve().parent


def check_imports(program):
    """The runtime libraries of the compiler are not on a person's computer."""
    info = subprocess.check_output([f"{TOOLS}-objdump", "-p", program], text=True, errors="replace")
    names = set(re.findall(r"DLL Name:\s*(\S+)", info))
    extra = sorted(name for name in names if name.lower().startswith("lib"))
    if not names or extra:
        raise SystemExit(f"refdesk.exe needs libraries that Windows does not have: {extra}")


def text(source, dest):
    """A text for Notepad and a double click."""
    dest.write_text(source.read_text(), newline="\r\n")


def stage(app, program):
    copy(program, app / "bin/refdesk.exe")
    text(ROOT / "LICENSE", app / "LICENSE.txt")
    text(HERE / "README.txt", app / "README.txt")
    texts = app / "share/licenses"
    licenses.collect(TARGET, texts)
    # Parts of the compiler's own runtime are in the program.
    for package in ("mingw-w64-x86-64-dev", "gcc-mingw-w64-x86-64-win32"):
        copy(Path("/usr/share/doc") / package / "copyright", texts / f"{package}.txt")


def main():
    os.chdir(ROOT)
    target = linux.target_dir()
    # A folder of its own, so that this and the Linux build can run side by side.
    own = target / "windows"
    subprocess.run(["cargo", "build", "--release", "--locked", "--target", TARGET,
                    "--target-dir", own], check=True)
    program = own / TARGET / "release/refdesk.exe"
    check_imports(program)
    dist = linux.dist_dir()
    name = f"Refdesk-{linux.version()}-windows-x64"
    with tempfile.TemporaryDirectory(dir=dist) as folder:
        tmp = Path(folder)
        app = tmp / "zip/Refdesk"
        stage(app, program)
        setup = tmp / f"{name}-setup.exe"
        subprocess.run(["makensis", "-V2", "-WX", f"-DVERSION={linux.version()}", f"-DAPP={app}",
                        f"-DOUTFILE={setup}", f"-DICON={ROOT / 'assets'}/{linux.APP_ID}.ico",
                        HERE / "installer.nsi"], check=True)
        archive = shutil.make_archive(str(tmp / f"{name}-portable"), "zip", app.parent, app.name)
        linux.finish(Path(archive), dist)
        linux.finish(setup, dist)


if __name__ == "__main__":
    main()
