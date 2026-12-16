#!/usr/bin/env python3
"""The real Antigravity CLI (`agy`) under an owned worker.

One agy session runs on an owned tmux server in a project of its own, with
Vendetta's agy plugin laid out as `install` writes it, in the project's
`.agents/plugins/vendetta` (agy loads a workspace's plugins as its global
ones), its hooks running the build's `vendetta-harness-agy`. Then:

- its start is listed idle (agy runs its first hook with its first prompt), and
  its conversation carries the owner's note as a system message;
- a message runs a turn, read running, then done, its reply read from its
  transcript;
- its question (`ask_question`) holds the terminal: a message is refused
  `terminal_prompt`, the dialog reads its options, the owner's pick answers it;
- a permission prompt (agy's default mode) likewise, the owner's "Yes" runs
  the command;
- a reply naming a `vendetta://` link that opens nothing goes back once, and
  only the fixed reply is read;
- an interrupt (Ctrl+C) leaves it idle, `Interrupted`, though agy runs no hook.
- its permission prompt, which no hook tells of either, reads as input;
- its title is the one agy writes into its index as its first turn ends, shown
  while it runs.

Then a second agy, unattended (`--dangerously-skip-permissions`) as the
owner's agents run, has every control the apps give it checked end to end:
- its first prompt, sent as soon as it is listed, is refused while agy draws
  its sign-in splash and taken once its prompt shows;
- a background task it leaves running reads running, its detail naming the
  task; an interrupt kills the task without leaving agy asking for Ctrl+C
  again to exit, reads idle, and a send 3 s later is answered (#520);
- an interrupt mid-turn with a background task stops both;
- a send while it works is queued and answered after the turn;
- in a narrow pane (33 columns) it reads, takes sends, closes the `?` help
  for one, takes a long multi-line send, and two sends mid-turn, queued cut
  short and then joined into one prompt, are each taken and read, not errors; an
  interrupt kills its task through the cut-short `/tasks`;
- a send agy never takes (its process frozen) is an error, never submitted;
- an effort switch reaches its footer; a model agy refuses, or a switch it
  never takes (frozen), is an error, not `changed`; a restart and a close then resume
  keep its conversation and take a send, the resumed one showing its title;
- with a background task running, an interrupt lets `delete_agent` delete it.

Needs `agy` signed in; it uses the account's quota on its cheapest model.
Its conversation is deleted from agy at the end.

After cargo build --profile itest --locked:
    python3 tests/agy_live.py
"""
import contextlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time

import owned_worker
from fixtures import build  # noqa: E402

AGY = shutil.which('agy')
if not AGY:
    print('SKIP agy is not installed')
    sys.exit(0)

BINARY = build.BIN / 'vendetta'
HOOK = build.BIN / 'vendetta-harness-agy'
SERVER = f'vendetta-agy-live-{os.getpid()}'
MODEL = os.environ.get('VENDETTA_TEST_AGY_MODEL', 'gemini-4-hydrogen-low')
TURN = int(os.environ.get('VENDETTA_TEST_AGY_TURN_MS', '120000')) / 1000
ENV = {**os.environ, 'TERM': 'xterm-256color', 'VENDETTA_TEST_AGENT_SCAN_MS': '200'}
for key in ('TMUX', 'TMUX_PANE', 'NO_COLOR', 'VENDETTA_AGENT'):
    ENV.pop(key, None)
def quota_left():
    """Whether agy's weekly quota has anything left: none fails every turn, the prompt recorded,
    no reply."""
    try:
        usage = json.loads(subprocess.run([AGY, 'usage', '--json'], capture_output=True, text=True,
                                          timeout=30, env=ENV).stdout)
        buckets = [b for g in usage['command']['data']['groups'] for b in g['buckets']]
    except (subprocess.TimeoutExpired, ValueError, KeyError, TypeError):
        return True
    return not buckets or any(b.get('remaining_fraction', 1) > 0 for b in buckets)


if not quota_left():
    print('SKIP agy\'s weekly quota is used up')
    sys.exit(0)

NOTE = 'The owner may follow and answer this session away from this terminal'


