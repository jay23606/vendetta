#!/usr/bin/env python3
"""Codex terminals that share a background server each show their own
conversation, as 0.179 runs them.

Stand-ins on an owned tmux server and worker, in 0.179's formats: `codex` in
two terminals of one folder, each hosting its loopback MCP server, and the
`codex app-server` the first starts, which holds their rollouts open, runs
their hooks and tools, and answers its control socket.

- Both terminals are listed, each with its own state, conversation, and title;
  the server is not.
- A tool the server runs for the second is that agent, though the server
  descends from the first and has its environment.
- After `/new` a terminal shows no conversation until the server lets the one
  before go, then the new one.
- The first terminal closed, the second and the server go on. The server gone,
  no terminal keeps a conversation.

After cargo build --profile itest --locked:
    python3 tests/codex_server.py
Nothing reaches a real Codex.
"""
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import time

import owned_worker
from fixtures import build  # noqa: E402

BINARY = build.BIN / 'vendetta'
HOOK = build.BIN / 'vendetta-harness-codex'
SERVER = f'vendetta-codex-server-{os.getpid()}'
ENV = {**os.environ, 'TERM': 'xterm-256color', 'VENDETTA_TEST_AGENT_SCAN_MS': '200'}
for key in ('TMUX', 'TMUX_PANE', 'NO_COLOR', 'CODEX_HOME', 'CODEX_THREAD_ID'):
    ENV.pop(key, None)

# A terminal: hosts its MCP port, starts the server when there is none, and
# passes on what is typed.
TERMINAL = r'''
import json, os, socket, subprocess, sys, time
HOME = os.environ["CODEX_HOME"]
mcp = socket.create_server(("127.0.0.1", 0))
port = mcp.getsockname()[1]

def ask(**request):
    with socket.socket(socket.AF_UNIX) as peer:
        peer.connect(HOME + "/terminals.sock")
        peer.sendall((json.dumps({"port": port, **request}) + "\n").encode())
        return json.loads(peer.makefile().readline())

try:
    ask(open=True)
except OSError:
    here = os.path.dirname(os.path.abspath(sys.argv[0]))
    subprocess.Popen(["codex", "app-server", "--listen", "unix://", "--managed-daemon"],
                     executable=sys.executable, cwd=here, start_new_session=True,
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(HOME + "/server.log", "w"))
    while not os.path.exists(HOME + "/ready"):
        time.sleep(.02)
    ask(open=True)
while True:
    print("\x1b[H\x1b[2J>_ OpenAI Codex (v0.179.0)\n\n› Ask Codex to do anything\n\n  gpt-6 · ~/project", flush=True)
    typed = sys.stdin.readline().strip()
    ask(open=True) if typed == "/new" else ask(prompt=typed)
'''

