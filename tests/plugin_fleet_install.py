#!/usr/bin/env python3
"""Plugins installed where they are enabled, with one confirmation for the fleet, on owned
processes only: an owned coordinator and owned workers A and B. Its [[shared]] turns on
alert-log (the docs' example plugin, from a local repository's subfolder) for every worker,
and alert-two for A and B, which both installed by hand.

Checks: A and B each read alert-log and wait, nothing installed; the coordinator's
installs.json holds one entry for both and none for alert-two, and `vendetta plugin fleet list`
on A shows it with what it asks for and each worker's state. A caller with no terminal is
refused its confirmation; `vendetta plugin fleet confirm` on A installs and runs it on both and
pins its commit in [[shared]]. Worker C, joining later, installs it under the same
confirmation with no new entry. Worker D, whose own config names a repository not there yet,
reports it failed with why, in the fleet's list; once the repository is there, `vendetta
plugin fleet retry` has D read it again, and it waits for the owner. With the coordinator
down, C, restarted with the plugin removed, installs it again under the confirmation it kept.

Usage, after cargo build --profile itest --locked: tests/plugin_fleet_install.py
"""
import contextlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

import owned_worker
from coordinator import BINARY, Coordinator, cli
from fixtures import waiting

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = ROOT / 'examples/plugins/alert-log'


def git(folder, *args):
    subprocess.run(['git', '-C', str(folder), *args], check=True, capture_output=True,
                   env={**os.environ, 'GIT_AUTHOR_NAME': 't', 'GIT_AUTHOR_EMAIL': 't@t',
                        'GIT_COMMITTER_NAME': 't', 'GIT_COMMITTER_EMAIL': 't@t'})




