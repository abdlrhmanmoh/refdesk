"""Build the portable test ZIP with MSYS2 UCRT64's native Python."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / 'target'
PREFIX = Path(sys.executable).parent.parent
BIN = PREFIX / 'bin'


def copy(source, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, dest)


def bundle_dlls(app, roots):
    # Inspect imports rather than searching PATH (which also includes MSYS).
    system = Path(os.environ['SystemRoot']) / 'System32'
    pending = list(roots)
    while pending:
        binary = pending.pop()
        info = sp.check_output([BIN / 'objdump.exe', '-p', binary], errors='replace',
                               env=dict(os.environ, LC_ALL='C'))
        if 'pei-x86-64' not in info:
            raise RuntimeError(f'Expected an x64 Windows binary: {binary}')
        for name in re.findall(r'DLL Name:\s*(\S+)', info):
            source = BIN / name
            dest = app / 'bin' / name
            if dest.exists() or name.lower().startswith(('api-ms-', 'ext-ms-')):
                continue
            if source.is_file():
                copy(source, dest)
                pending.append(source)
            elif not (system / name).is_file():
                raise RuntimeError(f'Unresolved import: {binary.name} needs {name}')


def notices(app):
    copy(ROOT / 'LICENSE', app / 'LICENSE')
    copy(Path(__file__).with_name('README.md'), app / 'README.md')
    # Include a superset: some DLL packages keep notices in the compiler or
    # development package, not in the package that owns the DLL.
    licenses = PREFIX / 'share/licenses'
    if licenses.is_dir():
        shutil.copytree(licenses, app / 'share/licenses')
    metadata = sp.check_output(['cargo', 'metadata', '--locked', '--format-version=1',
                                '--filter-platform', 'x86_64-pc-windows-gnu'])
    for crate in json.loads(metadata)['packages']:
        if not crate['source']:
            continue
        dest = app / 'share/licenses/crates' / f"{crate['name']}-{crate['version']}"
        for file in Path(crate['manifest_path']).parent.iterdir():
            if file.is_file() and file.name.lower().startswith(('license', 'copying', 'notice')):
                copy(file, dest / file.name)
        if not dest.is_dir():
            # Several crates (egui among them) publish no notice file.
            if not crate['license']:
                raise RuntimeError(f'No license notice found for {dest.name}')
            dest.mkdir(parents=True)
            (dest / 'NOTICE.txt').write_text(
                f"{dest.name}\nLicense: {crate['license']}\n"
                f"Authors: {', '.join(crate['authors'])}\n"
                f"Source: {crate['repository']}\n", encoding='utf-8')


def main():
    if os.environ.get('MSYSTEM') != 'UCRT64' or PREFIX.name.lower() != 'ucrt64':
        raise SystemExit('Use the MSYS2 UCRT64 shell and its mingw-w64-ucrt-x86_64-python')
    os.chdir(ROOT)
    sp.run(['cargo', 'build', '--locked', '--release', '--target-dir', TARGET], check=True)
    with tempfile.TemporaryDirectory(dir=TARGET) as staging:
        app = Path(staging) / 'Refdesk'
        copy(TARGET / 'release/refdesk.exe', app / 'bin/refdesk.exe')
        # The egui/wgpu binary links little beyond the MSYS2 C++ runtime;
        # follow its PE imports and bundle whatever is not a Windows system DLL.
        bundle_dlls(app, [app / 'bin/refdesk.exe'])
        notices(app)
        print(shutil.make_archive(str(TARGET / 'Refdesk-windows-x64-TEST'), 'zip', staging, app.name))


if __name__ == '__main__':
    main()
