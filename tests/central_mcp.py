#!/usr/bin/env python3
"""The owner's MCP servers through an owned worker with no coordinator: one
tools plugin plays the gateway and the relay.

Checks: `mcp add` refuses a literal secret header and an unencrypted remote
URL; an added server is listed, and the host target gets the gateway entry in
its Claude-layout folder; a session on the target's gateway socket lists the
server's tools and calls one; the last server's removal ends the gateway and the folder stops offering it.

Usage, after cargo build --profile itest --locked: tests/central_mcp.py
"""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fixtures import build, waiting  # noqa: E402
import owned_worker  # noqa: E402

BINARY = build.BIN / 'vendetta'
STAND_IN = Path(__file__).resolve().parent / 'stand_in_mcp.py'


def wait_for(predicate, description, timeout=30):
    return waiting.wait(predicate, description, timeout, every=.1)


class Session:
    """One MCP session on a gateway socket, as the bridge speaks it."""

    def __init__(self, path):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(30)
        self.sock.connect(str(path))
        self.reader = self.sock.makefile('r')
        self.next = 0

    def call(self, method, params=None):
        self.next += 1
        ident = self.next
        self.sock.sendall((json.dumps({'jsonrpc': '2.0', 'id': ident, 'method': method,
                                       'params': params or {}}) + '\n').encode())
        while True:
            message = json.loads(self.reader.readline())
            if message.get('id') == ident:
                return message

    def close(self):
        self.sock.close()


def main():
    assert BINARY.exists(), 'Build first: cargo build --profile itest --locked'
    with tempfile.TemporaryDirectory(prefix='vt-mcp-', dir='/tmp') as temporary:
        root = Path(temporary)
        env = {key: value for key, value in os.environ.items() if not key.startswith(('TMUX', 'VENDETTA'))}
        for variable in ('XDG_STATE_HOME', 'XDG_CONFIG_HOME', 'XDG_CACHE_HOME', 'XDG_DATA_HOME', 'XDG_RUNTIME_DIR'):
            directory = root / variable.lower()
            directory.mkdir(mode=0o700)
            env[variable] = str(directory)
        env['VENDETTA_TEST_SHARE_REREAD_MS'] = '200'
        env['VENDETTA_TEST_TOOLS_REPORT_MS'] = '200'
        config = Path(env['XDG_CONFIG_HOME']) / 'vendetta/config.toml'
        config.parent.mkdir()
        config.write_text('[plugins.tools]\n')
        shared = Path(env['XDG_STATE_HOME']) / 'vendetta/tools/host/shared'
        port_file = root / 'port'
        stand = subprocess.Popen([sys.executable, str(STAND_IN), 'http', str(port_file), '-'])

        def vendetta(*args, check=True):
            ran = subprocess.run([str(BINARY), '--config', str(config), *args], env=env, capture_output=True,
                                 text=True, stdin=subprocess.DEVNULL, timeout=180)
            assert not check or ran.returncode == 0, (args, ran.stdout, ran.stderr)
            return ran

        def listed():
            return {row['name']: row for row in json.loads(vendetta('mcp', 'list', '--json').stdout)['servers']}

        try:
            wait_for(port_file.exists, 'the stand-in server started')
            url = f'http://127.0.0.1:{port_file.read_text()}/mcp'
            with owned_worker.worker(BINARY, root / 'tmux.sock', config, env, root / 'worker.log'):
                owned_worker.Control(env)
                refused = vendetta('mcp', 'add', 'bad', url, '--header', 'X-Api-Key=abc123', check=False)
                assert refused.returncode != 0 and 'secret reference' in refused.stderr, refused.stderr
                refused = vendetta('mcp', 'add', 'bad', 'http://mcp.example.com/mcp', check=False)
                assert refused.returncode != 0 and 'not encrypted' in refused.stderr, refused.stderr
                assert listed() == {}

                vendetta('mcp', 'add', 'stand', url)
                assert listed()['stand']['url'] == url
                duplicate = vendetta('mcp', 'add', 'stand', url, check=False)
                assert duplicate.returncode != 0 and 'already' in duplicate.stderr, duplicate.stderr

                # The host target gets the gateway entry, in Claude's plugin layout.
                wait_for(lambda: (shared / '.mcp.json').is_file(), 'the host folder offers the gateway')
                entry = json.loads((shared / '.mcp.json').read_text())['mcpServers']['vendetta']
                assert entry['type'] == 'stdio' and entry['args'][0] == 'mcp-bridge', entry
                gateway = Path(entry['args'][1])
                wait_for(gateway.exists, 'the target gateway socket exists')

                # A session lists the server's tools and calls one.
                session = Session(gateway)
                init = session.call('initialize', {'protocolVersion': '2025-06-18'})
                assert init['result']['serverInfo']['name'] == 'vendetta', init
                tools = wait_for(lambda: session.call('tools/list')['result']['tools'], 'the tools are listed')
                assert [tool['name'] for tool in tools] == ['web_tool'], tools
                called = session.call('tools/call', {'name': 'web_tool', 'arguments': {}})
                assert 'result' in called and not called['result'].get('isError'), called

                # Removing the last server ends the gateway: the session ends and the entry goes.
                vendetta('mcp', 'remove', 'stand')
                assert listed() == {}
                wait_for(lambda: 'vendetta' not in json.loads((shared / '.mcp.json').read_text()).get('mcpServers', {})
                         if (shared / '.mcp.json').exists() else True, 'the folder stops offering the gateway')
                session.close()
        finally:
            stand.terminate()
            stand.wait()
    print('PASS central mcp')


if __name__ == '__main__':
    main()
