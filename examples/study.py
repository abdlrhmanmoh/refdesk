"""Send one reversible example through the actual stdio MCP transport."""
import base64
import json
from pathlib import Path
import subprocess
import sys

here = Path(__file__).resolve().parent
proc = subprocess.Popen([sys.argv[1] if len(sys.argv) > 1 else 'refdesk', 'mcp'],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

def request(method, params, rid=None):
    req = dict(jsonrpc='2.0', method=method, params=params)
    if rid is not None:
        req['id'] = rid
    print(json.dumps(req), file=proc.stdin, flush=True)
    if rid is not None:
        reply = json.loads(proc.stdout.readline())
        assert reply['id'] == rid and 'result' in reply, reply
        result = reply['result']
        if result.get('isError'):
            raise RuntimeError(result['content'][0]['text'])
        return result

def tool(n, name, **args):
    return request('tools/call', {'name':name, 'arguments':args}, n)['content']

request('initialize', {'protocolVersion':'2025-11-25', 'capabilities':{},
                       'clientInfo':{'name':'example', 'version':'1'}}, 1)
request('notifications/initialized', {})
assert len(request('tools/list', {}, 2)['tools']) == 5
board = json.loads(tool(3, 'board_read')[0]['text'])
if board['items']:
    raise SystemExit('Use an empty board to try this example.')
args = json.loads((here/'study.json').read_text())
args['ops'][0]['path'] = str(here/'camera.png')
edit = json.loads(tool(4, 'board_edit', revision=board['revision'], **args)[0]['text'])
view = tool(5, 'board_view', all=True, width=1280)
assert view[0]['mimeType'] == 'image/png'
sys.stdout.buffer.write(base64.b64decode(view[0]['data']))
if '--test' in sys.argv:
    tool(6, 'board_history', direction='undo', revision=edit['revision'])
    assert not json.loads(tool(7, 'board_read')[0]['text'])['items']
    tool(8, 'board_history', direction='redo')
    assert len(json.loads(tool(9, 'board_read')[0]['text'])['items']) == len(args['ops'])
proc.stdin.close()
assert proc.wait(timeout=5) == 0
