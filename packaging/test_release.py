"""Run with python3 -m unittest discover -s packaging."""

from pathlib import Path
import tempfile
import unittest
import zipfile

import licenses
import linux


class ReleaseTests(unittest.TestCase):
    def test_build_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            program = Path(tmp) / 'refdesk'
            program.write_bytes(b'\0/home/linuxbrew/.linuxbrew/bin\0/src/main.rs')
            linux.check_paths(program)
            for path in ['/home/test/.cargo/src', '/Users/test/project', r'C:\Users\test\src']:
                for encoding in ('utf-8', 'utf-16le'):
                    with self.subTest(path=path, encoding=encoding):
                        program.write_bytes(b'\0bin\0' + path.encode(encoding))
                        with self.assertRaises(SystemExit) as error:
                            linux.check_paths(program)
                        self.assertNotIn('test', str(error.exception))

    def test_desktop_credits(self):
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp)
            licenses.collect('x86_64-unknown-linux-gnu', dest)
            self.assertIn('Gruvbox', (dest / 'palettes/palettes.txt').read_text())
            self.assertTrue((dest / 'palettes/Apache-2.0.txt').is_file())

    def test_web_notices(self):
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / 'dist'
            dest.mkdir()
            licenses.web_archive(dest)
            with zipfile.ZipFile(dest / 'licenses.zip') as archive:
                names = archive.namelist()
                self.assertEqual(archive.read('LICENSE'), (licenses.ROOT / 'LICENSE').read_bytes())
                self.assertTrue(any(n.endswith('/fonts/OFL.txt') for n in names))
                self.assertTrue(any(n.startswith('crates/refdesk-web-') and n.endswith('/LICENSE')
                                    for n in names))
                self.assertTrue(any(n.startswith('crates/wasm-bindgen-') for n in names))
                self.assertFalse(any(n.startswith('crates/accesskit_windows-') for n in names))
