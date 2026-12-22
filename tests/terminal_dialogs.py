#!/usr/bin/env python3
"""A message waits for an open dialog in any terminal Vendetta can read.

A stand-in `codex` in a terminal that is not tmux, on an owned worker, draws the
folder-trust question it starts with, its composer, and its numbered model picker,
as Codex does, and logs each prompt and pick it is given:

- Just started, its trust question open: the owner's message is refused
  `terminal_prompt` and reaches nothing; a readiness check says the same; the
  question is mirrored with its options; and once its owner takes it there, with
  the Enter it asks for, the message goes.
- The model picker opened over its composer: the same, but the owner answers its
  card, and nobody else may; their pick types its digit.
- Its terminal cannot be read: the message is refused `screen_unread`, nothing typed,
  and so says the readiness check; whether a dialog is open is said to be unknown, an
  answer is refused, and the message goes once it can.
- An answer that leaves its dialog open, in a terminal that then cannot be read, is
  never told as given.

By default the terminal is a stand-in served by this test over the terminal protocol
(docs/terminal-protocol.md). With `--kitty` it is an owned hidden Kitty, where a
window scrolled back into its history holds the message too.

After cargo build --profile itest --locked:
    python3 tests/terminal_dialogs.py [--kitty]
Nothing reaches a real Codex.
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import pty
import shutil
import signal
import socket as sockets
import sys
import tempfile
import threading

import owned_worker
from fixtures import build  # noqa: E402
from fixtures.waiting import wait  # noqa: E402

BINARY = build.BIN / 'vendetta'
HOOK = build.BIN / 'vendetta-harness-codex'
KITTY_PLUGIN = build.BIN / 'vendetta-terminal-kitty'
KIND = 'standin'

CODEX = r'''
import json, os, subprocess, sys, tty
LOG, HOOK = sys.argv[1], sys.argv[2]
HEAD = ["╭──────────────────────────────╮", "│ >_ OpenAI Codex (v0.153.4)   │",
        "╰──────────────────────────────╯", ""]
VIEWS = {
    "composer": ["› Ask Codex to do anything", "", "  gpt-6 xhigh · ~/project"],
    "trust": ["> You are in /project", "", "  Do you trust the contents of this directory?", "",
              "› 1. Yes, continue", "  2. No, quit", "", "  Press enter to continue"],
    "picker": ["  Select Model and Effort", "", "› 1. alpha-model (default)  The first model.",
               "  2. beta-model  The second model.", "", "  Press enter to confirm or esc to go back"],
    # One that only highlights a digit's row.
    "stuck": ["  Choose a Row", "", "› 1. first", "  2. second", "", "  Press enter to confirm"],
}
view, typed = "trust", ""

def log(**entry):
    with open(LOG, "a") as out:
        out.write(json.dumps(entry) + "\n")

def draw():
    lines = HEAD + VIEWS[view]
    if view == "composer" and typed:
        lines = HEAD + ["› " + typed] + VIEWS[view][1:]
    sys.stdout.write("\x1b[H\x1b[2J" + "\r\n".join(lines))
    sys.stdout.flush()

tty.setraw(0)
# What the terminal held before it: history to scroll back into.
sys.stdout.write("".join(f"earlier line {n}\r\n" for n in range(200)))
draw()
while True:
    data = os.read(0, 4096).decode(errors="replace")
    if not data:
        break
    for key in data.replace("\x1b[200~", "").replace("\x1b[201~", ""):
        if view != "composer":
            if view == "trust" and key == "1":
                pass  # Codex only highlights it: Enter takes it.
            elif view == "trust" and key == "\r":
                log(trusted=True)
                # Its SessionStart hook runs only past the question.
                subprocess.run([HOOK, "hook"], input=json.dumps({"session_id": "dialogs-session",
                               "hook_event_name": "SessionStart"}), text=True, timeout=30)
                view = "composer"
            elif view == "stuck" and key.isdigit():
                log(highlighted=key)
            elif view == "stuck" and key == "\r":
                view = "composer"
            elif view == "picker" and (key == "\r" or key.isdigit()):
                log(picked=key)
                view = "composer"
            elif key == "\x1b":
                view = "composer"
            else:
                log(stray=key, view=view)
        elif key in "\r\n":
            if typed in ("/model", "/stuck"):
                view = {"/model": "picker", "/stuck": "stuck"}[typed]
            elif typed:
                log(prompt=typed)
            typed = ""
        elif key != "\x1b":
            typed += key
    draw()
'''


class StandIn:
    """A terminal of one pane, served over the terminal protocol: a pseudo-terminal
    whose screen is what was drawn since it was last cleared. `reads` turned off, it
    answers a capture with an error, as a terminal that cannot be read does."""

    def __init__(self, env, command, cwd):
        self.reads = True
        self.drawn = b''
        self.pid, self.master = pty.fork()
        if self.pid == 0:
            os.chdir(cwd)
            os.execve(command, [command], env)
        threading.Thread(target=self.read, daemon=True).start()
        me = os.getpid()
        start = Path(f'/proc/{me}/stat').read_text().rsplit(')', 1)[1].split()[19]
        boot = Path('/proc/sys/kernel/random/boot_id').read_text().strip()
        self.server = f'{KIND}:dialogs,{me},{start},{boot}'
        self.pane = dict(server=self.server, session='s1', session_name='dialogs', managed_project=None,
                         attached=True, activity=1, window='w1', window_index=0, window_name='codex',
                         window_active=True, id='p1', index=0, active=True, pid=self.pid, command='codex',
                         title='codex', cwd=str(cwd), dead=False)
        path = owned_worker.terminal_socket(env, KIND)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.parent.chmod(0o700)
        path.parent.parent.chmod(0o700)
        self.listener = sockets.socket(sockets.AF_UNIX)
        self.listener.bind(str(path))
        path.chmod(0o600)
        self.listener.listen()
        threading.Thread(target=self.serve, daemon=True).start()

    def read(self):
        with contextlib.suppress(OSError):
            while chunk := os.read(self.master, 65536):
                self.drawn = (self.drawn + chunk).rpartition(b'\x1b[2J')[2]

    def text(self):
        return self.drawn.decode(errors='replace').replace('\r\n', '\n')

    def serve(self):
        with contextlib.suppress(OSError):
            while True:
                connection, _ = self.listener.accept()
                threading.Thread(target=self.connection, args=(connection,), daemon=True).start()

    def connection(self, connection):
        with contextlib.suppress(OSError), connection, connection.makefile('rwb') as stream:
            for line in stream:
                request = json.loads(line)
                try:
                    answer = {'ok': self.answer(request['method'], request.get('params') or {})}
                except ValueError as error:
                    answer = {'error': str(error)}
                stream.write(json.dumps(answer).encode() + b'\n')
                stream.flush()

    def answer(self, method, params):
        if method == 'hello':
            return {'kind': KIND, 'persistent': False}
        if method == 'server_key':
            return self.server
        if method == 'hosts':
            return [self.server]
        if method == 'panes':
            return [self.pane]
        if method == 'sessions':
            return [self.server, []]
        if method in ('viewports', 'recent_panes'):
            return []
        if method == 'input_activity':
            return ''
        if method == 'input_revisions':
            return ''
        if method in ('current_viewport', 'current_pane', 'placement'):
            return None
        if method == 'capture' and self.reads:
            assert params['pane']['server'] == self.server, params
            return self.text()
        if method == 'input':
            assert params['pin']['pid'] == self.pid, params
            (kind, value), = params['input'].items()
            if kind == 'key':
                value = {'enter': '\r', 'escape': '\x1b'}.get(value['key'], value['key'])
            os.write(self.master, (value + '\r' * (kind == 'submit')).encode())
            return None
        raise ValueError(f'This terminal cannot do {method}')

    def type(self, text):
        os.write(self.master, text.encode())

    def readable(self, reads):
        self.reads = reads

    def close(self):
        self.listener.close()
        with contextlib.suppress(ProcessLookupError):
            os.kill(self.pid, signal.SIGTERM)
        os.waitpid(self.pid, 0)


class KittyWindow:
    """The stand-in Codex in a window of an owned hidden Kitty."""

    def __init__(self, kitty, env, command, cwd):
        self.kitty = kitty
        self.kitten = Path(env['XDG_STATE_HOME']) / 'vendetta/kitty/vendetta_kitten.py'
        self.window = kitty.tab(env, f"--env=XDG_RUNTIME_DIR={env['XDG_RUNTIME_DIR']}", str(command), cwd=str(cwd))

    def text(self):
        return self.kitty.text(self.window)

    def type(self, text):
        self.kitty.run('send-text', '--match', f'id:{self.window}', text.replace('\r', '\\r'))

    def scroll(self, where):
        self.kitty.run('scroll-window', '--match', f'id:{self.window}', where)

    def readable(self, reads):
        # Kitty reads its screen through the plugin's kitten: without it, it cannot.
        away = self.kitten.with_suffix('.away')
        (away.rename(self.kitten) if reads else self.kitten.rename(away))

    def close(self):
        pass


def check(terminal, env, log):
    control = owned_worker.Control(env, 'terminal-dialogs-test')

    def logged():
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []

    def agent():
        return next((listed for listed in control.call('list_agents')['agents']
                     if listed['provider'] == 'codex'), None)

    def send(text):
        return control.call('send_message', {'id': agent()['id'], 'text': text})

    def dialog():
        return control.call('read_agent_dialog', {'id': agent()['id']})['dialog']

    def pick(shown, label):
        option = [o['label'] for o in shown['options']].index(label)
        return {'id': agent()['id'], 'dialog_id': shown['id'], 'option': option}

    def refused(text, reason):
        before = logged()
        receipt = send(text)
        assert receipt.get('rejected') is True and receipt.get('reason') == reason, \
            (receipt, logged(), terminal.text())
        checked = control.call('read_agent', {'id': agent()['id'], 'lines': 1, 'check_input': True})
        assert checked['input_ready'] is False and checked['input_blocked_reason'] == reason, checked
        assert checked.get('unread', False) is (reason == 'screen_unread'), checked
        assert logged() == before, logged()

    def reached(text):
        receipt = send(text)
        assert receipt.get('submitted') is True, (receipt, terminal.text())
        wait(lambda: {'prompt': text} in logged(), lambda: f'{text!r} was not given: {logged()}', every=.05)

    def mirrored(labels, title):
        shown = wait(dialog, lambda: f'No dialog read:\n{terminal.text()}', every=.05)
        assert [o['label'] for o in shown['options']] == labels, shown
        assert title in shown['question'], shown
        return shown

    def answered(labels, label, title, entry):
        shown = mirrored(labels, title)
        before = logged()
        denied = owned_worker.call_without_terminal(env, 'answer_agent_dialog', pick(shown, label),
                                                    agent()['process_key'])
        assert denied.get('error') is not None and logged() == before, (denied, logged())
        receipt = control.call('answer_agent_dialog', pick(shown, label))
        assert receipt.get('answered') is True, (receipt, terminal.text())
        assert logged() == [*before, entry], logged()
        assert dialog() is None, terminal.text()

    trust = ['Yes, continue', 'No, quit', 'Cancel (Esc)', 'Leave it']
    models = ['alpha-model (default)', 'beta-model', 'Cancel (Esc)', 'Leave it']

    wait(lambda: 'Do you trust' in terminal.text(), lambda: f'The question never showed:\n{terminal.text()}')
    wait(lambda: (found := agent()) and found['state'] == 'idle' and found['pane'],
         lambda: f'Not listed idle in its terminal: {agent()}')
    refused('THE FIRST MESSAGE', 'terminal_prompt')
    mirrored(trust, 'Do you trust the contents')
    terminal.type('\r')
    wait(lambda: 'Ask Codex' in terminal.text(), lambda: f'No composer:\n{terminal.text()}')
    reached('THE FIRST MESSAGE')
    print('PASS the first message waits for the trust question, whose card shows its options')

    def open_picker(command='/model', title='Select Model'):
        terminal.type(command)
        wait(lambda: command in terminal.text(), lambda: f'{command} was not typed:\n{terminal.text()}', every=.05)
        terminal.type('\r')
        wait(lambda: title in terminal.text(), lambda: f'No picker:\n{terminal.text()}', every=.05)

    open_picker()
    refused('AFTER THE PICK', 'terminal_prompt')
    answered(models, 'beta-model', 'Select Model and Effort', {'picked': '2'})
    reached('AFTER THE PICK')
    print('PASS a picker over the composer holds messages until its pick, which is the owner\'s alone')

    if isinstance(terminal, KittyWindow):
        open_picker()
        terminal.scroll('start')
        assert 'Select Model' not in terminal.text(), 'The window did not scroll back'
        refused('SCROLLED BACK', 'terminal_prompt')
        answered(models, 'alpha-model (default)', 'Select Model and Effort', {'picked': '1'})
        reached('SCROLLED BACK')
        terminal.scroll('end')
        print('PASS a dialog holds messages while its window is scrolled back')

    open_picker()
    shown, picked = mirrored(models, 'Select Model and Effort'), len(logged())
    terminal.readable(False)
    try:
        refused('UNSEEN', 'screen_unread')
        read = control.call('read_agent_dialog', {'id': agent()['id']})
        assert read['dialog'] is None and read['unread'] is True, read
        receipt = control.call('answer_agent_dialog', pick(shown, 'beta-model'))
        assert receipt.get('rejected') is True and receipt.get('reason') == 'screen_unread', receipt
        assert len(logged()) == picked, logged()
    finally:
        terminal.readable(True)
    answered(models, 'beta-model', 'Select Model and Effort', {'picked': '2'})
    reached('UNSEEN')
    print('PASS a terminal that cannot be read is not typed into, and is again once it can')

    open_picker('/stuck', 'Choose a Row')
    shown = mirrored(['first', 'second', 'Cancel (Esc)', 'Leave it'], 'Choose a Row')
    # Answered on a connection of its own, which lists the agent for itself.
    other, given = owned_worker.Control(env, 'terminal-dialogs-answer'), []
    listed, = other.call('list_agents')['agents']
    answer = {**pick(shown, 'second'), 'id': listed['id']}
    answering = threading.Thread(target=lambda: given.append(other.call('answer_agent_dialog', answer)))
    answering.start()
    wait(lambda: {'highlighted': '2'} in logged(), lambda: f'The pick was not typed: {given}, {logged()}', every=.02)
    terminal.readable(False)
    try:
        answering.join(30)
    finally:
        terminal.readable(True)
    assert given and given[0]['answered'] is False and given[0]['reason'] == 'not_closed', given
    assert 'Choose a Row' in terminal.text(), terminal.text()
    terminal.type('\r')
    reached('AFTER THE ROW')
    other.close()
    print('PASS an answer is not told as given while its dialog may still be open')
    assert not any('stray' in entry for entry in logged()), logged()
    control.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--kitty', action='store_true', help='in an owned hidden Kitty (needs a display)')
    options = parser.parse_args()
    assert BINARY.is_file(), 'Build the test binaries first'
    env = {**os.environ, 'TERM': 'xterm-256color', 'VENDETTA_TEST_AGENT_SCAN_MS': '200',
           'VENDETTA_TEST_DIALOG_CLOSE_MS': '2000'}
    for key in ('TMUX', 'TMUX_PANE', 'NO_COLOR', 'CODEX_HOME', 'CODEX_THREAD_ID',
                'KITTY_WINDOW_ID', 'KITTY_PID', 'KITTY_LISTEN_ON', 'KITTY_CONFIG_DIRECTORY'):
        env.pop(key, None)
    with tempfile.TemporaryDirectory(prefix='vt-td-', dir='/tmp') as temporary:
        temp = Path(temporary)
        env.update(XDG_STATE_HOME=str(temp / 'state'), XDG_CONFIG_HOME=str(temp / 'config'))
        (temp / 'state/vendetta').mkdir(parents=True, mode=0o700)
        project = temp / 'project'
        (project / '.git').mkdir(parents=True)
        log = temp / 'codex.jsonl'
        (temp / 'bin').mkdir()
        script = temp / 'stand_in.py'
        script.write_text(CODEX)
        codex = temp / 'bin/codex'
        codex.write_text(f'#!{sys.executable}\nimport runpy, sys\n'
                         f'sys.argv[1:] = [{str(log)!r}, {str(HOOK)!r}]\n'
                         f'runpy.run_path({str(script)!r}, run_name="__main__")\n')
        codex.chmod(0o755)
        env['PATH'] = f"{temp / 'bin'}{os.pathsep}{env['PATH']}"
        config = temp / 'worker.toml'
        config.write_text('[plugins.terminal-tmux]\nenabled = false\n')
        kitty = None
        with contextlib.ExitStack() as cleanup:
            if options.kitty:
                if not shutil.which('kitty'):
                    print('SKIP Kitty is not installed')
                    return
                from kitty_terminal import Kitty
                kitty_conf = temp / 'config/kitty/kitty.conf'
                kitty_conf.parent.mkdir(parents=True)
                kitty_conf.write_text('')
                kitty = Kitty(temp, env, config=kitty_conf)
                cleanup.callback(kitty.close)
                config.write_text(config.read_text()
                                  + f'[plugins.terminal-kitty]\ncommand = [{json.dumps(str(KITTY_PLUGIN))}]\n'
                                  f'sockets = ["unix:{kitty.socket}"]\npopup = "overlay"\n')
            try:
                with owned_worker.worker(BINARY, temp / 'no-tmux', config, env, temp / 'worker.log'):
                    terminal = KittyWindow(kitty, env, codex, project) if kitty else StandIn(env, str(codex), project)
                    cleanup.callback(terminal.close)
                    check(terminal, env, log)
            except BaseException:
                with contextlib.suppress(OSError):
                    print((temp / 'worker.log').read_text(errors='replace')[-3000:])
                raise


if __name__ == '__main__':
    main()
