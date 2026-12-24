"""Test a Windows download as a person would use it, on Windows with any Python:

    python packaging/windows/smoke.py Refdesk-VERSION-windows-x64-portable.zip
    python packaging/windows/smoke.py Refdesk-VERSION-windows-x64-setup.exe

The installer is run for real, for the current user, and removed again. It stops
if Refdesk is installed already.
"""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
from threading import Timer
import time
from zipfile import ZipFile

try:
    import winreg
except ImportError:
    raise SystemExit('Run this on Windows')

IMAGE = Path(__file__).resolve().parents[2] / 'examples/camera.png'
BOARD = 'Packed board.refdesk'
TIMEOUT = 45


@contextmanager
def mcp(app, options, *args):
    def request(method, params, rid=None):
        message = dict(jsonrpc='2.0', method=method, params=params)
        if rid is not None:
            message['id'] = rid
        print(json.dumps(message), file=proc.stdin, flush=True)
        if rid is not None:
            line = proc.stdout.readline()
            if not line:
                raise RuntimeError('MCP closed stdout or timed out')
            reply = json.loads(line)
            assert reply['jsonrpc'] == '2.0' and reply['id'] == rid, reply
            assert 'result' in reply and not reply['result'].get('isError'), reply
            return reply['result']

    def call(rid, name, **arguments):
        result = request('tools/call', dict(name=name, arguments=arguments), rid)
        return json.loads(result['content'][0]['text'])

    with sp.Popen([app, 'mcp', *args], **options, stdin=sp.PIPE, stdout=sp.PIPE,
                  encoding='utf-8') as proc:
        # Bound blocking pipe reads on Windows, including an incomplete line.
        timer = Timer(TIMEOUT, proc.kill)
        timer.start()
        try:
            init = request('initialize', {
                'protocolVersion': '2025-11-25', 'capabilities': {},
                'clientInfo': {'name': 'windows-smoke', 'version': '1'},
            }, 1)
            assert init['serverInfo']['name'] == 'refdesk' and 'tools' in init['capabilities'], init
            request('notifications/initialized', {})
            yield call
            proc.stdin.close()  # Clean EOF checkpoints the packed board.
            if proc.wait(timeout=TIMEOUT):
                raise sp.CalledProcessError(proc.returncode, proc.args)
        finally:
            timer.cancel()
            if proc.poll() is None:
                proc.kill()


def check(state, strokes):
    assert state['storage'] == 'zip' and state['total'] == strokes + 1, state
    assert [item['kind'] for item in state['items']] == ['image'] + ['stroke'] * strokes, state


def smoke(app, work, env, meanwhile=None):
    options = dict(cwd=work, env=env)

    def cli(*args):
        output = sp.check_output([app, '-b', BOARD, *args, '--read'], **options, timeout=TIMEOUT)
        return json.loads(output)

    source = work / 'Test image.png'
    source.write_bytes(IMAGE.read_bytes())
    check(cli('--import', source, '--render', 'before.png'), 0)
    source.unlink()
    with mcp(app, options, '--headless', BOARD) as call:
        for i in (1, 2):
            edit = call(i + 1, 'board_edit', ops=[{
                'op': 'stroke', 'points': [[10, 10], [100, i * 50], [200, 30]],
                'color': '#ff4000', 'size': 8,
            }])
            # A separate reader must see each new ZIP while the writer still
            # has it open, not just the final checkpoint on server shutdown.
            saved = cli()
            check(saved, i)
            assert saved['revision'] == edit['revision'], saved
    final = cli('--render', 'after.png')
    check(final, 2)
    with ZipFile(work / BOARD) as packed:
        assert packed.read('images/' + final['items'][0]['asset']) == IMAGE.read_bytes()
    png = (work / 'after.png').read_bytes()
    assert png.startswith(b'\x89PNG\r\n\x1a\n') and png != (work / 'before.png').read_bytes()
    print('Import, headless MCP drawing, packed saves and PNG render passed', flush=True)

    # The window lets nobody in until the person has said so.
    home = Path(env['REFDESK_HOME'])
    home.mkdir(exist_ok=True)
    (home / 'settings.json').write_text('{"ai": true}')
    with sp.Popen([app, BOARD], **options, stdin=sp.DEVNULL) as gui:
        try:
            deadline = time.monotonic() + TIMEOUT
            ipc = Path(env['REFDESK_HOME']) / 'ipc'
            # Enumerate the directory rather than stat a Windows AF_UNIX reparse point.
            while not ipc.is_dir() or 'live.sock' not in os.listdir(ipc):
                if gui.poll() is not None:
                    raise RuntimeError(f'Refdesk exited during startup: {gui.returncode}')
                if time.monotonic() >= deadline:
                    raise TimeoutError('No desktop socket')
                time.sleep(0.1)
            with mcp(app, options) as call:
                check(call(2, 'board_read'), 2)
            if meanwhile:
                meanwhile()
            assert gui.poll() is None, 'Refdesk exited during live MCP check'
            print('Window and live stdio MCP passed')
        finally:
            gui.terminate()
            gui.wait(timeout=5)


