#!/usr/bin/env python3
"""Who the owner is, on an owned worker and tmux server: a caller whose terminal
nobody sees (a detached window, `run-shell -b`, a double-forked process) is
refused owner methods and told why, and keeps reads; one in a window a client
shows, or in a popup over it, is the owner; a connection refused in a hidden
window is the owner once its window shows, and stays so once hidden again. A
client shows a window while its own terminal shows: one in a hidden pane does
not, nor two that show only each other, nor one whose terminal cannot be read."""
import contextlib
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import owned_worker  # noqa: E402
from fixtures import build  # noqa: E402

BINARY = build.BIN / 'vendetta'

# Calls `method` once per line written to `<results>/<name>.in` on one
# connection, each answer to `<name>.N.json`; double-forks itself first with
# `--detach`, leaving its session and terminal.
PROBE = r'''
import json, os, signal, socket, sys, time
detach = sys.argv[1] == "--detach"
if detach:
    sys.argv.pop(1)
    # The pane closes as the first parent exits; its hangup must not reach a
    # child still on the way out of its session, as nohup does.
    signal.signal(signal.SIGHUP, signal.SIG_IGN)
    if os.fork():
        os._exit(0)
    os.setsid()
    if os.fork():
        os._exit(0)
path, results, name = sys.argv[1:4]
connection = socket.socket(socket.AF_UNIX); connection.connect(path)
stream = connection.makefile()
def call(id, method, params):
    connection.sendall((json.dumps({"type": "request", "id": id, "method": method, "params": params}) + "\n").encode())
    while True:
        frame = json.loads(stream.readline())
        if frame.get("id") == id:
            return frame
call(0, "hello", {"plugin": "probe", "protocol": 1})
asked = os.path.join(results, name + ".in")
done = 0
deadline = time.time() + 120
# Outside the tmux server, the background and double-forked probes outlive its
# kill-server; they end with the test's folder.
while time.time() < deadline and os.path.isdir(results):
    lines = open(asked).read().splitlines() if os.path.exists(asked) else []
    for line in lines[done:]:
        method, params = line.split(" ", 1)
        answer = call(done + 1, method, json.loads(params))
        done += 1
        partial = os.path.join(results, f"{name}.{done}.tmp")
        open(partial, "w").write(json.dumps(answer))
        os.rename(partial, os.path.join(results, f"{name}.{done}.json"))
    time.sleep(0.05)
'''

# Runs a command on a terminal it holds until its input closes, its own
# descriptors hidden from every other process of the user's, as root's are.
HOLDER = r'''
import ctypes, fcntl, os, pty, struct, sys, termios, threading
PR_SET_DUMPABLE = 4
pid, master = pty.fork()
if pid == 0:
    os.read(0, 1)
    os.execvp(sys.argv[1], sys.argv[1:])
assert ctypes.CDLL(None).prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) == 0
fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 120, 0, 0))
os.write(master, b"\n")
def drain():
    try:
        while os.read(master, 65536):
            pass
    except OSError:
        pass
threading.Thread(target=drain, daemon=True).start()
sys.stdin.read()
'''


def wait_for(check, message, timeout=20):
    deadline = time.time() + timeout
    while time.time() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError(message() if callable(message) else message)