# The background server, by the name Codex gives it.
BACKGROUND = r'''
import base64, hashlib, json, os, socket, struct, subprocess, threading, time, uuid
open("/proc/self/comm", "w").write("codex")
HOME, HOOK, PROJECT = os.environ["CODEX_HOME"], os.environ["TEST_HOOK"], os.environ["TEST_PROJECT"]
threads, lock = {}, threading.RLock()

def stamp():
    now = time.time()
    return time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(now)) + ".%03dZ" % (now % 1 * 1000)

class Thread:
    def __init__(self, port):
        self.id, self.port, self.file, self.turn = str(uuid.uuid4()), port, None, None
        day = time.strftime(HOME + "/sessions/%Y/%m/%d", time.gmtime())
        self.path = f"{day}/rollout-{time.strftime('%Y-%m-%dT%H-%M-%S', time.gmtime())}-{self.id}.jsonl"

    def log(self, kind, **payload):
        self.file.write(json.dumps({"timestamp": stamp(), "type": kind, "payload": payload}) + "\n")
        self.file.flush()

    def hook(self, event, **more):
        subprocess.run([HOOK, "hook"], text=True, timeout=30, check=True, input=json.dumps({
            "session_id": self.id, "transcript_path": self.path, "cwd": PROJECT, "hook_event_name": event, **more}))

    def item(self, item):
        self.log("event_msg", type="item_completed", thread_id=self.id, turn_id=self.turn, item=item)

    def prompt(self, text):
        self.turn = str(uuid.uuid4())
        if not self.file:
            os.makedirs(os.path.dirname(self.path), exist_ok=True)
            self.file = open(self.path, "w")
            self.log("session_meta", id=self.id, session_id=self.id, timestamp=stamp(), cwd=PROJECT,
                     originator="codex-tui", cli_version="0.179.0", source="vscode", thread_source="user",
                     model_provider="openai", history_mode="paginated")
            with open(HOME + "/session_index.jsonl", "a") as index:
                index.write(json.dumps({"id": self.id, "thread_name": text, "updated_at": stamp()}) + "\n")
            self.hook("SessionStart", source="startup")
        self.hook("UserPromptSubmit", turn_id=self.turn, prompt=text)
        self.log("event_msg", type="task_started", turn_id=self.turn)
        self.item({"type": "UserMessage", "id": str(uuid.uuid4()),
                   "content": [{"type": "text", "text": text, "text_elements": []}]})

    def finish(self):
        self.item({"type": "AgentMessage", "id": "msg", "content": [{"type": "Text", "text": "done"}],
                   "phase": "final_answer"})
        self.log("event_msg", type="task_complete", turn_id=self.turn, last_agent_message="done")
        self.hook("Stop", turn_id=self.turn)

def terminal(peer):
    request = json.loads(peer.makefile().readline())
    own = [thread for thread in threads.values() if thread.port == request["port"]]
    answer = {}
    if request.get("open"):
        new = Thread(request["port"])
        with lock:
            threads[new.id] = new
    elif "prompt" in request:
        own[-1].prompt(request["prompt"])
    elif request.get("finish"):
        own[-1].finish()
    elif request.get("unload"):
        with lock:
            gone = threads.pop(own[0].id)
        gone.file.close()
    elif request.get("tool"):
        ran = subprocess.run(request["tool"], text=True, timeout=30, env={**os.environ, "CODEX_THREAD_ID": own[-1].id},
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        answer = {"said": ran.stdout}
    peer.sendall((json.dumps({"ids": [thread.id for thread in own], **answer}) + "\n").encode())

def result(method, params):
    with lock:
        if method == "initialize":
            return {"userAgent": "codex-tui/0.179.0"}
        if method == "thread/loaded/list":
            return {"data": list(threads), "nextCursor": None}
        thread = threads.get(params["threadId"])
    if not thread:
        return None
    if method == "thread/read":
        return {"thread": {"id": thread.id, "sessionId": thread.id, "preview": "", "ephemeral": False,
                           "parentThreadId": None, "source": "vscode", "status": {"type": "idle"},
                           "path": thread.path, "turns": []}}
    assert method == "mcpServerStatus/list", method
    return {"data": [{"name": "codex_tui", "tools": {}, "resources": [], "authStatus": "unsupported",
                      "httpUrl": f"http://127.0.0.1:{thread.port}/mcp"}], "nextCursor": None}

def control(peer):
    """The control socket: JSON-RPC in a websocket."""
    stream = peer.makefile("rwb")
    key = b""
    while line := stream.readline().strip():
        if line.lower().startswith(b"sec-websocket-key:"):
            key = line.split(b":", 1)[1].strip()
    accept = base64.b64encode(hashlib.sha1(key + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest())
    stream.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                 b"Sec-WebSocket-Accept: " + accept + b"\r\n\r\n")
    stream.flush()
    while head := stream.read(2):
        size = head[1] & 127
        if size == 126:
            size = struct.unpack(">H", stream.read(2))[0]
        mask = stream.read(4)
        data = bytes(byte ^ mask[at % 4] for at, byte in enumerate(stream.read(size)))
        if head[0] & 15 != 1:
            return
        request = json.loads(data)
        if "id" not in request:
            continue
        said = result(request["method"], request.get("params") or {})
        said = {"result": said} if said else {"error": {"code": -32600, "message": "thread not loaded"}}
        body = json.dumps({"id": request["id"], **said}).encode()
        length = bytes([len(body)]) if len(body) < 126 else b"\x7e" + struct.pack(">H", len(body))
        stream.write(b"\x81" + length + body)
        stream.flush()

def serve(path, answer):
    listener = socket.socket(socket.AF_UNIX)
    listener.bind(path)
    listener.listen(64)
    def one(peer):
        with peer:
            try:
                answer(peer)
            except ConnectionError:
                pass
    def run():
        while True:
            threading.Thread(target=one, args=(listener.accept()[0],), daemon=True).start()
    threading.Thread(target=run).start()

os.makedirs(HOME + "/app-server-control")
serve(HOME + "/app-server-control/app-server-control.sock", control)
serve(HOME + "/terminals.sock", terminal)
with open(HOME + "/starting", "w") as ready:
    ready.write(str(os.getpid()))
os.rename(HOME + "/starting", HOME + "/ready")
'''