def registry(path, name=''):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, 'Software\\' + path) as key:
            return winreg.QueryValueEx(key, name)[0]
    except FileNotFoundError:
        return None


def installer(setup, work, env):
    uninstall = r'Microsoft\Windows\CurrentVersion\Uninstall\Refdesk'
    folder = Path(env['LOCALAPPDATA'], 'Programs/Refdesk')
    menu = Path(env['APPDATA'], 'Microsoft/Windows/Start Menu/Programs/Refdesk.lnk')
    app = folder / 'bin/refdesk.exe'
    if registry(uninstall, 'UninstallString') or folder.exists():
        raise SystemExit('Refdesk is installed here already')

    def install():
        return sp.run([setup, '/S'], timeout=TIMEOUT * 4).returncode

    def while_open():
        assert install() == 2 and app.is_file(), 'It has to refuse while Refdesk is open'

    assert install() == 0 and app.is_file() and menu.is_file()
    assert registry(r'Classes\.refdesk') == 'Refdesk.Board'
    assert registry(r'Classes\Refdesk.Board\shell\open\command') == f'"{app}" "%1"'
    print('Installed', registry(uninstall, 'DisplayVersion'), flush=True)
    smoke(app, work, env, while_open)
    # An update leaves nothing of the version before, and only that.
    old, mine = folder / 'bin/old.dll', folder / 'my notes.txt'
    old.touch()
    mine.touch()
    assert install() == 0 and app.is_file() and not old.exists() and mine.exists()
    mine.unlink()
    print('Refused while open, then updated', flush=True)

    sp.run([folder / 'Uninstall.exe', '/S'], check=True)
    # The uninstaller goes on from a copy of itself.
    deadline = time.monotonic() + TIMEOUT
    while folder.exists() or menu.exists() or registry(uninstall, 'UninstallString'):
        assert time.monotonic() < deadline, f'Left behind: {[*folder.rglob("*")]}'
        time.sleep(0.2)
    assert registry(r'Classes\.refdesk') is None
    assert registry(r'Classes\Refdesk.Board\shell\open\command') is None
    assert (work / BOARD).is_file() and Path(env['REFDESK_HOME']).is_dir()
    print('Removed, with the boards left alone')


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('download', type=Path)
    download = parser.parse_args().download.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='Refdesk test ', ignore_cleanup_errors=True) as tmp:
        work = Path(tmp)
        # Allowlist Windows variables: no PATH of a developer.
        env = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'SystemDrive', 'USERPROFILE',
                                         'APPDATA', 'LOCALAPPDATA', 'PROGRAMDATA') if k in os.environ}
        windows = Path(env['SystemRoot'])
        env.update(PATH=os.pathsep.join([str(windows / 'System32'), str(windows)]),
                   TEMP=tmp, TMP=tmp, REFDESK_HOME=str(work / 'home'))
        if download.suffix == '.exe':
            installer(download, work, env)
        else:
            with ZipFile(download) as bundle:
                bundle.extractall(work)
            smoke(work / 'Refdesk/bin/refdesk.exe', work, env)


if __name__ == '__main__':
    main()
