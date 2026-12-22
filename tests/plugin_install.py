#!/usr/bin/env python3
"""Plugins installed from a Git repository, end to end on owned folders: the
example plugin (examples/plugins/alert-log, the same script as docs/plugin-authoring.md)
in a local repository's subfolder.

Checks: once installed and turned on, an owned worker runs it and it logs an
alert to the owner's path; `vendetta plugin update` installs a new commit,
showing what is new among what it asks for, keeps the owner's settings and keeps
it on, and removes the old folder, the worker running the new one; `vendetta
plugin remove` drops its table and folder, and the worker stops it. The CLI
without a worker: tests/plugin_install.rs.

Usage, after cargo build --profile itest --locked: tests/plugin_install.py
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fixtures import build, waiting  # noqa: E402
import owned_worker  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
BINARY = build.BIN / 'vendetta'
EXAMPLE = ROOT / 'examples/plugins/alert-log'


def wait_for(predicate, description, timeout=30):
    return waiting.wait(predicate, description, timeout, every=.1)


def git(folder, *args):
    subprocess.run(['git', '-C', str(folder), *args], check=True, capture_output=True,
                   env={**os.environ, 'GIT_AUTHOR_NAME': 't', 'GIT_AUTHOR_EMAIL': 't@t',
                        'GIT_COMMITTER_NAME': 't', 'GIT_COMMITTER_EMAIL': 't@t'})


def main():
    assert BINARY.exists(), 'Build first: cargo build --profile itest --locked'
    # The docs' example and the published one are the same script.
    docs = (ROOT / 'docs/plugin-authoring.md').read_text()
    script = (EXAMPLE / 'alert-log.py').read_text()
    assert f'```python\n{script}```' in docs, 'examples/plugins/alert-log/alert-log.py differs from docs/plugin-authoring.md'

    with tempfile.TemporaryDirectory(prefix='vt-plugin-', dir='/tmp') as temporary:
        root = Path(temporary)
        env = {key: value for key, value in os.environ.items() if (not key.startswith(('TMUX', 'VENDETTA')) or key == 'VENDETTA_TEST_HARNESS_HOME')}
        for variable in ('XDG_STATE_HOME', 'XDG_CONFIG_HOME', 'XDG_CACHE_HOME', 'XDG_DATA_HOME', 'XDG_RUNTIME_DIR'):
            directory = root / variable.lower()
            directory.mkdir(mode=0o700)
            env[variable] = str(directory)
        config = Path(env['XDG_CONFIG_HOME']) / 'vendetta/config.toml'
        config.parent.mkdir()
        config.write_text('# the owner\'s\n[master]\n')
        data = Path(env['XDG_DATA_HOME']) / 'vendetta/plugins'

        # A repository holding the plugin in a subfolder.
        repo = root / 'repo'
        shutil.copytree(EXAMPLE, repo / 'plugins/alert-log')
        git(repo, 'init', '-q', '-b', 'main')
        git(repo, 'add', '.')
        git(repo, 'commit', '-q', '-m', 'first')
        source = f'{repo}//plugins/alert-log'
        index = root / 'index.json'
        index.write_text(json.dumps({'plugins': [
            {'name': 'alert-log', 'description': 'Logs alerts', 'source': source, 'tags': ['alerts']},
            {'name': 'other', 'description': 'Another', 'source': 'me/other'}]}))
        env['VENDETTA_PLUGIN_INDEX'] = str(index)

        def vendetta(*args, check=True):
            ran = subprocess.run([str(BINARY), '--config', str(config), *args], env=env, capture_output=True,
                                 text=True, stdin=subprocess.DEVNULL, timeout=120)
            assert not check or ran.returncode == 0, (args, ran.stdout, ran.stderr)
            return ran

        def table():
            return tomllib.loads(config.read_text()).get('plugins', {}).get('alert-log')

        def listed():
            entries = json.loads(vendetta('plugin', 'list', '--json').stdout)
            return next(entry for entry in entries if entry['name'] == 'alert-log')

        vendetta('plugin', 'install', source, '--yes')
        first = listed()
        assert first['enabled'] is False and first['shipped'] is False, first
        commit = first['commit']
        checkout = data / 'alert-log' / commit[:12]
        # The owner's own setting, then on.
        log_file = root / 'alerts.log'
        config.write_text(config.read_text().replace('"~/vendetta-alerts.log"', json.dumps(str(log_file))))
        vendetta('plugin', 'enable', 'alert-log')
        assert table()['enabled'] is True

        socket = root / 'no-tmux.sock'
        notify = [str(BINARY), '--socket', str(socket), '--config', str(config), 'notify']

        def status():
            return subprocess.run([*notify, 'status'], env=env, capture_output=True, text=True, timeout=20).stdout

        with owned_worker.worker(BINARY, socket, config, env, root / 'worker.log'):
            wait_for(lambda: 'alert-log=running' in status(), 'the installed plugin running')
            subprocess.run([*notify, 'test'], env=env, check=True, capture_output=True, timeout=30)
            wait_for(lambda: log_file.exists() and 'test' in log_file.read_text().lower(), 'the alert logged')

            # A new commit, asking for more: the update shows what is new among what it asks for.
            manifest = repo / 'plugins/alert-log/vendetta-plugin.toml'
            manifest.write_text(manifest.read_text().replace('version = "0.1.0"', 'version = "0.2.0"')
                                .replace('[config]', 'services = ["alert-log"]\n\n[config]'))
            git(repo, 'commit', '-q', '-am', 'second')
            checked = vendetta('plugin', 'update', 'alert-log', '--check').stdout
            assert 'alert-log: 0.1.0 → 0.2.0' in checked, checked
            updating = vendetta('plugin', 'update', 'alert-log', '--yes')
            assert 'New: Serves: alert-log' in updating.stderr, updating.stderr
            second = listed()
            assert second['commit'] != commit and second['version'] == '0.2.0', second
            assert not checkout.exists(), 'the old folder stays'
            settings = table()
            assert settings['enabled'] is True and settings['path'] == str(log_file), settings
            assert str(data / 'alert-log' / second['commit'][:12]) in settings['command'][1], settings
            wait_for(lambda: 'alert-log=running' in status(), 'the updated plugin running')

            # Remove: its table and folder go, and the worker stops it.
            vendetta('plugin', 'remove', 'alert-log', '--yes')
            assert table() is None and not (data / 'alert-log').exists()
            assert config.read_text() == '# the owner\'s\n[master]\n', config.read_text()
            wait_for(lambda: 'alert-log' not in status(), 'the plugin stopped')
    print('plugin install: ok')


if __name__ == '__main__':
    main()