def tmux(*args):
    return subprocess.check_output(['tmux', '-L', SERVER, *args], env=ENV, text=True, timeout=5).rstrip('\n')


def wait_for(fn, message, timeout=20, every=.05):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := fn():
            return result
        time.sleep(every)
    raise AssertionError(message() if callable(message) else message)


def alive(pid):
    try:
        return Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()[0] != 'Z'
    except OSError:
        return False


with tempfile.TemporaryDirectory(prefix='vt-cs-', dir='/tmp') as temporary:
    temp = Path(temporary)
    home, project, scripts = temp / 'codex', temp / 'project', temp / 'bin'
    for folder in (home, project, scripts):
        folder.mkdir()
    ENV.update(XDG_STATE_HOME=str(temp / 'state'), XDG_RUNTIME_DIR=str(temp / 'runtime'),
               CODEX_HOME=str(home), TEST_HOOK=str(HOOK), TEST_PROJECT=str(project))
    (temp / 'runtime').mkdir(mode=0o700)
    codex = scripts / 'codex'
    codex.write_text(f'#!{sys.executable}\n{TERMINAL}')
    codex.chmod(0o755)
    (scripts / 'app-server').write_text(BACKGROUND)
    tmux('-f', '/dev/null', 'new-session', '-d', '-s', 'hold', '-x', '120', '-y', '30', 'cat')
    tmux_socket = tmux('display-message', '-p', '#{socket_path}')
    config = temp / 'worker.toml'
    config.write_text(f'[plugins.terminal-tmux]\nsocket = "{tmux_socket}"\n')
    background = 0
    try:
        with owned_worker.worker(BINARY, tmux_socket, config, ENV, temp / 'worker.log'):
            control = owned_worker.Control(ENV, 'codex-server-test')
            pids = {}

            def listed():
                return [agent for agent in control.call('list_agents')['agents'] if agent['provider'] == 'codex']

            def agent(name):
                return next((one for one in listed() if one['pid'] == pids[name]), None)

            def shown():
                said = (home / 'server.log').read_text() if (home / 'server.log').exists() else ''
                return f'{[(a["pid"], a["state"], a["conversation_key"], a["title"]) for a in listed()]} {pids}\n{said}'

            def port(name):
                own = {os.readlink(f) for f in Path(f'/proc/{pids[name]}/fd').iterdir()}
                rows = [row.split() for row in Path('/proc/net/tcp').read_text().splitlines()[1:]]
                return next(int(row[1].split(':')[1], 16) for row in rows
                            if row[3] == '0A' and f'socket:[{row[9]}]' in own)

            def ask(name, **request):
                """What the server is told of terminal `name`'s conversations."""
                with socket.socket(socket.AF_UNIX) as peer:
                    peer.settimeout(30)
                    peer.connect(str(home / 'terminals.sock'))
                    peer.sendall((json.dumps({'port': port(name), **request}) + '\n').encode())
                    return json.loads(peer.makefile().readline())

            def start(name):
                tmux('new-session', '-d', '-s', name, '-x', '120', '-y', '30', '-c', str(project), str(codex))
                pids[name] = int(tmux('display-message', '-p', '-t', name, '#{pane_pid}'))
                wait_for(lambda: agent(name), lambda: f'{name} is not listed: {shown()}')
                wait_for(lambda: 'Ask Codex' in tmux('capture-pane', '-p', '-t', name), f'{name} drew nothing')

            def say(name, text):
                tmux('send-keys', '-t', name, '-l', text)
                tmux('send-keys', '-t', name, 'Enter')

            def reads(name, state, title):
                """Terminal `name` shows its newest conversation, so."""
                def ready():
                    one = agent(name)
                    return one and one['state'] == state and one['session_id'] == ask(name)['ids'][-1] \
                        and title in one['title'] and one
                return wait_for(ready, lambda: f'{name} does not read {state} and {title}: {shown()}')

            def unsure(name):
                one = agent(name)
                return one and one['state'] == 'unknown' and not one['session_id']

            start('first')
            background = int((home / 'ready').read_text())
            start('second')
            wait_for(lambda: all((agent(name) or {}).get('state') == 'idle' for name in pids),
                     lambda: f'two terminals before their first prompt are not both idle: {shown()}')
            say('first', 'ALPHA')
            alpha = reads('first', 'running', 'ALPHA')
            assert agent('second')['state'] == 'idle' and not agent('second')['session_id'], shown()
            say('second', 'BETA')
            beta = reads('second', 'running', 'BETA')
            ask('first', finish=True)
            reads('first', 'input', 'ALPHA')
            assert agent('second')['state'] == 'running', shown()
            assert alpha['conversation_key'] != beta['conversation_key'], shown()
            assert sorted(one['pid'] for one in listed()) == sorted(pids.values()), f'the server is listed: {shown()}'
            for name, text in (('first', 'ALPHA'), ('second', 'BETA')):
                messages = control.call('read_agent_history', {'id': agent(name)['id']})['messages']
                assert messages[0]['owner'] and messages[0]['text'] == text, messages
            print('PASS two terminals of one server each show their own state, conversation, and title')

            said = ask('second', tool=[str(BINARY), 'agent', 'key'])['said'].strip()
            assert said == beta['conversation_key'], f'{said}: {shown()}'
            print("PASS a tool the server runs is its conversation's agent")

            say('first', '/new')
            say('first', 'GAMMA')
            wait_for(lambda: unsure('first'), lambda: f'the first shows a conversation it may not: {shown()}')
            reads('second', 'running', 'BETA')
            ask('first', unload=True)
            reads('first', 'running', 'GAMMA')
            print('PASS a new conversation shows once the server lets the one before go')

            control.call('close_agent', {'id': agent('first')['id']})
            wait_for(lambda: not agent('first'), 'the first terminal is still listed')
            assert alive(background), 'closing one terminal ended the server'
            ask('second', finish=True)
            reads('second', 'input', 'BETA')
            os.kill(background, signal.SIGKILL)
            wait_for(lambda: unsure('second'), lambda: f'a conversation outlived its server: {shown()}')
            print('PASS a closed terminal leaves the server to the others, and nothing outlives the server')
            control.close()
    finally:
        if background and alive(background):
            os.kill(background, signal.SIGKILL)
        subprocess.run(['tmux', '-L', SERVER, 'kill-server'], env=ENV, capture_output=True, timeout=5)