def tmux(*args):
    return subprocess.check_output(['tmux', '-L', SERVER, *args], env=ENV, text=True, timeout=10).rstrip('\n')


def indexed_title(conversation):
    """The title agy's index holds for `conversation`, read as the plugin reads it."""
    index = Path.home() / '.gemini/antigravity-cli/conversation_summaries.db'
    try:
        with contextlib.closing(sqlite3.connect(f'file:{index}?mode=ro', uri=True, timeout=.2)) as db:
            row = db.execute('SELECT title FROM conversation_summaries WHERE conversation_id = ?',
                             (conversation,)).fetchone()
    except sqlite3.Error:
        return None
    return (row[0] or '').strip() if row else None


def wait_for(fn, message, timeout=TURN, every=.2):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := fn():
            return result
        time.sleep(every)
    raise AssertionError(message() if callable(message) else message)


def lay_out_plugin(project):
    """The plugin `install` writes, in the project's own customizations."""
    folder = project / '.agents/plugins/vendetta'
    folder.mkdir(parents=True)
    (folder / 'plugin.json').write_text(json.dumps({'name': 'vendetta'}))
    command = f"'{HOOK}' hook 2>/dev/null || true"
    handler = {'type': 'command', 'command': command, 'timeout': 10}
    events = {}
    for event in ('SessionStart', 'PreInvocation', 'PreToolUse', 'PostToolUse', 'PostInvocation', 'Stop'):
        events[event] = ([{'matcher': '*', 'hooks': [handler]}] if event.endswith('ToolUse') else [handler])
    (folder / 'hooks.json').write_text(json.dumps({'vendetta': events}))


AGY_SETTINGS = Path.home() / '.gemini/antigravity-cli/settings.json'


def untrust(temp):
    """Drops the folders under `temp` a launch trusted in agy's settings."""
    try:
        settings = json.loads(AGY_SETTINGS.read_text())
    except (OSError, ValueError):
        return
    trusted = settings.get('trustedWorkspaces')
    if not isinstance(trusted, list):
        return
    kept = [folder for folder in trusted if not str(folder).startswith(str(temp))]
    if kept != trusted:
        settings['trustedWorkspaces'] = kept
        written = AGY_SETTINGS.with_name(f'.settings.json.agy-live-{os.getpid()}')
        written.write_text(json.dumps(settings, indent=2) + '\n')
        written.chmod(0o600)
        written.replace(AGY_SETTINGS)


