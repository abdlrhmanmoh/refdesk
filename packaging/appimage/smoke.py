"""Linux smoke test: xvfb-run -a python3 packaging/appimage/smoke.py PROGRAM

PROGRAM is the AppImage or an installed `refdesk`.

The window is tried on every display server the environment names: X11 alone,
native Wayland alone, and with both (Wayland is chosen, an empty WAYLAND_DISPLAY
asks for X11). --both fails unless both are there; the X
server is also what shows that a Wayland window is not an XWayland one. Use
--headless-only without a display. The AppImage runtime inherits
APPIMAGE_EXTRACT_AND_RUN. No installed Refdesk or fixtures required.
"""

import argparse
from contextlib import chdir, contextmanager, suppress
import ctypes as c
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
APP_ID = 'io.refdesk.Refdesk'
DISPLAYS = ('DISPLAY', 'WAYLAND_DISPLAY', 'WAYLAND_SOCKET')


@contextmanager
def launch(*args, gui=None):
    """`gui` is the display variables of a window; everything else gets none."""
    env = {k: v for k, v in os.environ.items() if k not in DISPLAYS}
    env.update(gui or {})
    with sp.Popen(args, env=env, start_new_session=True, text=True,
                  stdin=sp.DEVNULL if gui is not None else sp.PIPE,
                  stdout=None if gui is not None else sp.PIPE) as proc:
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


def x_windows(display):
    """The class of every window on the X server, asked through libX11."""
    class ClassHint(c.Structure):
        _fields_ = [('name', c.c_void_p), ('class_', c.c_void_p)]

    x = c.CDLL('libX11.so.6')
    window, pointer = c.c_ulong, c.c_void_p
    x.XOpenDisplay.restype, x.XOpenDisplay.argtypes = pointer, [c.c_char_p]
    x.XDefaultRootWindow.restype, x.XDefaultRootWindow.argtypes = window, [pointer]
    x.XQueryTree.argtypes = [pointer, window, c.POINTER(window), c.POINTER(window),
                             c.POINTER(c.POINTER(window)), c.POINTER(c.c_uint)]
    x.XGetClassHint.argtypes = [pointer, window, c.POINTER(ClassHint)]
    x.XFree.argtypes = x.XCloseDisplay.argtypes = [pointer]
    # A window can go away while we look; Xlib's own handler would end us.
    ignore = c.CFUNCTYPE(c.c_int, pointer, pointer)(lambda *_: 0)
    x.XSetErrorHandler(ignore)
    server = x.XOpenDisplay(display.encode())
    assert server, f'No X server at {display}'
    classes, pending = [], [x.XDefaultRootWindow(server)]
    while pending:
        current = pending.pop()
        hint = ClassHint()
        if x.XGetClassHint(server, current, c.byref(hint)):
            classes.append(c.string_at(hint.class_).decode(errors='replace'))
            x.XFree(hint.name)
            x.XFree(hint.class_)
        root, parent = window(), window()
        children, count = c.POINTER(window)(), c.c_uint()
        if x.XQueryTree(server, current, c.byref(root), c.byref(parent),
                        c.byref(children), c.byref(count)):
            pending.extend(children[:count.value])
            if children:
                x.XFree(children)
    x.XCloseDisplay(server)
    return classes


def desktop(app, env, x11):
    """Start the window with `env`; `x11` is where it has to have appeared."""
    socket = Path(os.environ['REFDESK_HOME'], 'ipc/live.sock')
    socket.unlink(missing_ok=True)  # A killed window leaves it behind.
    with launch(app, BOARD, gui=env) as gui:
        # Socket creation precedes the first frame. Only a live reply proves
        # that the window is handling requests on the expected board.
        deadline = time.monotonic() + TIMEOUT
        while not socket.is_socket():
            if gui.poll() is not None:
                raise RuntimeError(f'GUI exited during startup: {gui.returncode}')
            if time.monotonic() >= deadline:
                raise TimeoutError('GUI did not create its socket')
            time.sleep(0.1)
        check_board(json.loads(cli(app, 'board_read')))
        mcp(app)
        if server := os.environ.get('DISPLAY'):
            found = APP_ID in x_windows(server)
            assert found == x11, f'{env}: X11 window is {found}, expected {x11}'
        assert gui.poll() is None, 'GUI exited during board_read'


def error_window(app):
    """A board that cannot be opened keeps a window up to say so."""
    Path('damaged.refdesk').write_text('not a board')
    env = {'DISPLAY': os.environ['DISPLAY']}
    with launch(app, 'damaged.refdesk', gui=env) as gui:
        deadline = time.monotonic() + TIMEOUT
        while APP_ID not in x_windows(env['DISPLAY']):
            assert gui.poll() is None, f'Exited without a window: {gui.returncode}'
            if time.monotonic() >= deadline:
                raise TimeoutError('No error window')
            time.sleep(0.1)
        time.sleep(2)  # Long enough to fail at a first frame.
        assert gui.poll() is None, 'The error window did not stay'
    log = Path(os.environ['REFDESK_HOME'], 'error.log').read_text()
    assert log.startswith('damaged.refdesk is damaged'), log


def windows(app):
    x = os.environ.get('DISPLAY')
    wayland = os.environ.get('WAYLAND_DISPLAY')
    assert x or wayland, 'No display; see --headless-only'
    if x:
        desktop(app, {'DISPLAY': x}, x11=True)
        error_window(app)
        print('X11 window passed', flush=True)
    if wayland:
        desktop(app, {'WAYLAND_DISPLAY': wayland}, x11=False)
        print('Native Wayland window passed', flush=True)
    if x and wayland:
        both = {'DISPLAY': x, 'WAYLAND_DISPLAY': wayland}
        desktop(app, both, x11=False)
        desktop(app, both | {'WAYLAND_DISPLAY': ''}, x11=True)
        print('Wayland preference and asking for X11 passed', flush=True)


def timeout(signum, frame):
    raise TimeoutError('MCP exchange timed out')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('program', type=Path)
    parser.add_argument('--headless-only', action='store_true')
    parser.add_argument('--both', action='store_true')
    args = parser.parse_args()
    if args.both and not all(os.environ.get(k) for k in ('DISPLAY', 'WAYLAND_DISPLAY')):
        parser.error('--both needs DISPLAY and WAYLAND_DISPLAY')
    app = args.program.resolve(strict=True)
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    signal.signal(signal.SIGALRM, timeout)
    with tempfile.TemporaryDirectory(prefix='refdesk-') as root, chdir(root):
        home = Path(root, 'home')
        home.mkdir()
        # The window lets nobody in until the person has said so.
        settings = home / 'refdesk/settings.json'
        settings.parent.mkdir()
        settings.write_text('{"ai": true}')
        os.environ.update(HOME=str(home), REFDESK_HOME=str(home / 'refdesk'), TMPDIR=root)
        for name in ('XDG_DATA_HOME', 'XDG_CONFIG_HOME', 'XDG_CACHE_HOME',
                     'REFDESK_NO_DIALOG'):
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
            windows(app)


if __name__ == '__main__':
    main()
