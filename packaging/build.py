#!/usr/bin/env python3
"""Build every download side by side, on Ubuntu 24.04: the AppImage, the .deb,
the .rpm, and the portable ZIP and installer for Windows. They go to target/dist."""

from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent


def main():
    # Cargo makes the two that share the Linux program take turns.
    running = {name: subprocess.Popen([sys.executable, HERE / name / "build.py"])
               for name in ("appimage", "packages", "windows")}
    failed = [name for name, build in running.items() if build.wait()]
    if failed:
        raise SystemExit(f"Failed: {', '.join(failed)}")


if __name__ == "__main__":
    main()
