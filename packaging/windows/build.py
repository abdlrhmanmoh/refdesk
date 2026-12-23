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


def bundle_gtk(app):
    # GdkPixbuf loads these modules at runtime, not through the PE import table.
    pixbuf = Path('lib/gdk-pixbuf-2.0/2.10.0')
    loaders = sorted((PREFIX / pixbuf / 'loaders').glob('*.dll'))
    if not any('svg' in path.name for path in loaders):
        raise RuntimeError('Missing librsvg pixbuf loader')
    for path in loaders:
        copy(path, app / path.relative_to(PREFIX))
    # MSYS2 builds GdkPixbuf in relocatable mode. Require prefix-relative paths
    # for every module, never a path into the build machine's installation.
    cache = sp.check_output([BIN / 'gdk-pixbuf-query-loaders.exe', *loaders], encoding='utf-8')
    entries = {Path(json.loads(line)) for line in cache.splitlines() if line.endswith('.dll"')}
    if entries != {path.relative_to(PREFIX) for path in loaders}:
        raise RuntimeError(f'Incomplete or non-relocatable pixbuf cache:\n{cache}')
    (app / pixbuf / 'loaders.cache').write_text(cache, encoding='utf-8', newline='\n')
    bundle_dlls(app, [app / 'bin/refdesk.exe', *loaders])
    if not any((app / 'bin').glob('libgtk-4-*.dll')):
        raise RuntimeError('GTK 4 was not bundled')

    schemas = Path('share/glib-2.0/schemas')
    for path in (PREFIX / schemas).glob('org.gtk.gtk4.*.gschema.xml'):
        copy(path, app / schemas / path.name)
    sp.run([BIN / 'glib-compile-schemas.exe', '--strict', app / schemas], check=True)
    if not (app / schemas / 'gschemas.compiled').is_file():
        raise RuntimeError('Missing GTK schemas')
    for folder in ('etc/fonts', 'share/icons/Adwaita'):
        shutil.copytree(PREFIX / folder, app / folder, ignore=shutil.ignore_patterns('icon-theme.cache'))
    for file in ('share/icons/hicolor/index.theme', 'share/mime/mime.cache'):
        copy(PREFIX / file, app / file)
    icon = 'io.refdesk.Refdesk.svg'
    copy(ROOT / 'assets' / icon, app / 'share/icons/hicolor/scalable/apps' / icon)


def notices(app):
    copy(ROOT / 'LICENSE', app / 'LICENSE')
    copy(Path(__file__).with_name('README.md'), app / 'README.md')
    # Include a superset: some DLL packages keep notices in the compiler or
    # development package, not in the package that owns the DLL.
    shutil.copytree(PREFIX / 'share/licenses', app / 'share/licenses')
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
            raise RuntimeError(f'No license notice found for {dest.name}')


def main():
    if os.environ.get('MSYSTEM') != 'UCRT64' or PREFIX.name.lower() != 'ucrt64':
        raise SystemExit('Use the MSYS2 UCRT64 shell and its mingw-w64-ucrt-x86_64-python')
    os.chdir(ROOT)
    sp.run(['cargo', 'build', '--locked', '--release', '--target-dir', TARGET], check=True)
    with tempfile.TemporaryDirectory(dir=TARGET) as staging:
        app = Path(staging) / 'Refdesk'
        copy(TARGET / 'release/refdesk.exe', app / 'bin/refdesk.exe')
        bundle_gtk(app)
        notices(app)
        print(shutil.make_archive(str(TARGET / 'Refdesk-windows-x64-TEST'), 'zip', staging, app.name))


if __name__ == '__main__':
    main()
