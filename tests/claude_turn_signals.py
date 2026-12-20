#!/usr/bin/env python3
"""A real Claude Code session reports its permission mode and a turn start, and the
diff plugin's This turn page shows what that turn changed and nothing older.

Uses an owned tmux server and worker with the diff plugin, an isolated CLAUDE_CONFIG_DIR
with the Mod installed, and a synthetic loopback model. The session starts in
acceptEdits mode: the worker lists it with `permission_mode` set and, with a turn
running, a `turn_started_ms` that moves with the next turn. Before the second turn
the work tree holds an older edit and an untracked file; that turn's model writes one
file, and the agent's `turn-ID` page lists that file alone.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fixtures import tmux_end  # noqa: E402
import tmux_control  # noqa: E402
from fixtures import anthropic_model, build  # noqa: E402
from fixtures.waiting import wait  # noqa: E402
from fixtures import git_env  # noqa: E402

BINARY = build.BIN / 'vendetta'
KEY = 'sk-ant-api03-' + 'x' * 80
OPEN_PROMPT = 'SYNTHETIC OPEN THE CHANGE'
EDIT_PROMPT = 'SYNTHETIC EDIT ONE FILE'
TITLE_ASK = 'Write a title of 3 to 6 words'
CHANGE_TITLE = 'Turn signals fixture'
HELD = threading.Event()


def reply_with(project):
    def reply(text, request):
        tool = None
        answer = ''
        if TITLE_ASK in text or 'Write the title' in text:
            answer = 'Synthetic turn fixture'
        elif EDIT_PROMPT in text:
            if 'toolu_owned_write' in text:
                answer = 'SYNTHETIC EDITED'
            else:
                # Answer once the plugin has held the work tree as the turn began.
                HELD.wait(60)
                tool = ('toolu_owned_write', 'Write', {
                    'file_path': str(project / 'this-turn.txt'), 'content': 'made in this turn\n'})
        elif OPEN_PROMPT in text:
            if 'toolu_owned_open' in text:
                answer = 'SYNTHETIC OPENED'
            else:
                tool = ('toolu_owned_open', 'Bash', {
                    'command': f"{BINARY} diff --json open '{CHANGE_TITLE}'", 'description': 'Open the change'})
        else:
            answer = 'ok'
        return anthropic_model.tool(*tool) if tool else answer
    return reply


def main():
    if not shutil.which('claude'):
        print('SKIP claude is not installed')
        return
    root = Path(tempfile.mkdtemp(prefix='vt-ts-'))
    socket = str(root / 'tmux.sock')
    rpc = None
    server = None
    try:
        project = root / 'project'
        subprocess.run(['git', 'init', '-q', '-b', 'main', str(project)], check=True, env=git_env.clean())
        (project / 'app.txt').write_text('one\n')
        for args in (['add', '.'], ['commit', '-q', '-m', 'Start'], ['checkout', '-q', '-b', 'work']):
            subprocess.run(['git', '-C', str(project), '-c', 'user.name=T', '-c', 'user.email=t@example.invalid',
                            '-c', 'commit.gpgsign=false', *args], check=True, env=git_env.clean())
        server = anthropic_model.serve(reply_with(project))
        config = root / 'claude-config'
        config.mkdir()
        (config / '.claude.json').write_text(json.dumps({
            'hasCompletedOnboarding': True, 'theme': 'dark', 'projects': {},
            'customApiKeyResponses': {'approved': [KEY[-20:]], 'rejected': []}}))
        (config / 'settings.json').write_text(json.dumps({'permissions': {'allow': ['Bash']}}))
        vendetta_config = root / 'xdg' / 'vendetta'
        vendetta_config.mkdir(parents=True)
        (vendetta_config / 'config.toml').write_text('[plugins.diff]\n')
        env = {key: value for key, value in os.environ.items()
               if not key.startswith(('CLAUDE', 'ANTHROPIC', 'TMUX'))}
        env.update(CLAUDE_CONFIG_DIR=str(config), ANTHROPIC_API_KEY=KEY,
                   ANTHROPIC_BASE_URL=server.base_url, XDG_STATE_HOME=str(root / 'state'),
                   XDG_CONFIG_HOME=str(root / 'xdg'),
                   DISABLE_AUTOUPDATER='1', CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC='1')
        subprocess.run([str(BINARY.with_name('vendetta-harness-claude')), 'install'], check=True,
                       env=env, capture_output=True)
        projects = json.loads((config / '.claude.json').read_text())
        projects['projects'][str(project)] = {'hasTrustDialogAccepted': True}
        (config / '.claude.json').write_text(json.dumps(projects))

        def tmux(*args):
            return subprocess.run(['tmux', '-f', '/dev/null', '-S', socket, *args],
                                  capture_output=True, text=True, env=env).stdout

        tmux('new-session', '-d', '-s', 'turns', '-x', '160', '-y', '45', '-c', str(project),
             'claude', '--permission-mode', 'acceptEdits')
        screen = lambda: tmux('capture-pane', '-p', '-t', 'turns')
        wait(lambda: '❯' in screen(), lambda: f'Claude did not start:\n{screen()}')
        rpc = tmux_control.Worker(socket, env)
        call = rpc.call

        def claude():
            return next((agent for agent in call('list_agents')['agents']
                         if agent['provider'] == 'claude'), None)

        def idle():
            agent = claude()
            return agent if agent and agent['state'] == 'idle' else None

        agent = wait(idle, lambda: f'Claude never became ready for Vendetta:\n{screen()}', timeout=60)
        # Its mode, from the Mod, before any turn.
        agent = wait(lambda: (lambda a: a if a and a.get('permission_mode') else None)(claude()),
                     lambda: f'No permission mode listed: {claude()}\n{screen()}', timeout=30)
        assert agent['permission_mode'] == 'acceptEdits', agent
        print('PASS the worker lists the session\'s permission mode')
        wait(lambda: any(c['plugin'] == 'diff' for c in call('ui_contributions')['contributions']),
             lambda: 'The diff plugin did not serve its pages', timeout=60)

        receipt = call('send_message', {'id': agent['id'], 'text': OPEN_PROMPT})
        assert receipt.get('submitted') is True, receipt
        first = wait(lambda: (lambda a: a if a and a['state'] == 'running' and a.get('turn_started_ms') else None)(claude()),
                     lambda: f'No first turn listed: {claude()}\n{screen()}', timeout=30)
        turn1_started = first['turn_started_ms']
        wait(lambda: 'SYNTHETIC OPENED' in screen() and idle(), lambda: f'The change was not opened:\n{screen()}', timeout=60)
        listed = subprocess.run([str(BINARY), 'diff', '--json', 'list', '--all'], capture_output=True,
                                text=True, env=env, check=True).stdout
        changes = json.loads(listed)
        changes = changes.get('changes', changes) if isinstance(changes, dict) else changes
        change = next(c for c in changes if c.get('title') == CHANGE_TITLE)

        # Older work in the tree, before the turn.
        (project / 'app.txt').write_text('one\nolder edit\n')
        (project / 'older.txt').write_text('older untracked\n')
        agent = wait(idle, lambda: 'Not idle again')
        receipt = call('send_message', {'id': agent['id'], 'text': EDIT_PROMPT})
        assert receipt.get('submitted') is True, receipt
        running = wait(lambda: (lambda a: a if a and a['state'] == 'running' and a.get('turn_started_ms') else None)(claude()),
                       lambda: f'No running turn listed: {claude()}\n{screen()}', timeout=30)
        def page():
            return call('ui_page', {'plugin': 'diff', 'page': f"turn-{change['id']}"})

        def entries():
            nodes = page().get('nodes', {})
            return sorted(e['path'] for n in nodes.values() if n.get('kind') == 'file_tree' for e in n['entries'])

        # The model writes once the page says the work tree was held as this turn began.
        def held():
            began = page().get('nodes', {}).get('began')
            return began and began['spans'][0]['time'] == running['turn_started_ms']

        wait(held, lambda: f'The turn snapshot was never ready: {json.dumps(page())[:600]}', timeout=60)
        HELD.set()
        assert running['turn_started_ms'] > turn1_started, (running, turn1_started)
        assert running['permission_mode'] == 'acceptEdits', running
        wait(lambda: 'SYNTHETIC EDITED' in screen() and idle(), lambda: f'The edit turn did not end:\n{screen()}', timeout=90)
        assert (project / 'this-turn.txt').exists()

        found = wait(lambda: entries() or None, lambda: f'This turn listed nothing: {json.dumps(page())[:600]}', timeout=30)
        assert found == ['this-turn.txt'], found
        print('PASS This turn shows the turn\'s edit and nothing older')
    finally:
        if rpc is not None:
            rpc.close()
        tmux_end.kill_server(['tmux', '-S', socket])
        if server is not None:
            server.shutdown()
        shutil.rmtree(root, ignore_errors=True)


if __name__ == '__main__':
    try:
        main()
    except AssertionError as error:
        print(f'FAIL {error}', file=sys.stderr)
        sys.exit(1)