def nested_clients(env, tmux, socket, window, ask, strict, refused, owner):
    """Clients attached from panes of the same server: each shows its session's
    window while the pane it draws in shows."""
    def run(*arguments):
        return subprocess.run([*tmux, *arguments], env=env, check=True, capture_output=True, text=True).stdout

    def clients():
        """Each client's terminal, and the session it shows."""
        return dict(line.split() for line in
                    run('list-clients', '-F', '#{client_tty} #{session_name}').splitlines())

    def shows(session, home):
        """A client showing `session`, in a window of its own of session `home`: its window."""
        pane, tty = run('new-window', '-d', '-t', f'{home}:', '-P', '-F', '#{window_id} #{pane_tty}',
                        shlex.join(['env', '-u', 'TMUX', *tmux, 'attach-session', '-t', session])).split()
        wait_for(lambda: clients().get(tty) == session, f'No client in {home} showed {session}')
        return pane

    def session(name):
        """A session whose only window runs the probe `name`."""
        run('new-session', '-d', '-s', name, '-n', 'first', '-x', '120', '-y', '30')
        window(name, detached=False, session=name)

    unseen = 'pane no client of yours shows'
    # Nobody is attached: the client in home's window draws where nobody looks.
    assert clients() == {}, clients()
    session('inner')
    refused(ask('inner', strict), unseen)
    first = shows('inner', 'home')
    refused(ask('inner', strict), unseen)
    # Through two: a client in `inner`, whose own client is in home.
    session('innermost')
    second = shows('innermost', 'inner')
    run('select-window', '-t', second)
    refused(ask('innermost', strict), unseen)
    print('PASS a client in a pane nobody sees shows nothing, nor does one inside it')

    # The owner's client, on another window of home and then on that one.
    with owned_worker.attach(socket, 'home', env):
        run('select-window', '-t', 'home:0')
        refused(ask('innermost', strict), unseen)
        run('select-window', '-t', first)
        owner(ask('innermost', strict))
        run('select-window', '-t', 'inner:inner')
        owner(ask('inner', strict))
    print('PASS a client in a pane the owner sees shows its window, through two too')

    # Two clients, each in the window the other shows.
    session('left')
    session('right')
    run('select-window', '-t', shows('right', 'left'))
    run('select-window', '-t', shows('left', 'right'))
    window('ring', detached=True, session='left')
    run('join-pane', '-d', '-s', 'left:ring', '-t', 'left:')
    refused(ask('ring', strict), unseen)
    # One in the window it shows itself.
    session('mirror')
    run('select-window', '-t', shows('mirror', 'mirror'))
    window('itself', detached=True, session='mirror')
    run('join-pane', '-d', '-s', 'mirror:itself', '-t', 'mirror:')
    refused(ask('itself', strict), unseen)
    print('PASS clients that show only each other, or themselves, show nothing')

    # A client on a terminal whose holder cannot be read.
    session('unread')
    holder = subprocess.Popen([sys.executable, '-c', HOLDER, *tmux, 'attach-session', '-t', 'unread'],
                              env=env, stdin=subprocess.PIPE)
    try:
        wait_for(lambda: 'unread' in clients().values(), 'The client on the unread terminal did not attach')
        refused(ask('unread', strict), 'no terminal or multiplexer could be found')
        print('PASS a client whose terminal cannot be read shows nothing')
    finally:
        holder.stdin.close()
        holder.wait(timeout=20)


