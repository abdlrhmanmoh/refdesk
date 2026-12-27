"""Collect the licence texts of everything compiled into Refdesk, for every bundle.

A text that cannot be found stops the build. Take it from the project it belongs
to, put it in `license-texts` and name it below. To check without building:

    python3 packaging/licenses.py [TARGET [FOLDER]]
"""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TEXTS = Path(__file__).with_name('license-texts')

# Crates that are published without a licence text: the licence we use them
# under, which has to be one they offer, and its text in `license-texts`.
APACHE = ('Apache-2.0', 'Apache-2.0.txt')
UNPACKED = {
    **dict.fromkeys(['accesskit', 'accesskit_atspi_common', 'accesskit_consumer', 'accesskit_unix',
                     'accesskit_windows', 'accesskit_winit', 'ecolor', 'eframe', 'egui',
                     'egui-wgpu', 'egui-winit', 'egui_glow', 'emath', 'epaint',
                     'epaint_default_fonts', 'profiling', 'spirv'], APACHE),
    'alloc-stdlib': ('BSD-3-Clause', 'alloc-stdlib.txt'),
    'clipboard-win': ('BSL-1.0', 'BSL-1.0.txt'),
    'harfrust': ('MIT', 'harfrust.txt'),
}
# What crates, ours too, put into the program that has a licence of its own: the
# texts in the crate, or one of `license-texts`.
PARTS = {
    'epaint_default_fonts': 'fonts/*.txt',
    'refdesk': 'assets/icons/LICENSE',
    'refdesk-web': ROOT / 'crates/refdesk/assets/icons/LICENSE',
    'refdesk-cutout': 'model/LICENSE-APACHE',
    'refdesk-text': 'fonts/OFL.txt',
    # The letters of the title bar on Wayland.
    'sctk-adwaita': TEXTS / 'Cantarell.txt',
}

NOTICE = re.compile(r'licen[cs]e|copying|copyright|notice', re.IGNORECASE)
LICENSE = re.compile(r'(un)?licen[cs]e|copying', re.IGNORECASE)
CODE = {'.rs', '.toml', '.json', '.yml', '.yaml', '.py', '.sh', '.svg'}
# Not compiled into the program.
UNUSED = {'.git', '.github', 'benches', 'examples', 'target', 'tests'}
# Shorter is a pointer to a text, such as a link that Windows checked out as a file.
SHORTEST = 500


class Missing(SystemExit):
    pass


def crates(target):
    """The runtime dependency graph for the application shipped on this target."""
    app = 'refdesk-web' if target == 'wasm32-unknown-unknown' else 'refdesk'
    metadata = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--locked', '--format-version=1', '--filter-platform', target],
        cwd=ROOT))
    packages = {package['id']: package for package in metadata['packages']}
    needs = {node['id']: node['deps'] for node in metadata['resolve']['nodes']}
    pending = [id for id, package in packages.items() if package['name'] == app]
    if not pending:
        raise Missing(f'No package named {app} for {target}')
    found = set()
    while pending:
        id = pending.pop()
        if id not in found:
            found.add(id)
            # Not what only tests or build scripts need.
            pending += [need['pkg'] for need in needs[id]
                        if any(kind['kind'] is None for kind in need['dep_kinds'])]
    return sorted((packages[id] for id in found), key=lambda c: (c['name'], c['version']))


def copy(source, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, dest)


def notices(folder):
    for path in sorted(folder.rglob('*')):
        inside = path.relative_to(folder)
        if (NOTICE.search(path.name) and path.suffix not in CODE
                and not UNUSED.intersection(inside.parts) and path.is_file()):
            yield path, inside


def own_license(crate, folder):
    """The crate's own licence texts. A crate in a git repository may leave them
    to the top of it."""
    folders = [folder]
    if crate['source'].startswith('git+'):
        for at in (folder, *folder.parents):
            if (at / '.git').exists():
                folders.append(at)
                break
    for at in folders:
        named = [at / crate['license_file']] if crate['license_file'] else []
        found = [path for path in (*named, *sorted(at.iterdir()))
                 if (path in named or LICENSE.match(path.name)) and path.suffix not in CODE
                 and path.is_file() and path.stat().st_size >= SHORTEST]
        if found:
            return found
    return []


def collect_crate(crate, dest):
    folder = Path(crate['manifest_path']).parent
    name = f"{crate['name']} {crate['version']}"
    # Our own are under the LICENSE that comes with every bundle.
    if crate['source']:
        for path, inside in notices(folder):
            copy(path, dest / inside)
        found = own_license(crate, folder)
        for path in found:
            copy(path, dest / path.name)
        if not found:
            license, text = UNPACKED.get(crate['name'], (None, None))
            if license is None or license not in re.split(r'[\s()/]+', crate['license'] or ''):
                raise Missing(f"No licence text for {name} ({crate['license']}), which is in "
                              f"Refdesk. Add it to {Path(__file__).name}. "
                              f"Its source: {crate['repository']}")
            copy(TEXTS / text, dest / text)
    part = PARTS.get(crate['name'])
    if part:
        texts = sorted(folder.glob(part)) if isinstance(part, str) else [part]
        if not texts:
            raise Missing(f'No licence text for a part of {name}: {folder / part} is not there. '
                          f'See PARTS in {Path(__file__).name}.')
        for path in texts:
            inside = path.relative_to(folder) if isinstance(part, str) else path.name
            copy(path, dest / inside)


def collect(target, dest):
    """Put the texts for a build for `target` in the folder `dest`."""
    if target != 'wasm32-unknown-unknown':
        for name in ('palettes.txt', 'Apache-2.0.txt'):
            copy(TEXTS / name, dest / 'palettes' / name)
    for crate in crates(target):
        collect_crate(crate, dest / 'crates' / f"{crate['name']}-{crate['version']}")
    # The standard library, with the crates in it. MSYS2 names the folder `rustc`.
    sysroot = Path(subprocess.check_output(['rustc', '--print', 'sysroot'], text=True).strip())
    library = sorted(sysroot.glob('share/doc/rust*/COPYRIGHT-library.html'))
    if not library:
        raise Missing(f'No licence texts for the Rust standard library in {sysroot}/share/doc')
    copy(library[0], dest / 'rust' / library[0].name)


def web_archive(staging):
    """Ship the web notices together without serving dependency files as pages."""
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        copy(ROOT / 'LICENSE', folder / 'LICENSE')
        collect('wasm32-unknown-unknown', folder)
        shutil.make_archive(str(staging / 'licenses'), 'zip', folder)


def main():
    if sys.argv[1:] == ['--web']:
        web_archive(Path(os.environ['TRUNK_STAGING_DIR']))
        return
    target, folder, *_ = [*sys.argv[1:], None, None]
    targets = [target] if target else ['x86_64-unknown-linux-gnu', 'x86_64-pc-windows-gnu']
    with tempfile.TemporaryDirectory() as tmp:
        for target in targets:
            dest = Path(folder or Path(tmp) / target)
            collect(target, dest)
            print(f"{target}: texts for {len(list((dest / 'crates').iterdir()))} crates")


if __name__ == '__main__':
    main()
