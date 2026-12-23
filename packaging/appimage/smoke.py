"""Linux smoke test: xvfb-run -a python3 packaging/appimage/smoke.py PATH.AppImage

Use --headless-only without a display. Defaults to X11 and Cairo; set
GDK_BACKEND and GSK_RENDERER for a different desktop. The AppImage runtime
inherits APPIMAGE_EXTRACT_AND_RUN. No installed Refdesk or fixtures required.
"""

import argparse
from contextlib import chdir, contextmanager, suppress
import json
import os
from pathlib import Path
import signal
import subprocess as sp
import tempfile
import time

BOARD = 'Smoke test.refdesk'
NOTE = 'AppImage round trip'
TIMEOUT = 30


@contextmanager
def launch(*args, gui=False):
    env = os.environ.copy()
    if not gui:
        env.pop('DISPLAY', None)
        env.pop('WAYLAND_DISPLAY', None)
    with sp.Popen(args, env=env, start_new_session=True, text=True,
                  stdin=sp.DEVNULL if gui else sp.PIPE,
                  stdout=None if gui else sp.PIPE) as proc:
        try:
            yield proc
        finally:
            # The runtime may wrap Refdesk. Stop the entire group even if the
            # launcher exited first, and reap our direct child on every path.
            with suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGTERM)
                with suppress(sp.TimeoutExpired):
                    proc.wait(timeout=2)
                os.killpg(proc.pid, signal.SIGKILL)
            proc.wait(timeout=5)


def cli(*args, data=''):
    with launch(*args) as proc:
        out, _ = proc.communicate(data, timeout=TIMEOUT)
        if proc.returncode:
            raise sp.CalledProcessError(proc.returncode, args)
        return out


def check_board(state):
    assert state['total'] == 1 and state['storage'] == 'zip', state
    item, = state['items']
    assert item['kind'] == 'note' and item['text'] == NOTE, item


def mcp(app, *args):
    def send(method, params, rid=None):
        msg = dict(jsonrpc='2.0', method=method, params=params)
        if rid is not None:
            msg['id'] = rid
        print(json.dumps(msg), file=proc.stdin, flush=True)
        if rid is not None:
            reply = json.loads(proc.stdout.readline())
            assert reply['jsonrpc'] == '2.0' and reply['id'] == rid, reply
            assert 'result' in reply and not reply['result'].get('isError'), reply
            return reply['result']

    with launch(app, 'mcp', *args) as proc:
        # Bound even a partial line, without sending a tool call before init.
        signal.alarm(TIMEOUT)
        try:
            init = send('initialize', {
                'protocolVersion': '2025-11-25', 'capabilities': {},
                'clientInfo': {'name': 'appimage-smoke', 'version': '1'},
            }, 1)
            assert init['protocolVersion'] == '2025-11-25', init
            assert init['serverInfo']['name'] == 'refdesk' and 'tools' in init['capabilities'], init
            send('notifications/initialized', {})
            result = send('tools/call', {'name': 'board_read', 'arguments': {}}, 2)
            check_board(json.loads(result['content'][0]['text']))
            proc.stdin.close()  # Clean EOF releases the project lock before GUI startup.
            if proc.wait(timeout=TIMEOUT):
                raise sp.CalledProcessError(proc.returncode, proc.args)
        finally:
            signal.alarm(0)


def desktop(app):
    with launch(app, BOARD, gui=True) as gui:
        # Socket creation precedes GTK activation. Only a live reply proves
        # that the UI loop is handling requests on the expected board.
        deadline = time.monotonic() + TIMEOUT
        while not Path(os.environ['REFDESK_HOME'], 'ipc/live.sock').is_socket():
            if gui.poll() is not None:
                raise RuntimeError(f'GUI exited during startup: {gui.returncode}')
            if time.monotonic() >= deadline:
                raise TimeoutError('GUI did not create its socket')
            time.sleep(0.1)
        check_board(json.loads(cli(app, 'board_read')))
        mcp(app)
        assert gui.poll() is None, 'GUI exited during board_read'


def timeout(signum, frame):
    raise TimeoutError('MCP exchange timed out')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('appimage', type=Path)
    parser.add_argument('--headless-only', action='store_true')
    args = parser.parse_args()
    app = args.appimage.resolve(strict=True)
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    signal.signal(signal.SIGALRM, timeout)
    with tempfile.TemporaryDirectory(prefix='refdesk-') as root, chdir(root):
        home = Path(root, 'home')
        home.mkdir()
        os.environ.update(HOME=str(home), REFDESK_HOME=str(home / 'refdesk'), TMPDIR=root)
        os.environ.setdefault('GDK_BACKEND', 'x11')
        os.environ.setdefault('GSK_RENDERER', 'cairo')
        for name in ('XDG_DATA_HOME', 'XDG_CONFIG_HOME', 'XDG_CACHE_HOME'):
            os.environ.pop(name, None)
        help_text = cli(app, '--help')
        assert 'refdesk mcp' in help_text and '--headless' in help_text, help_text
        batch = [{'op': 'note', 'x': 10, 'y': 20, 'text': NOTE}]
        cli(app, '-b', BOARD, '--run', '-', data=json.dumps(batch))
        assert Path(BOARD).is_file(), 'Board not created in caller directory'
        check_board(json.loads(cli(app, '-b', BOARD, '--read')))
        mcp(app, '--headless', BOARD)
        print('CLI and headless MCP passed', flush=True)
        if not args.headless_only:
            desktop(app)
            print('Live GUI board_read passed via CLI and MCP')


if __name__ == '__main__':
    main()
