"""Exercise the extracted portable ZIP, not the Cargo build or installed GTK."""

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


def smoke(app, work, env):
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

    with sp.Popen([app, BOARD], **options, stdin=sp.DEVNULL) as gui:
        try:
            deadline = time.monotonic() + TIMEOUT
            ipc = Path(env['REFDESK_HOME']) / 'ipc'
            # Enumerate the directory rather than stat a Windows AF_UNIX reparse point.
            while not ipc.is_dir() or 'live.sock' not in os.listdir(ipc):
                if gui.poll() is not None:
                    raise RuntimeError(f'GTK exited during startup: {gui.returncode}')
                if time.monotonic() >= deadline:
                    raise TimeoutError('No desktop socket')
                time.sleep(0.1)
            with mcp(app, options) as call:
                check(call(2, 'board_read'), 2)
            assert gui.poll() is None, 'GTK exited during live MCP check'
            print('GTK and live stdio MCP passed')
        finally:
            gui.terminate()
            gui.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('zip', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='Refdesk test ') as tmp:
        work = Path(tmp)
        with ZipFile(args.zip) as bundle:
            bundle.extractall(work)
        # Allowlist Windows variables: no MSYS2 PATH, GTK, GIO, pixbuf or XDG overrides.
        env = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'SystemDrive', 'USERPROFILE',
                                         'APPDATA', 'LOCALAPPDATA', 'PROGRAMDATA') if k in os.environ}
        windows = Path(env['SystemRoot'])
        env.update(PATH=os.pathsep.join([str(windows / 'System32'), str(windows)]),
                   TEMP=tmp, TMP=tmp, REFDESK_HOME=str(work / 'home'), GSK_RENDERER='cairo')
        smoke(work / 'Refdesk/bin/refdesk.exe', work, env)


if __name__ == '__main__':
    main()
