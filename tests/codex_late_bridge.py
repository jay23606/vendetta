#!/usr/bin/env python3
"""A Codex that started after the worker's last scan gets its tools on its
first `tools/list` (#684): Codex never lists again on `list_changed`, so the
bridge's one bounded first wait must already end with the caller confirmed.

Each stand-in Codex runs outside tmux on its own pty, writes no status record
(nothing wakes the worker's watcher), and as it starts runs the real
`vendetta mcp-bridge` as its MCP client would: `initialize`, then one
`tools/list`. The worker's timed scan is pushed past the test, so only the
caller's own lookup can find the agent. Then the start burst: several such
Codexes at once, each first list complete. (The gateway may still say
`list_changed` as its upstream's catalog settles; nothing waits on it.)

Usage, after cargo build --profile itest --locked: tests/codex_late_bridge.py
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fixtures import build, waiting  # noqa: E402
import secrets_world  # noqa: E402

BINARY = build.BIN / 'vendetta'
STAND_IN = Path(__file__).resolve().parent / 'stand_in_mcp.py'
BURST = 6

# A harness stand-in (`codex` here; tests/sandbox_logic.py's in a sandbox):
# forks onto its own pty, takes the harness's process name, runs the bridge as
# its MCP server and writes what its first list held to `result`. It ends when
# its folder or the test that started it (`-`: none it can see) is gone.
CODEX = r'''
import ctypes, json, os, pathlib, pty, select, subprocess, sys, time
bridge, folder, name, test_pid = sys.argv[1], pathlib.Path(sys.argv[2]), sys.argv[3], sys.argv[4]
def started(pid):
    return pathlib.Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[19]
# In a sandbox the test's own pid is not seen: its folder alone keeps it.
test_start = started(test_pid) if test_pid != "-" else None
def orphaned():
    try:
        return not folder.is_dir() or (test_start is not None and started(test_pid) != test_start)
    except (OSError, IndexError):
        return True
if os.fork():
    os._exit(0)
os.setsid()
pid, master = pty.fork()
if pid == 0:
    ctypes.CDLL(None).prctl(15, name.encode(), 0, 0, 0)
    began = time.monotonic()
    server = subprocess.Popen(json.loads(bridge), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL)
    pending = b""
    notes = []
    def answer(ident, deadline):
        global pending
        while time.monotonic() < deadline:
            while b"\n" in pending:
                line, pending = pending.split(b"\n", 1)
                message = json.loads(line)
                if message.get("id") == ident:
                    return message
                if "method" in message:
                    notes.append(message["method"])
            if select.select([server.stdout], [], [], .2)[0]:
                chunk = os.read(server.stdout.fileno(), 65536)
                if not chunk:
                    return None
                pending += chunk
        return None
    def send(message):
        server.stdin.write((json.dumps(message) + "\n").encode())
        server.stdin.flush()
    send({"jsonrpc": "2.0", "id": 1, "method": "initialize",
          "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                     "clientInfo": {"name": "codex-stand-in", "version": "0"}}})
    init = answer(1, time.monotonic() + 30)
    send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    send({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
    listed = answer(2, time.monotonic() + 30)
    tools = [tool["name"] for tool in ((listed or {}).get("result") or {}).get("tools", [])]
    result = dict(initialized=init is not None, tools=tools, notes=notes,
                  ms=int((time.monotonic() - began) * 1000))
    out = folder / "result.tmp"
    out.write_text(json.dumps(result))
    out.replace(folder / "result")
    while not orphaned():
        time.sleep(.1)
    server.kill()
    os._exit(0)
while True:
    try:
        if select.select([master], [], [], 1)[0] and not os.read(master, 4096):
            break
    except OSError:
        break
'''


def start_codex(world, bridge, name):
    folder = world.root / 'codex' / name
    folder.mkdir(parents=True)
    script = world.root / 'codex' / 'codex.py'
    if not script.exists():
        script.write_text(CODEX)
    subprocess.run([sys.executable, str(script), json.dumps(bridge), str(folder), 'codex', str(os.getpid())],
                   cwd=world.root, env=world.env, check=True, timeout=10)
    return folder


def first_list(folder):
    result = folder / 'result'
    waiting.wait(result.exists, f'{folder.name} did not list its tools', 60, every=.05)
    return json.loads(result.read_text())


def main():
    assert BINARY.exists(), 'Build first: cargo build --profile itest --locked'
    world = secrets_world.World('codex-late-bridge')
    stand = None
    try:
        env = world.env
        env['VENDETTA_TEST_TOOLS_REPORT_MS'] = '200'
        # No timed scan during the test: only the caller's lookup finds a Codex.
        env['VENDETTA_TEST_AGENT_SCAN_MS'] = '600000'
        port_file = world.root / 'port'
        stand = subprocess.Popen([sys.executable, str(STAND_IN), 'http', str(port_file), '-'])
        waiting.wait(port_file.exists, 'the stand-in server started', 30, every=.1)
        world.start()
        ran = subprocess.run([str(BINARY), '--config', str(world.config), 'mcp', 'add', 'stand',
                              f'http://127.0.0.1:{port_file.read_text()}/mcp'],
                             env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=180)
        assert ran.returncode == 0, ran.stderr
        shared = world.state / 'tools/host/vendetta-tools/shared/.mcp.json'
        waiting.wait(lambda: shared.is_file() and 'vendetta' in json.loads(shared.read_text())['mcpServers'],
                     'the host folder offers the gateway', 30, every=.1)
        entry = json.loads(shared.read_text())['mcpServers']['vendetta']
        gateway = Path(entry['args'][1])
        waiting.wait(gateway.exists, 'the gateway socket exists', 30, every=.1)
        bridge = [str(BINARY), *entry['args']]

        # A scan the Codex is not in yet: the worker's newest, shared with every reader.
        world.owner('list_agents')
        time.sleep(.3)

        one = first_list(start_codex(world, bridge, 'one'))
        assert one['initialized'] and one['tools'] == ['web_tool'], one

        # The start burst: every Codex late, all at once.
        world.owner('list_agents')
        folders = [start_codex(world, bridge, f'burst{index}') for index in range(BURST)]
        results = {folder.name: first_list(folder) for folder in folders}
        incomplete = {name: result for name, result in results.items() if result['tools'] != ['web_tool']}
        assert not incomplete, incomplete
        print('first lists, ms:', sorted(result['ms'] for result in [one, *results.values()]))
    finally:
        if stand:
            stand.terminate()
            stand.wait()
        world.close()
    print('PASS codex late bridge')


if __name__ == '__main__':
    main()