with tempfile.TemporaryDirectory(prefix='vt-agy-', dir='/tmp') as temporary:
    temp = Path(temporary)
    ENV.update(XDG_STATE_HOME=str(temp / 'state'), XDG_RUNTIME_DIR=str(temp / 'runtime'))
    (temp / 'runtime').mkdir(mode=0o700)
    project = temp / 'project'
    project.mkdir()
    subprocess.run(['git', 'init', '-q', str(project)], check=True, env=ENV)
    lay_out_plugin(project)
    settings = json.dumps({'trustedWorkspaces': [str(project)]})
    tmux('-f', '/dev/null', 'new-session', '-d', '-s', 'agy', '-x', '160', '-y', '45',
         '-c', str(project), AGY, '--settings', settings, '--model', MODEL, '--effort', 'low')
    socket = tmux('display-message', '-p', '#{socket_path}')
    config = temp / 'worker.toml'
    config.write_text(f'[plugins.terminal-tmux]\nsocket = "{socket}"\n[plugins.harness-agy]\n')
    conversation = process = None
    conversations = []
    processes = []

    def screen():
        return tmux('capture-pane', '-p', '-t', 'agy')

    try:
        with owned_worker.worker(BINARY, socket, config, ENV, temp / 'worker.log'):
            control = owned_worker.Control(ENV, 'agy-live-test')
            first = int(tmux('display-message', '-p', '-t', 'agy', '#{pane_pid}'))

            def agent():
                global conversation, process
                listed = next((listed for listed in control.call('list_agents')['agents']
                               if listed['provider'] == 'agy' and listed['pid'] == first), None)
                if listed:
                    process = listed['pid']
                    conversation = listed['session_id'] or conversation
                return listed

            def state():
                return (agent() or {}).get('state')

            def send(text):
                return control.call('send_message', {'id': agent()['id'], 'text': text})

            def dialog():
                return control.call('read_agent_dialog', {'id': agent()['id'], 'screen': True})['dialog']

            def answer(shown, label):
                labels = [o['label'] for o in shown['options']]
                return control.call('answer_agent_dialog', {'id': agent()['id'], 'dialog_id': shown['id'],
                                                             'option': labels.index(label)})

            def replies():
                if not agent()['session_id']:
                    return []  # no conversation before its first prompt
                # since_start gives the cursor at the first prompt after agy started.
                key = agent()['id']
                read = control.call('read_agent_messages', {'id': key, 'since_start': True})
                texts = []
                while True:
                    read = control.call('read_agent_messages', {'id': key, 'cursor': read['cursor']})
                    texts += [message['text'] for message in read.get('messages', [])]
                    if not read.get('has_more'):
                        return texts

            def log():
                return '\n'.join((temp / 'worker.log').read_text(errors='replace').splitlines()[-40:])

            def raw():
                try:
                    return control.call('read_agent_messages', {'id': agent()['id'], 'since_start': True})
                except AssertionError as error:
                    return error

            def turn(text):
                before = len(replies())
                receipt = send(text)
                assert receipt.get('submitted') is True, receipt
                wait_for(lambda: len(replies()) > before and state() != 'running',
                         lambda: f'No reply to {text!r}: {agent()}\n{raw()}\n{screen()}\n{log()}')
                return replies()[before:]

            wait_for(lambda: state() == 'idle', lambda: f'agy is not listed idle:\n{screen()}')
            # What is typed before agy draws its prompt is lost: its blank screen reads as starting.
            wait_for(lambda: control.call('read_agent', {'id': agent()['id'], 'lines': 1,
                                                         'check_input': True})['input_ready'],
                     lambda: f'agy never took input:\n{screen()}', timeout=30)
            print('PASS its start is listed idle, before its first prompt runs any hook, and takes input once drawn')

            said = turn('Reply with the single word PONG and nothing else.')
            assert any('PONG' in text for text in said), said
            agent()
            transcript = (Path.home() / '.gemini/antigravity-cli/brain' / conversation
                          / '.system_generated/logs/transcript_full.jsonl')
            records = [json.loads(line) for line in transcript.read_text().splitlines()]
            assert any(record.get('type') == 'SYSTEM_MESSAGE' and NOTE in record.get('content', '')
                       for record in records), 'the owner note was not given'
            print('PASS a turn runs and its reply is read; the conversation has the owner note')

            # agy titles a conversation in its index as its first turn ends; the running agent
            # shows that title within seconds.
            title = wait_for(lambda: indexed_title(conversation), 'agy never titled the conversation')
            wait_for(lambda: (agent() or {}).get('title') == title,
                     lambda: f'Not titled {title!r} while it runs: {agent()}', timeout=15)
            print("PASS its title is agy's own, read from its index while it runs")

            receipt = send('Use your ask_question tool to ask me whether I prefer red or blue, '
                           'with exactly those two options. Then reply with the color I picked.')
            assert receipt.get('submitted') is True, receipt
            wait_for(lambda: 'Write-in' in screen(), lambda: f'No question drawn:\n{screen()}')
            refused = send('SENT OVER THE QUESTION')
            assert refused.get('rejected') is True and refused.get('reason') == 'terminal_prompt', refused
            shown = wait_for(dialog, lambda: f'No dialog read:\n{screen()}')
            labels = [o['label'] for o in shown['options']]
            assert [label.lower() for label in labels[:2]] == ['red', 'blue'], shown
            picked = answer(shown, labels[1])
            assert picked.get('answered') is True, (picked, screen())
            wait_for(lambda: state() != 'running' and any('blue' in text.lower() for text in replies()),
                     lambda: f'The pick was not taken:\n{screen()}')
            print('PASS its question is refused typed input, read as a dialog, and answered by the pick')

            # agy's default mode asks before a command; the footer names any other.
            for _ in range(4):
                footer = screen().splitlines()[-1]
                if not any(mode in footer for mode in ('auto ·', 'plan ·', 'accept-edits ·')):
                    break
                tmux('send-keys', '-t', 'agy', 'BTab')
                time.sleep(.5)
            made = project / 'made-by-agy.txt'
            receipt = send(f'Run exactly this shell command and nothing else: touch {made}')
            assert receipt.get('submitted') is True, receipt
            wait_for(lambda: 'Requesting permission' in screen(), lambda: f'No permission prompt:\n{screen()}')
            # No hook tells of it: the worker reads it off the pane.
            wait_for(lambda: (agent() or {}).get('detail') == 'Permission needed' and state() == 'input',
                     lambda: f'Not read as a permission prompt: {agent()}', timeout=20)
            refused = send('SENT OVER THE PROMPT')
            assert refused.get('reason') == 'terminal_prompt', refused
            shown = wait_for(dialog, lambda: f'No dialog read:\n{screen()}')
            assert 'touch' in (shown.get('question') or ''), shown
            yes = next(o['label'] for o in shown['options'] if o['label'].startswith('Yes, run'))
            assert answer(shown, yes).get('answered') is True, screen()
            wait_for(made.exists, lambda: f'The command did not run:\n{screen()}')
            wait_for(lambda: state() != 'running', lambda: f'The turn did not end:\n{screen()}')
            print('PASS a permission prompt reads as input off the pane, is answered from the dialog, and its command runs')

            before = len(replies())
            said = turn('Reply with exactly this line: see vendetta://conversation/agy-live-no-such-agent')
            records = [json.loads(line) for line in transcript.read_text().splitlines()]
            assert any('Stop hook blocked termination: Vendetta: these links' in record.get('content', '')
                       for record in records), 'the reply was not sent back'
            # The reply as first written never reaches the owner; the fixed one may name the link.
            later = replies()[before:]
            assert later and not any(text.strip().startswith('see vendetta://') for text in later), later
            print('PASS a reply with a broken vendetta:// link goes back once, and only the fixed one is read')

            receipt = send('Write a 1500-word essay about rivers in your reply.')
            assert receipt.get('submitted') is True, receipt
            wait_for(lambda: state() == 'running', 'the essay turn is not running')
            # Interrupted once agy has taken the prompt into its transcript.
            wait_for(lambda: 'essay about rivers' in transcript.read_text(), 'the essay prompt is not recorded')
            interrupted = control.call('interrupt_agent', {'id': agent()['id']})
            assert interrupted.get('interrupt_sent') is True, interrupted
            wait_for(lambda: state() == 'idle', lambda: f'Not idle after the interrupt: {agent()}\n{screen()}', timeout=20)
            assert 'Interrupted' in (agent().get('detail') or ''), agent()
            print('PASS an interrupt leaves it idle, read off its transcript or screen')


            # The second agy: unattended, as the owner's agents run.
            second = temp / 'second'
            second.mkdir()
            subprocess.run(['git', 'init', '-q', str(second)], check=True, env=ENV)
            lay_out_plugin(second)
            settings = json.dumps({'trustedWorkspaces': [str(second)]})
            # In a scope of its own, so it can be frozen: tmux resumes a stopped pane process.
            scope = f'vt-agy-live-{os.getpid()}'
            slice_ = [f'--slice={os.environ["VENDETTA_TEST_SLICE"]}'] if os.environ.get('VENDETTA_TEST_SLICE') else []
            # systemd reaches the user's manager through the outer runtime folder; agy keeps the test's.
            outer = os.environ.get('XDG_RUNTIME_DIR', f'/run/user/{os.getuid()}')
            tmux('new-session', '-d', '-s', 'agy2', '-x', '160', '-y', '45', '-c', str(second),
                 'env', f'XDG_RUNTIME_DIR={outer}', 'systemd-run', '--user', '--scope', '--quiet', '--collect',
                 f'--unit={scope}', *slice_, 'env', f'XDG_RUNTIME_DIR={ENV["XDG_RUNTIME_DIR"]}', AGY,
                 '--settings', settings, '--model', MODEL, '--effort', 'low', '--dangerously-skip-permissions')
            mine = {'pid': int(tmux('display-message', '-p', '-t', 'agy2', '#{pane_pid}')), 'session': None}
            processes.append(mine['pid'])

            def agent2():
                listed = [a for a in control.call('list_agents')['agents'] if a['provider'] == 'agy']
                found = next((a for a in listed if mine['session'] and a['session_id'] == mine['session']),
                             None) or next((a for a in listed if a['pid'] == mine['pid']), None)
                if found:
                    if found['pid'] != mine['pid']:
                        mine['pid'] = found['pid']
                        processes.append(found['pid'])
                    if found['session_id'] and found['session_id'] != mine['session']:
                        mine['session'] = found['session_id']
                        conversations.append(found['session_id'])
                return found

            def state2():
                return (agent2() or {}).get('state')

            def screen2():
                """The pane agy runs in: its own, or a launcher's it runs under."""
                pid = mine['pid']
                parent = None
                try:
                    parent = int(Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()[1])
                except (OSError, ValueError, IndexError):
                    pass
                for line in tmux('list-panes', '-a', '-F', '#{pane_id} #{pane_pid}').splitlines():
                    pane, pane_pid = line.split()
                    if int(pane_pid) in (pid, parent):
                        return tmux('capture-pane', '-p', '-t', pane)
                return '(no pane)'

            def call2(method, params=None, **options):
                return control.call(method, {'id': agent2()['id'], **(params or {})}, **options)

            def replies2():
                found = agent2()
                if not found or not found['session_id']:
                    return []
                read = control.call('read_agent_messages', {'id': found['id'], 'since_start': True})
                texts = []
                while True:
                    read = control.call('read_agent_messages', {'id': found['id'], 'cursor': read['cursor']})
                    texts += [message['text'] for message in read.get('messages', [])]
                    if not read.get('has_more'):
                        return texts

            def answered2(word, before, settled=True):
                wait_for(lambda: (not settled or state2() not in ('running', None))
                         and any(word in text for text in replies2()[before:]),
                         lambda: f'No reply with {word}: {agent2()}\n{screen2()}\n{log()}')

            def turn2(text, word, settled=True):
                before = len(replies2())
                receipt = call2('send_message', {'text': text})
                assert receipt.get('submitted') is True, (receipt, screen2())
                answered2(word, before, settled)

            def drawn2():
                """Waits for its prompt: a send before it is refused, `terminal_prompt`."""
                wait_for(lambda: control.call('read_agent', {'id': agent2()['id'], 'lines': 1,
                                                             'check_input': True})['input_ready'],
                         lambda: f'It never took input:\n{screen2()}', timeout=60)

            def tasks_running():
                return ' task(s)' in screen2()

            # 2: the first prompt is never typed into the splash.
            wait_for(agent2, 'the second agy is not listed', timeout=30)
            deadline = time.monotonic() + 60
            while True:
                receipt = call2('send_message', {'text': 'Reply with the single word FIRSTPONG and nothing else.'})
                if receipt.get('submitted'):
                    break
                assert receipt.get('reason') == 'terminal_prompt', receipt
                assert time.monotonic() < deadline, f'never took its first prompt:\n{screen2()}'
                time.sleep(.2)
            answered2('FIRSTPONG', 0)
            print('PASS its first prompt waits for its prompt box and is answered')

            # 4 and #520: a background task, then interrupt, then a send.
            turn2('Use your command tool to start the shell command "sleep 900" as a background task. '
                  'Do not wait for it. Then reply with the single word STARTED.', 'STARTED', settled=False)
            wait_for(lambda: state2() == 'running' and 'sleep 900' in (agent2().get('detail') or ''),
                     lambda: f'Its background task is not named: {agent2()}\n{screen2()}', timeout=30)
            print('PASS a background task reads running, its detail naming the task')
            interrupted = call2('interrupt_agent', {}, timeout=60)
            assert interrupted.get('interrupt_sent') is True, (interrupted, screen2())
            assert 'press ctrl+c again' not in screen2(), screen2()
            wait_for(lambda: not tasks_running(), lambda: f'Task still running after interrupt:\n{screen2()}',
                     timeout=20)
            wait_for(lambda: state2() in ('idle', 'input'), lambda: f'Not idle once its task stopped: {agent2()}\n{screen2()}',
                     timeout=20)
            time.sleep(3)  # sleep-ok: the owner's send 3 s after the interrupt (#520)
            turn2('Reply with the single word KIWI and nothing else.', 'KIWI')
            print('PASS an interrupt kills its background task, leaves it idle, and a send after it is answered')

            # An interrupt mid-turn, a background task running.
            receipt = call2('send_message', {'text': 'Use your command tool to start "sleep 901" as a background '
                                             'task, without waiting for it, then write a 1500-word essay about forests.'})
            assert receipt.get('submitted') is True, receipt
            wait_for(lambda: 'sleep 901' in screen2() and state2() == 'running' and 'esc to cancel' in screen2(),
                     lambda: f'The essay turn did not start with its task:\n{screen2()}', timeout=90)
            interrupted = call2('interrupt_agent', {}, timeout=60)
            assert interrupted.get('interrupt_sent') is True, (interrupted, screen2())
            wait_for(lambda: not tasks_running() and 'esc to cancel' not in screen2(),
                     lambda: f'Turn or task still running after interrupt:\n{screen2()}', timeout=20)
            wait_for(lambda: state2() in ('idle', 'input'), lambda: f'Not idle after the interrupt: {agent2()}\n{screen2()}',
                     timeout=20)
            turn2('Reply with the single word PEAR and nothing else.', 'PEAR')
            print('PASS an interrupt mid-turn stops the turn and its background task')

            # A send while it works waits behind the turn, and is answered.
            before = len(replies2())
            receipt = call2('send_message', {'text': 'Write a 600-word essay about lakes.'})
            assert receipt.get('submitted') is True, receipt
            wait_for(lambda: state2() == 'running' and 'esc to cancel' in screen2(),
                     lambda: f'The essay turn is not running:\n{screen2()}', timeout=60)
            receipt = call2('send_message', {'text': 'After that, reply with the single word MANGO.'})
            assert receipt.get('submitted') is True, (receipt, screen2())
            answered2('MANGO', before)
            print('PASS a send while it works is queued and answered after the turn')

            # A narrow pane: its footer and views wrap or are cut, its prompt box no longer in the
            # last lines; it reads, takes sends, and stops the same.
            tmux('resize-window', '-t', 'agy2', '-x', '33', '-y', '30')
            wait_for(lambda: 'for shortcuts' in screen2() and '\u2500' * 20 in screen2(),
                     lambda: f'No redraw after the resize:\n{screen2()}', timeout=10)
            turn2('Use your command tool to start the shell command "sleep 903" as a background task. '
                  'Do not wait for it. Then reply with the single word NARROW.', 'NARROW', settled=False)
            wait_for(lambda: state2() == 'running' and 'sleep 903' in (agent2().get('detail') or ''),
                     lambda: f'Its background task is not named: {agent2()}\n{screen2()}', timeout=30)
            turn2('Reply with the single word FIG and nothing else.', 'FIG', settled=False)
            # The `?` help under its prompt box takes keys: a send closes it, then goes.
            tmux('send-keys', '-t', 'agy2', '?')
            wait_for(lambda: 'Keyboard:' in screen2(), lambda: f'No help drawn:\n{screen2()}', timeout=10)
            before = len(replies2())
            receipt = call2('send_message', {'text': 'Reply with the single word OLIVE and nothing else.'})
            assert receipt.get('submitted') is True and receipt.get('closed_panel'), (receipt, screen2())
            answered2('OLIVE', before, settled=False)
            # A long multi-line send, idle: its wrapped prompt is found.
            turn2('Reply with the word made of WAL and NUT joined, and nothing else.\n'
                  'This second line only makes the message span several lines in a narrow pane.',
                  'WALNUT', settled=False)
            # A prompt ending in a backslash, and one with backslash-newline inside it, both submit.
            turn2('Reply with the single word BACKSLASH and nothing else.\\', 'BACKSLASH', settled=False)
            turn2('Reply with the single word SLASHNL and nothing else.\\\n(keep this line)',
                  'SLASHNL', settled=False)
            # Sends mid-turn: agy cuts each queued row short with `...`, then runs them as one
            # prompt joined line by line; each send is taken, neither an error.
            before = len(replies2())
            receipt = call2('send_message', {'text': 'Write a 600-word essay about mountains.'})
            assert receipt.get('submitted') is True, (receipt, screen2())
            wait_for(lambda: 'esc to cancel' in screen2(),
                     lambda: f'The essay turn is not running:\n{screen2()}', timeout=60)
            queued = []
            for first, second in (('ALM', 'OND'), ('CASH', 'EW')):
                receipt = call2('send_message', {
                    'text': f'After that, also reply with the word made of {first} and {second} joined.\n'
                            'This second line only makes the message span several lines.'}, timeout=60)
                assert receipt.get('submitted') is True, (receipt, screen2())
                assert receipt.get('delivery') == 'waiting', receipt
                queued.append(receipt['prompt'])
            answered2('ALMOND', before, settled=False)
            answered2('CASHEW', before, settled=False)
            # Its transcript holds them as one prompt: each reads delivered.
            key = agent2()['conversation_key']

            def fates():
                listed = control.call('prompts', {'conversation_key': key})['prompts']
                return [next((p.get('delivery') for p in listed if p['prompt'] == id_), None) for id_ in queued]
            wait_for(lambda: fates() == ['read', 'read'], lambda: f'Not read: {fates()}', timeout=20)
            interrupted = call2('interrupt_agent', {}, timeout=60)
            assert interrupted.get('interrupt_sent') is True, (interrupted, screen2())
            wait_for(lambda: state2() in ('idle', 'input'), lambda: f'Not idle in a narrow pane: {agent2()}\n{screen2()}',
                     timeout=20)
            tmux('resize-window', '-t', 'agy2', '-x', '160', '-y', '45')
            print('PASS a narrow pane reads its task, takes sends past a view under its prompt, and stops it')

            # A send agy never takes is an error, never reported submitted.
            systemd = {**ENV, 'XDG_RUNTIME_DIR': outer}
            subprocess.run(['systemctl', '--user', 'freeze', f'{scope}.scope'], check=True, env=systemd, timeout=10)
            try:
                failed = call2('send_message', {'text': 'Reply with the single word LATE.'}, error=True, timeout=60)
            finally:
                subprocess.run(['systemctl', '--user', 'thaw', f'{scope}.scope'], env=systemd, timeout=10)
            assert 'did not take the message' in json.dumps(failed), failed
            # Once it runs again it reads what was typed: let that turn end.
            wait_for(lambda: state2() not in ('running', None) and any('LATE' in t for t in replies2()),
                     lambda: f'agy did not settle after it ran again:\n{screen2()}')
            print('PASS a send agy never takes is an error, not submitted')

            # An effort switch reaches agy.
            chosen = call2('set_agent_choice', {'effort': 'medium'}, timeout=60)
            assert chosen.get('changed') is True, (chosen, screen2())
            wait_for(lambda: screen2().rstrip().splitlines()[-1].rstrip().endswith('medium'),
                     lambda: f'The effort did not change:\n{screen2()}', timeout=20)
            turn2('Reply with the single word PLUM and nothing else.', 'PLUM')
            print('PASS an effort switch reaches its footer and it still answers')

            # A switch agy refuses, or never takes, is an error, never `changed` (#521).
            refused = call2('set_agent_choice', {'model': 'no-such-model'}, error=True, timeout=60)
            assert 'Invalid model' in json.dumps(refused), (refused, screen2())
            subprocess.run(['systemctl', '--user', 'freeze', f'{scope}.scope'], check=True, env=systemd, timeout=10)
            try:
                lost = call2('set_agent_choice', {'effort': 'high'}, error=True, timeout=60)
            finally:
                subprocess.run(['systemctl', '--user', 'thaw', f'{scope}.scope'], env=systemd, timeout=10)
            assert 'did not take /effort' in json.dumps(lost), lost
            # Once it runs again it reads what was typed.
            wait_for(lambda: screen2().rstrip().splitlines()[-1].rstrip().endswith('high'),
                     lambda: f'The typed effort never applied:\n{screen2()}', timeout=20)
            print('PASS a model agy refuses and a switch it never takes are errors, not changed')

            # A restart keeps its conversation.
            session = agent2()['session_id']
            restarted = call2('restart_agent', {}, timeout=120)
            assert restarted.get('restarted') is True, (restarted, screen2())
            old = mine['pid']
            wait_for(lambda: (agent2() or {}).get('pid') not in (None, old) and state2() == 'idle'
                     and agent2()['session_id'] == session,
                     lambda: f'Not restarted into its conversation: {agent2()}\n{screen2()}', timeout=90)
            drawn2()
            turn2('Reply with the single word GRAPE and nothing else.', 'GRAPE')
            print('PASS a restart keeps its conversation and takes a send')

            # A close, then a resume of the exited conversation.
            closed = call2('close_agent', {}, timeout=60)
            assert closed.get('terminated') is True or closed.get('stopping') is True, closed
            wait_for(lambda: agent2() is None, 'it did not exit', timeout=30)
            entry = wait_for(lambda: next((e for e in control.call('list_history', {'limit': 50})['entries']
                                           if e['session_id'] == session and e['exited']), None),
                             'the closed conversation is not in its history', timeout=30)
            control.call('resume_agent', {'id': entry['id']}, timeout=120)
            wait_for(lambda: state2() == 'idle' and agent2()['session_id'] == session,
                     lambda: f'Not resumed: {agent2()}\n{log()}', timeout=90)
            drawn2()
            turn2('Reply with the single word LEMON and nothing else.', 'LEMON')
            title = wait_for(lambda: indexed_title(session), 'agy never titled the second conversation')
            wait_for(lambda: (agent2() or {}).get('title') == title,
                     lambda: f'Resumed, not titled {title!r}: {agent2()}', timeout=15)
            print('PASS a resumed conversation takes a send and shows its title')

            # With a background task running, an interrupt lets delete delete it.
            turn2('Use your command tool to start the shell command "sleep 902" as a background task. '
                  'Do not wait for it. Then reply with the single word AGAIN.', 'AGAIN', settled=False)
            wait_for(lambda: state2() == 'running', 'its background task does not read running', timeout=30)
            key = agent2()['conversation_key']
            assert call2('interrupt_agent', {}, timeout=60).get('interrupt_sent') is True, screen2()
            wait_for(lambda: state2() in ('idle', 'input'), lambda: f'Not idle: {agent2()}\n{screen2()}', timeout=20)
            deleted = control.call('delete_agent', {'agent': key}, timeout=60)
            assert deleted.get('deleted') is True, deleted
            wait_for(lambda: agent2() is None, 'it was not stopped', timeout=30)
            left = subprocess.run(['pgrep', '-f', '^sleep 902$'], capture_output=True, text=True)
            assert not left.stdout.strip(), f'its background task outlived it: {left.stdout}'
            print('PASS an interrupt stops its background task, and delete then deletes it')

            control.close()
    finally:
        subprocess.run(['tmux', '-L', SERVER, 'kill-server'], env=ENV, capture_output=True, timeout=5)
        # agy holds its conversation's database until it exits; `clean` skips it till then.
        deadline = time.monotonic() + 15
        while process and Path(f'/proc/{process}').exists() and time.monotonic() < deadline:
            time.sleep(.2)
        for pid in processes:
            while Path(f'/proc/{pid}').exists() and time.monotonic() < deadline:
                time.sleep(.2)
        for kept in {conversation, *conversations} - {None}:
            cleaned = subprocess.run([AGY, 'conversations', 'clean', '--yes', kept],
                                     capture_output=True, text=True, timeout=60, cwd=temporary)
            if 'Deleted 1' not in cleaned.stdout:
                print(f'WARN agy kept conversation {kept}: {cleaned.stdout}{cleaned.stderr}')
            # `clean` deletes its database; its folder of transcripts stays.
            shutil.rmtree(Path.home() / '.gemini/antigravity-cli/brain' / kept, ignore_errors=True)
        untrust(temp)