def main():
    assert BINARY.is_file(), f'Build the test binaries first: {BINARY}'
    with tempfile.TemporaryDirectory(prefix='vt-pfi-', dir='/tmp') as temporary, \
            contextlib.ExitStack() as stack:
        temp = Path(temporary)
        base = {key: value for key, value in os.environ.items()
                if (not key.startswith(('TMUX', 'VENDETTA', 'ANTHROPIC', 'CLAUDE', 'OPENAI')) or key == 'VENDETTA_TEST_HARNESS_HOME')}

        # A repository with both plugins in subfolders.
        repo = temp / 'repo'
        shutil.copytree(EXAMPLE, repo / 'plugins/alert-log')
        shutil.copytree(EXAMPLE, repo / 'plugins/alert-two')
        two = repo / 'plugins/alert-two/vendetta-plugin.toml'
        two.write_text(two.read_text().replace('name = "alert-log"', 'name = "alert-two"'))
        git(repo, 'init', '-q', '-b', 'main')
        git(repo, 'add', '.')
        git(repo, 'commit', '-q', '-m', 'first')
        commit = subprocess.run(['git', '-C', str(repo), 'rev-parse', 'HEAD'], capture_output=True,
                                text=True, check=True).stdout.strip()
        source = f'{repo}//plugins/alert-log'
        source_two = f'{repo}//plugins/alert-two'
        index = temp / 'index.json'
        index.write_text(json.dumps({'plugins': []}))

        def environment(name):
            env = {**base, 'XDG_STATE_HOME': str(temp / name / 's'),
                   'XDG_CONFIG_HOME': str(temp / name / 'c'), 'XDG_DATA_HOME': str(temp / name / 'd'),
                   'CLAUDE_CONFIG_DIR': str(temp / name / 'claude'),
                   'PI_CODING_AGENT_DIR': str(temp / name / 'omp'),
                   'VENDETTA_PLUGIN_INDEX': str(index),
                   'VENDETTA_TEST_COORDINATOR_POLL_MS': '200'}
            (temp / name / 'c/vendetta').mkdir(parents=True)
            return env

        def log(name):
            return (temp / f'{name}.log').read_text(errors='replace')[-3000:]

        coordinator_env = environment('coordinator')
        port = waiting.free_port()
        coordinator_config = temp / 'coordinator/c/vendetta/coordinator.toml'
        coordinator_config.write_text(
            f'[coordinator]\nlisten = "127.0.0.1:{port}"\n\n'
            '[[shared]]\nsettings.plugins.alert-log.enabled = true\n'
            f'settings.plugins.alert-log.source = {json.dumps(source)}\n\n'
            '[[shared]]\non = { worker = "a" }\nsettings.plugins.alert-two.enabled = true\n\n'
            '[[shared]]\non = { worker = "b" }\nsettings.plugins.alert-two.enabled = true\n')
        coordinator_log = open(temp / 'coordinator.log', 'ab')
        coordinator = subprocess.Popen([str(BINARY), 'coordinator', 'run'], env=owned_worker.guarded(coordinator_env),
                                       stdout=coordinator_log, stderr=coordinator_log)
        stack.callback(lambda: coordinator.poll() is None and (coordinator.terminate(),
                                                               coordinator.wait(timeout=60)))
        control = Coordinator(coordinator_env, 'pfi-test')

        def answers():
            try:
                control.call('list_workers')
                return True
            except OSError:
                return False
        waiting.wait(answers, lambda: f'The coordinator did not start: {log("coordinator")}', 30)
        url = f'http://127.0.0.1:{port}'
        installs_file = temp / 'coordinator/s/vendetta-coordinator/installs.json'

        def installs():
            try:
                return json.loads(installs_file.read_text())['entries']
            except (OSError, ValueError):
                return []

        workers = {}

        def start(name, own=''):
            env = environment(name)
            (temp / name / 's/vendetta').mkdir(parents=True)
            (temp / name / 's/vendetta').chmod(0o700)
            config = temp / name / 'c/vendetta/config.toml'
            # Its own settings for the plugins, which an install keeps.
            config.write_text(f'[plugins.alert-log]\npath = {json.dumps(str(temp / name / "alerts.log"))}\n'
                              f'{own}')
            socket = temp / name / 'no-tmux.sock'
            own_stack = stack.enter_context(contextlib.ExitStack())
            process = own_stack.enter_context(owned_worker.worker(BINARY, socket, config, env,
                                                                  temp / f'{name}.log'))
            worker = dict(env=env, config=config, socket=socket, process=process, stack=own_stack,
                          data=temp / name / 'd/vendetta/plugins',
                          control=owned_worker.Control(env, f'pfi-{name}'))
            workers[name] = worker
            return worker

        def join(name):
            invited = subprocess.run([str(BINARY), 'coordinator', 'invite'], env=coordinator_env,
                                     capture_output=True, text=True, timeout=30)
            assert invited.returncode == 0, invited
            joined = cli(workers[name]['env'], workers[name]['config'], 'coordinator', 'join', url,
                         invited.stdout.strip(), '--name', name)
            assert joined.returncode == 0, (joined, log(name))

        def status(worker):
            return subprocess.run([str(BINARY), '--socket', str(worker['socket']), '--config', str(worker['config']),
                                   'notify', 'status'], env=worker['env'], capture_output=True, text=True,
                                  timeout=20).stdout

        def fleet(worker, *arguments):
            return cli(worker['env'], worker['config'], 'plugin', 'fleet', *arguments)

        def listed(worker):
            shown = fleet(worker, 'list', '--json')
            return json.loads(shown.stdout) if shown.returncode == 0 else []

        def entries(plugin):
            return [entry for entry in installs() if entry['plugin'] == plugin]

        # A and B installed alert-two by hand, on; alert-log they lack.
        for name in ('a', 'b'):
            worker = start(name)
            installed = cli(worker['env'], worker['config'], 'plugin', 'install', source_two, '--yes')
            assert installed.returncode == 0, installed
            enabled = cli(worker['env'], worker['config'], 'plugin', 'enable', 'alert-two')
            assert enabled.returncode == 0, enabled
        for name in ('a', 'b'):
            join(name)
        a, b = workers['a'], workers['b']

        def both_wait():
            found = entries('alert-log')
            return len(found) == 1 and sorted((w['name'], w['state']['state']) for w in found[0]['workers']) \
                == [('a', 'needs_confirm'), ('b', 'needs_confirm')]
        waiting.wait(both_wait, lambda: f'a and b do not both wait in one entry: {installs()} '
                     f'{log("coordinator")} {log("a")}', 60)
        entry = entries('alert-log')[0]
        assert entry['commit'] == commit and entry['source'] == source and not entry['confirmed'], entry
        assert 'Runs `python3 ./alert-log.py` as you' in entry['asks'], entry
        assert not entries('alert-two'), installs()
        for worker in (a, b):
            assert not (worker['data'] / 'alert-log').exists(), 'installed before the owner confirmed'
        shown = fleet(a, 'list')
        assert shown.returncode == 0, shown
        assert f'{entry["id"]}\talert-log\t{commit[:12]}\twaits for you' in shown.stdout, shown.stdout
        assert 'a: waits for you' in shown.stdout and 'b: waits for you' in shown.stdout, shown.stdout
        assert listed(a) == [entry], (listed(a), entry)
        print('PASS both workers read alert-log and wait; one fleet entry holds both, listed on a; '
              'none for alert-two, which both have')

        # Only the owner confirms, at their terminal.
        refused = owned_worker.call_without_terminal(a['env'], 'plugin_install_confirm', {'id': entry['id']})
        assert 'owner_only:' in json.dumps(refused), refused
        unknown = fleet(a, 'confirm', '999', '--yes')
        assert unknown.returncode != 0 and 'No fleet install 999' in unknown.stderr, unknown
        assert not entries('alert-log')[0]['confirmed'], installs()
        confirmed = fleet(a, 'confirm', str(entry['id']), '--yes')
        assert confirmed.returncode == 0, (confirmed, log('coordinator'), log('a'))
        assert 'Runs `python3 ./alert-log.py` as you' in confirmed.stderr, confirmed
        assert f'Confirmed alert-log at {commit[:12]} for every worker' in confirmed.stdout, confirmed

        for name, worker in (('a', a), ('b', b)):
            waiting.wait(lambda: 'alert-log=running' in status(worker),
                         lambda: f'{name} does not run alert-log: {status(worker)} {installs()} {log(name)}', 90)
            record = json.loads((worker['data'] / 'alert-log/install.json').read_text())
            assert record['commit'] == commit, record
            table = tomllib.loads(worker['config'].read_text())['plugins']['alert-log']
            assert table['path'] == str(temp / name / 'alerts.log') and 'enabled' not in table, table
        assert entries('alert-log')[0]['confirmed'], installs()
        pinned = tomllib.loads(coordinator_config.read_text())['shared'][0]['settings']['plugins']['alert-log']
        assert pinned == {'enabled': True, 'source': source, 'commit': commit}, pinned
        assert listed(a) == [], listed(a)
        print('PASS vendetta plugin fleet confirm installs and runs alert-log on a and b, their own '
              'settings kept, its commit pinned for every worker; no terminal, no confirmation')

        # A later worker installs it under the same confirmation.
        c = start('c')
        join('c')
        waiting.wait(lambda: 'alert-log=running' in status(c),
                     lambda: f'c does not run alert-log: {status(c)} {installs()} {log("c")}', 90)
        assert len(entries('alert-log')) == 1, installs()
        assert not any(not entry['confirmed'] for entry in installs()), installs()
        print('PASS worker c, joining later, installs alert-log with no new confirmation')

        # One that can't install says why, and reads it again once retried.
        repo_d = temp / 'repo-d'
        source_d = f'{repo_d}//plugins/alert-log'
        d = start('d', own=f'source = {json.dumps(source_d)}\n')
        join('d')

        def d_failed():
            return next((e for e in listed(d) for w in e['workers']
                         if w['name'] == 'd' and w['state']['state'] == 'failed'), None)
        failed = waiting.wait(d_failed, lambda: f'd does not fail: {installs()} {log("d")}', 60)
        assert failed['source'] == source_d and failed['commit'] == '', failed
        reason = failed['workers'][0]['state']['reason']
        assert str(repo_d) in reason, reason
        assert not (d['data'] / 'alert-log').exists()
        refused = fleet(a, 'confirm', str(failed['id']), '--yes')
        assert refused.returncode != 0 and 'install_refused' in refused.stderr, refused
        git(temp, 'clone', '-q', str(repo), str(repo_d))
        retried = fleet(a, 'retry', str(failed['id']))
        assert retried.returncode == 0 and 'Retrying alert-log on d' in retried.stdout, retried

        def d_waits():
            return next((e for e in entries('alert-log') if e['source'] == source_d and not e['confirmed']
                         and [(w['name'], w['state']['state']) for w in e['workers']]
                         == [('d', 'needs_confirm')]), None)
        again = waiting.wait(d_waits, lambda: f'd did not read it again: {installs()} {log("d")}', 60)
        assert again['commit'] == commit, again
        assert not (d['data'] / 'alert-log').exists()
        print('PASS worker d, its repository missing, reports it failed with why; once it is there, '
              'vendetta plugin fleet retry has d read it again, waiting for the owner')

        # The coordinator down, a worker restarted installs under the confirmation it kept.
        coordinator.terminate()
        coordinator.wait(timeout=60)
        waiting.wait(lambda: not answers(), 'The coordinator still answers', 30)
        down = fleet(a, 'list')
        assert down.returncode != 0 and 'coordinator_unreachable' in down.stderr, down
        c['control'].close()
        c['stack'].close()
        removed = cli(c['env'], c['config'], 'plugin', 'remove', 'alert-log', '--yes')
        assert removed.returncode == 0, removed
        # Its own settings again, beside its [coordinator] table.
        c['config'].write_text(c['config'].read_text()
                               + f'[plugins.alert-log]\npath = {json.dumps(str(temp / "c" / "alerts.log"))}\n')
        assert not (c['data'] / 'alert-log').exists()
        c['stack'].enter_context(owned_worker.worker(BINARY, c['socket'], c['config'], c['env'], temp / 'c.log'))
        c['control'] = owned_worker.Control(c['env'], 'pfi-c-again')
        waiting.wait(lambda: 'alert-log=running' in status(c),
                     lambda: f'c did not install again: {status(c)} {log("c")}', 90)
        assert c['control'].call('coordinator_status').get('state') != 'linked'
        print('PASS with the coordinator down, a restarted worker installs under the confirmation it kept')

        for worker in workers.values():
            worker['control'].close()


if __name__ == '__main__':
    main()