def main():
    assert BINARY.is_file(), f'Build the test binary first: {BINARY}'
    with tempfile.TemporaryDirectory(prefix='vendetta-owner-') as directory:
        temp = Path(directory)
        state, config_home, runtime = temp / 'state', temp / 'config', temp / 'run'
        for folder in (state, config_home / 'vendetta', runtime):
            folder.mkdir(parents=True)
        runtime.chmod(0o700)
        socket = temp / 'tmux.sock'
        config = config_home / 'vendetta/config.toml'
        config.write_text(owned_worker.tmux_table(socket))
        env = {**os.environ, 'TERM': 'xterm-256color', 'XDG_STATE_HOME': str(state),
               'XDG_CONFIG_HOME': str(config_home), 'XDG_RUNTIME_DIR': str(runtime)}
        env.pop('TMUX', None)
        env.pop('TMUX_PANE', None)
        tmux = ['tmux', '-S', str(socket)]
        results = temp / 'results'
        results.mkdir()
        (temp / 'probe.py').write_text(PROBE)
        subprocess.run([*tmux, '-f', '/dev/null', 'new-session', '-d', '-s', 'home', '-x', '160', '-y', '44'],
                       env=env, check=True)
        client = popup = None
        try:
            with owned_worker.worker(BINARY, socket, config, env, temp / 'worker.log'):
                control = owned_worker.control_socket(env)
                gone = 'local:host:0000000000000000'
                strict = 'trust_project ' + json.dumps({'project_id': gone, 'trusted': False})
                read = 'schedule_snapshot {}'

                def probe(name, *, detach=False):
                    return [sys.executable, str(temp / 'probe.py'), *(['--detach'] if detach else []),
                            str(control), str(results), name]

                def ask(name, line, once=False):
                    with open(results / f'{name}.in', 'a') as asked:
                        asked.write(line + '\n')
                    count = len((results / f'{name}.in').read_text().splitlines())
                    answer = results / f'{name}.{count}.json'
                    read = json.loads(wait_for(lambda: answer.exists() and answer.read_text(),
                                               f'{name} did not answer {line}'))
                    # A worker just started, asked again as Vendetta's own client does.
                    starting = str(read.get('error')).startswith('worker_starting:') and not once
                    return ask(name, line) if starting else read

                def refused(answer, why):
                    error = answer.get('error') or ''
                    assert 'owner_only' in error and why in error, answer

                def owner(answer):
                    assert answer.get('result') == {'id': gone, 'trusted': False}, answer

                def window(name, *, detached, session='home'):
                    command = shlex.join(probe(name))
                    subprocess.run([*tmux, 'new-window', *(['-d'] if detached else []), '-t', f'{session}:',
                                    '-n', name, command], env=env, check=True)

                # Nobody sees these.
                window('detached', detached=True)
                refused(ask('detached', strict), 'pane no client of yours shows')
                assert 'result' in ask('detached', read), 'A read was refused in a detached window'
                subprocess.run([*tmux, 'run-shell', '-b', shlex.join(probe('background'))], env=env, check=True)
                refused(ask('background', strict), 'has no terminal')
                assert 'result' in ask('background', read), 'A read was refused to run-shell -b'
                subprocess.run([*tmux, 'new-window', '-d', '-t', 'home:', shlex.join(probe('forked', detach=True))],
                               env=env, check=True)
                refused(ask('forked', strict), 'has no terminal')
                print('PASS a detached window, run-shell -b, and a double fork are refused, and say why')

                # A window no client shows, then shown, on the same connection.
                window('hidden', detached=True)
                refused(ask('hidden', strict), 'pane no client of yours shows')
                client = owned_worker.attach(socket, 'home', env)
                refused(ask('hidden', strict), 'pane no client of yours shows')
                subprocess.run([*tmux, 'select-window', '-t', 'home:hidden'], env=env, check=True)
                owner(ask('hidden', strict))
                print('PASS a refused connection is the owner once its window shows')

                # A visible pane, and a popup over the client.
                window('visible', detached=False)
                owner(ask('visible', strict))
                # The grant stays with the connection once its window hides again.
                subprocess.run([*tmux, 'select-window', '-t', 'home:0'], env=env, check=True)
                owner(ask('hidden', strict))
                owner(ask('visible', strict))
                refused(ask('detached', strict), 'pane no client of yours shows')
                # display-popup waits for the popup to close.
                popup = subprocess.Popen([*tmux, 'display-popup', '-c', client.name, '-E',
                                          shlex.join(probe('popup'))], env=env)
                owner(ask('popup', strict))
                print('PASS a pane a client shows and a popup over it are the owner; a grant stays')

                # With the client gone, a popup's server shows nothing.
                client.close()
                client = None
                window('alone', detached=True)
                refused(ask('alone', strict), 'pane no client of yours shows')
                print('PASS a window is no one\'s once its client detaches')

                nested_clients(env, tmux, socket, window, ask, strict, refused, owner)

            hold = temp / 'hold'

            @contextlib.contextmanager
            def late_terminal(limit_ms):
                """A worker just started whose terminal plugin is held while `hold` exists."""
                hold.write_text('')
                held = f'while [ -e {hold} ]; do sleep .05; done; exec {BINARY.parent / "vendetta-terminal-tmux"}'
                config.write_text(owned_worker.tmux_table(socket) + f'command = {json.dumps(["sh", "-c", held])}\n'
                                  '[plugins.apps]\n[plugins.diff]\n')
                env['VENDETTA_TEST_WORKER_STARTING_MS'] = str(limit_ms)
                control.unlink(missing_ok=True)
                with ThreadPoolExecutor() as pool, contextlib.ExitStack() as stack:
                    started = pool.submit(stack.enter_context,
                                          owned_worker.worker(BINARY, socket, config, env, temp / 'worker.log'))
                    try:
                        wait_for(lambda: started.done() or control.exists(), 'The worker did not start')
                        yield
                    finally:
                        hold.unlink(missing_ok=True)
                        started.result(60)

            who = 'caller_identity {}'
            client = owned_worker.attach(socket, 'home', env)
            with late_terminal(60000):
                window('late', detached=False)
                for line in (strict, who):
                    answer = ask('late', line, once=True)
                    assert str(answer.get('error')).startswith('worker_starting:'), answer
                subprocess.run([*tmux, 'run-shell', '-b', shlex.join(probe('no-terminal'))], env=env, check=True)
                refused(ask('no-terminal', strict), 'has no terminal')
                hold.unlink()
                owner(ask('late', strict))
            print('PASS while a worker just started finds its terminals, a shell in one is asked again')
            with late_terminal(1000):
                window('silent', detached=False)
                refused(ask('silent', strict), 'is not answering')
                refused(ask('silent', who), 'is not answering; try again shortly')
                for name, command in (('diff', 'diff list'), ('apps', 'apps active')):
                    said, ended = results / f'{name}.said', results / f'{name}.ended'
                    subprocess.run([*tmux, 'new-window', '-t', 'home:',
                                    f'{BINARY} {command} > {said} 2>&1; echo $? > {ended}'], env=env, check=True)
                    code = wait_for(lambda: ended.exists() and ended.read_text().strip(), f'{command} did not end')
                    assert code != '0' and 'is not answering; try again shortly' in said.read_text(), (code, said.read_text())
                    assert 'in the config?' not in said.read_text(), said.read_text()
            print('PASS a terminal whose plugin stays silent is refused at the limit, by plugin commands too')
        finally:
            if popup:
                popup.kill()
                popup.wait()
            if client:
                client.close()
            subprocess.run([*tmux, 'kill-server'], env=env, capture_output=True)


if __name__ == '__main__':
    main()
