#!/usr/bin/env python3
"""Codex terminals that share a background server each show their own
conversation, as 0.179 runs them.

Stand-ins on an owned tmux server and worker, in 0.179's formats: `codex` in
terminals of one folder, each hosting its loopback MCP server and titled with
the conversation it shows, and the `codex app-server` the first starts, which
holds their rollouts open, runs their hooks and tools, and answers its control
socket. It keeps saying a conversation is of the terminal that opened it, and
keeps the ones terminals left.

- Both terminals are listed, each with its own state, conversation, and title;
  the server is not.
- A tool the server runs for the second is that agent, though the server
  descends from the first and has its environment, and whichever conversation
  what the tool runs names, as a Codex of its own does.
- After `/new` a terminal shows the new conversation, and after `/resume` of the
  other's that one: a message for the one it left is refused, and one sent
  just as it leaves goes to its conversation. A command, which the terminal
  runs, is never said to be sent when the terminal switched meanwhile.
- A permission answered in the terminal reads so before the command ends.
- One of two terminals on a conversation closed leaves its turn running, and
  the reply says so, as does one closed while another switches to its
  conversation; the last one closed ends it, as deleting does.
- A conversation whose terminal quit shows in the one that resumes it.
- Another home's server that hangs costs this one's terminals nothing.
- The server gone, no terminal keeps a conversation.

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

# A terminal: hosts its MCP port, starts the server when there is none, titles
# itself with the conversation it shows, and passes on what is typed.
TERMINAL = r'''
import json, os, socket, subprocess, sys, termios, threading, time
HOME = os.environ["CODEX_HOME"]
mcp = socket.create_server(("127.0.0.1", 0))
port = mcp.getsockname()[1]
# The conversation that has the keyboard, and the one drawn and in the title.
shows = drawn = None
ran = ""

def ask(**request):
    with socket.socket(socket.AF_UNIX) as peer:
        peer.connect(HOME + "/terminals.sock")
        peer.sendall((json.dumps({"port": port, **request}) + "\n").encode())
        return json.loads(peer.makefile().readline())

def draw():
    """The title and the screen, as the server says."""
    said = None
    while True:
        try:
            view = ask(view=drawn)
        except OSError:
            return
        parts = [view["name"], os.path.basename(os.getcwd())]
        if view["asks"]:
            parts.insert(0, "[ ! ] Action Required")
        text = ("⠙ " if view["runs"] and not view["asks"] else "") + " | ".join(filter(None, parts))
        if (text, ran) != said:
            said = (text, ran)
            footer = " · ".join(filter(None, ["  gpt-6", "~/project", view["name"]]))
            print("\x1b]0;" + text + "\x07\x1b[H\x1b[2J>_ OpenAI Codex (v0.179.0)\n\n" + ran + "› Ask Codex to do anything\n\n" + footer, flush=True)
        time.sleep(.03)

def switch(to):
    """What is typed goes to `to` at once; the title and screen follow, after
    the seconds in the file `lag`, or just after a command when it says so."""
    global shows, drawn
    shows, was = to, ran
    lag = open(HOME + "/lag").read()
    while lag == "command" and ran == was:
        time.sleep(.01)
    time.sleep(.2 if lag == "command" else float(lag))
    drawn = to

try:
    shows = ask(open=True)["id"]
except OSError:
    here = os.path.dirname(os.path.abspath(sys.argv[0]))
    subprocess.Popen(["codex", "app-server", "--listen", "unix://", "--managed-daemon"],
                     executable=sys.executable, cwd=here, start_new_session=True,
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(HOME + "/server.log", "w"))
    while not os.path.exists(HOME + "/ready"):
        time.sleep(.02)
    shows = ask(open=True)["id"]
drawn = shows
raw = termios.tcgetattr(0)
raw[3] &= ~termios.ECHO
termios.tcsetattr(0, termios.TCSANOW, raw)
threading.Thread(target=draw, daemon=True).start()
while True:
    typed = sys.stdin.readline().strip()
    if typed == "/new":
        shows = drawn = ask(open=True)["id"]
    elif typed.startswith("/resume "):
        threading.Thread(target=switch, args=(ask(named=typed.split(" ", 1)[1])["id"],)).start()
    elif typed == "y":
        ask(view=shows, allow=True)
    elif typed:
        ask(view=shows, prompt=typed)
        if typed.startswith("/"):
            ran += "› " + typed + "\n"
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
        self.name, self.runs, self.asks, self.command = None, False, False, None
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
        self.turn, self.runs = str(uuid.uuid4()), True
        if not self.file:
            os.makedirs(os.path.dirname(self.path), exist_ok=True)
            self.file = open(self.path, "w")
            self.log("session_meta", id=self.id, session_id=self.id, timestamp=stamp(), cwd=PROJECT,
                     originator="codex-tui", cli_version="0.179.0", source="vscode", thread_source="user",
                     model_provider="openai", history_mode="paginated")
            with open(HOME + "/session_index.jsonl", "a") as index:
                index.write(json.dumps({"id": self.id, "thread_name": text, "updated_at": stamp()}) + "\n")
            self.hook("SessionStart", source="startup")
            self.name = text
        self.hook("UserPromptSubmit", turn_id=self.turn, prompt=text)
        self.log("event_msg", type="task_started", turn_id=self.turn)
        self.item({"type": "UserMessage", "id": str(uuid.uuid4()),
                   "content": [{"type": "text", "text": text, "text_elements": []}]})

    def run(self, command):
        """The turn's command, asked for first."""
        self.asks = command
        self.hook("PermissionRequest", turn_id=self.turn, tool_name="Bash", tool_input={"command": command})

    def allow(self):
        self.command, self.asks = subprocess.Popen(["sh", "-c", self.asks], cwd=PROJECT), False

    def end(self):
        if self.command:
            self.command.kill()
            self.command.wait()
        self.runs, self.asks, self.command = False, False, None

    def interrupt(self):
        if self.runs:
            self.end()
            self.log("event_msg", type="turn_aborted", turn_id=self.turn, reason="interrupted")

    def finish(self):
        self.end()
        self.item({"type": "AgentMessage", "id": "msg", "content": [{"type": "Text", "text": "done"}],
                   "phase": "final_answer"})
        self.log("event_msg", type="task_complete", turn_id=self.turn, last_agent_message="done")
        self.hook("Stop", turn_id=self.turn)

def terminal(peer):
    request = json.loads(peer.makefile().readline())
    thread, answer = threads.get(request.get("view")), {}
    if request.get("open"):
        thread = Thread(request["port"])
        with lock:
            threads[thread.id] = thread
    elif "named" in request:
        thread = next(one for one in threads.values() if one.name == request["named"])
    if request.get("prompt"):
        thread.prompt(request["prompt"])
    elif request.get("finish"):
        thread.finish()
    elif request.get("run"):
        thread.run(request["run"])
    elif request.get("allow"):
        thread.allow()
    elif request.get("tool"):
        ran = subprocess.run(request["tool"], text=True, timeout=30, env={**os.environ, "CODEX_THREAD_ID": thread.id},
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        answer = {"said": ran.stdout}
    said = {"id": thread.id, "name": thread.name, "runs": thread.runs, "asks": bool(thread.asks), "path": thread.path}
    peer.sendall((json.dumps({**said, **answer}) + "\n").encode())

def result(method, params):
    with lock:
        if method == "initialize":
            return {"userAgent": "codex-tui/0.179.0"}
        if method == "thread/loaded/list":
            return {"data": list(threads), "nextCursor": None}
        if method == "config/read":
            return {"config": {"model": "gpt-6", "tui": None}, "origins": {}, "layers": None}
        thread = threads.get(params["threadId"])
    if not thread:
        return None
    if method == "thread/read":
        return {"thread": {"id": thread.id, "sessionId": thread.id, "name": thread.name, "preview": thread.name or "",
                           "ephemeral": False, "parentThreadId": None, "forkedFromId": None, "source": "vscode",
                           "threadSource": "user", "cwd": PROJECT, "path": thread.path, "turns": [],
                           "status": {"type": "active", "activeFlags": []} if thread.runs else {"type": "idle"}}}
    if method == "turn/start":
        thread.prompt("".join(item["text"] for item in params["input"]))
        return {"turn": {"id": thread.turn, "status": "inProgress", "items": []}}
    if method in ("turn/interrupt", "thread/backgroundTerminals/clean"):
        if method == "turn/interrupt":
            thread.interrupt()
        return {}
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
        said = {"result": said} if said is not None else {"error": {"code": -32600, "message": "thread not loaded"}}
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
    home, other, project, scripts = temp / 'codex', temp / 'other', temp / 'project', temp / 'bin'
    for folder in (home, other, project, scripts):
        folder.mkdir()
    for folder in (home, other):
        (folder / 'lag').write_text('.3')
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

            def ask(named, **request):
                """What the server says of the conversation `named`, or does with it."""
                def once(**request):
                    with socket.socket(socket.AF_UNIX) as peer:
                        peer.settimeout(30)
                        peer.connect(str(home / 'terminals.sock'))
                        peer.sendall((json.dumps(request) + '\n').encode())
                        return json.loads(peer.makefile().readline())
                return once(view=once(named=named)['id'], **request)

            def start(name, home=home):
                tmux('new-session', '-d', '-s', name, '-x', '120', '-y', '30', '-c', str(project),
                     '-e', f'CODEX_HOME={home}', str(codex))
                pids[name] = int(tmux('display-message', '-p', '-t', name, '#{pane_pid}'))
                wait_for(lambda: agent(name), lambda: f'{name} is not listed: {shown()}')
                wait_for(lambda: 'Ask Codex' in tmux('capture-pane', '-p', '-t', name), f'{name} drew nothing')

            def say(name, text):
                tmux('send-keys', '-t', name, '-l', text)
                tmux('send-keys', '-t', name, 'Enter')

            def titled(name, text):
                wait_for(lambda: text in tmux('display-message', '-p', '-t', name, '#{pane_title}'),
                         f'{name} is not titled {text}')

            def reads(name, state, title):
                """Terminal `name` shows the conversation `title`, in that state."""
                def ready():
                    one = agent(name)
                    return one and one['state'] == state and title in one['title'] \
                        and one['session_id'] == ask(title)['id'] and one
                return wait_for(ready, lambda: f'{name} does not read {state} and {title}: {shown()}')

            def unsure(name):
                one = agent(name)
                return one and one['state'] == 'unknown' and not one['session_id']

            def work(name, text, mark):
                """A turn of `text` whose command, allowed there, writes to `mark` until it ends."""
                say(name, text)
                reads(name, 'running', text)
                ask(text, run=f'while :; do echo tick >> {mark}; sleep .05; done')
                reads(name, 'approval', text)
                say(name, 'y')
                wait_for(mark.exists, 'the command did not run')

            def ticks(mark):
                return len(mark.read_text().splitlines())

            def stopped(mark):
                """Nothing more is written: the command has ended."""
                def still():
                    was = ticks(mark)
                    # sleep-ok: it checks that nothing is written meanwhile
                    time.sleep(.3)
                    return ticks(mark) == was
                wait_for(still, f'{mark.name} still runs: {shown()}')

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
            ask('ALPHA', finish=True)
            reads('first', 'input', 'ALPHA')
            assert agent('second')['state'] == 'running', shown()
            assert alpha['conversation_key'] != beta['conversation_key'], shown()
            assert sorted(one['pid'] for one in listed()) == sorted(pids.values()), f'the server is listed: {shown()}'
            for name, text in (('first', 'ALPHA'), ('second', 'BETA')):
                messages = control.call('read_agent_history', {'id': agent(name)['id']})['messages']
                assert messages[0]['owner'] and messages[0]['text'] == text, messages
            print('PASS two terminals of one server each show their own state, conversation, and title')

            key = [str(BINARY), 'agent', 'key']
            nested = ['sh', '-c', f'CODEX_THREAD_ID={ask("ALPHA")["id"]} "$@"; true', 'sh', *key]
            for tool in (key, nested):
                said = ask('BETA', tool=tool)['said'].strip()
                assert said == beta['conversation_key'], f'{tool}: {said}: {shown()}'
            print("PASS a tool the server runs is its conversation's agent, whatever one below it names")

            say('first', '/new')
            say('first', 'GAMMA')
            left = reads('first', 'running', 'GAMMA')
            print('PASS a new conversation shows while the server keeps the one before')

            def send(to, text):
                try:
                    return control.call('send_message', {'id': to['id'], 'text': text})
                except AssertionError as refused:
                    return {'submitted': False, 'message': str(refused)}

            def got(name, text):
                return text in Path(ask(name)['path']).read_text()

            say('first', '/resume BETA')
            sent = send(left, 'FOR GAMMA')
            assert sent['submitted'], sent
            titled('first', 'BETA | project')
            assert not send(left, 'LATE')['submitted']
            reads('first', 'running', 'BETA')
            reads('second', 'running', 'BETA')
            assert got('GAMMA', 'FOR GAMMA') and not got('BETA', 'FOR GAMMA'), shown()
            assert not got('GAMMA', 'LATE') and not got('BETA', 'LATE'), shown()
            print('PASS a message goes to its conversation as the terminal leaves it, and to none after')

            say('first', '/resume GAMMA')
            left = reads('first', 'running', 'GAMMA')
            sent = send(left, '/compact')
            assert sent['submitted'] and got('GAMMA', '/compact'), sent
            say('first', '/resume BETA')
            assert not send(left, '/early')['submitted'] and not got('BETA', '/early'), shown()
            say('first', '/resume GAMMA')
            left = reads('first', 'running', 'GAMMA')
            (home / 'lag').write_text('command')
            say('first', '/resume BETA')
            sent = send(left, '/late')
            assert not sent['submitted'] and 'not known' in sent['message'], sent
            assert got('BETA', '/late'), 'the command was to land in the other conversation'
            (home / 'lag').write_text('.3')
            reads('first', 'running', 'BETA')
            print('PASS a command typed as the terminal switches is never said to be sent')

            mark = project / 'shared'
            ask('BETA', finish=True)
            work('second', 'BETA', mark)
            reads('second', 'running', 'BETA')
            print('PASS an answered permission reads so while its command runs')

            closed = control.call('close_agent', {'id': agent('second')['id']})
            assert closed['terminated'] and 'Another terminal' in closed['continues'], closed
            was = ticks(mark)
            wait_for(lambda: ticks(mark) > was + 2, 'the turn another terminal shows ended')
            closed = control.call('close_agent', {'id': agent('first')['id']})
            assert closed['terminated'] and 'continues' not in closed, closed
            stopped(mark)
            assert alive(background), 'closing the terminals ended the server'
            print('PASS the last terminal closed ends its turn, one of two leaves it')

            start('left')
            mark = project / 'taken'
            work('left', 'THETA', mark)
            start('right')
            say('right', '/resume THETA')
            closed = control.call('close_agent', {'id': agent('left')['id']})
            assert closed['terminated'] and 'Another terminal' in closed['continues'], closed
            reads('right', 'running', 'THETA')
            was = ticks(mark)
            wait_for(lambda: ticks(mark) > was + 2, 'the turn a terminal had just switched to ended')
            closed = control.call('close_agent', {'id': agent('right')['id']})
            assert closed['terminated'] and 'continues' not in closed, closed
            stopped(mark)
            print('PASS a terminal closed as another switches to its conversation leaves the turn running')

            start('third')
            mark = project / 'alone'
            work('third', 'DELTA', mark)
            os.kill(pids['third'], signal.SIGKILL)
            wait_for(lambda: not agent('third'), 'the third terminal is still listed')
            start('fourth')
            say('fourth', '/resume DELTA')
            reads('fourth', 'running', 'DELTA')
            interrupted = control.call('interrupt_agent', {'id': agent('fourth')['id']})
            assert interrupted['interrupt_sent'], interrupted
            stopped(mark)
            wait_for(lambda: agent('fourth')['state'] in ('idle', 'input'), lambda: f'still working: {shown()}')
            settled = time.monotonic() + 4
            print("PASS a conversation whose terminal quit shows where it is resumed, and its turn ends there")

            start('one')
            mark = project / 'both'
            work('one', 'ZETA', mark)
            start('two')
            say('two', '/resume ZETA')
            reads('two', 'running', 'ZETA')
            reads('one', 'running', 'ZETA')
            def started(pid):
                return Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()[19]
            served = tmux('display-message', '-p', '#{pid}')
            boot = Path('/proc/sys/kernel/random/boot_id').read_text().strip()
            server = f'{tmux_socket},{served},{started(served)},{boot}'
            targets, entries = [], []
            for name in ('one', 'two'):
                session, pane = tmux('display-message', '-p', '-t', name, '#{session_id} #{pane_id}').split()
                targets.append(('session', {'server': server, 'target': session}))
                entries.append({
                    'boot': boot, 'server': server, 'pane': pane, 'tmux_session': session, 'provider': 'codex',
                    'pid': pids[name], 'process_start': started(pids[name]), 'session_id': agent(name)['session_id'],
                    'state': 'running', 'updated_ms': 1, 'title': 'ZETA', 'project': 'project', 'tab': name})
            plan = control.call('plan_selection', {'targets': targets, 'entries': entries})['plan']
            try:
                gone = [('session', {'server': 'gone', 'target': '$0'})]
                control.call('delete_selection', {'plan': {**plan, 'targets': targets + gone}})
            except AssertionError as refused:
                assert 'Terminal changed' in str(refused), refused
            else:
                raise AssertionError('a selection that changed was deleted')
            was = ticks(mark)
            wait_for(lambda: ticks(mark) > was + 2, 'a deletion that was refused ended the turn')
            # A terminal whose title just changed may be switching.
            wait_for(lambda: time.monotonic() > settled, 'the clock stands still')
            deleted = control.call('delete_selection', {'plan': plan})
            assert 'continues' not in deleted, deleted
            wait_for(lambda: not agent('one') and not agent('two'), lambda: f'deleted, still listed: {shown()}')
            stopped(mark)
            print('PASS two terminals of one conversation deleted at once end its turn')

            start('elsewhere', other)
            hung = int((other / 'ready').read_text())
            os.kill(hung, signal.SIGSTOP)
            say('elsewhere', 'STUCK')
            start('fifth')
            say('fifth', 'EPSILON')
            reads('fifth', 'running', 'EPSILON')
            print("PASS another home's server that hangs costs these terminals nothing")

            os.kill(background, signal.SIGKILL)
            wait_for(lambda: unsure('fourth') and unsure('fifth'),
                     lambda: f'a conversation outlived its server: {shown()}')
            print('PASS nothing outlives the server')
            control.close()
    finally:
        for ready in (home / 'ready', other / 'ready'):
            if ready.exists() and alive(int(ready.read_text())):
                os.kill(int(ready.read_text()), signal.SIGKILL)
        subprocess.run(['tmux', '-L', SERVER, 'kill-server'], env=ENV, capture_output=True, timeout=5)
