#!/usr/bin/env python3
"""What a burst of listing events costs a linked worker, on owned processes
only: an owned coordinator, worker A with a list order subscriber, and worker B
holding 2,000 history entries; each runs one agent. Bursts of History and Agents
events on both, then of Agents events alone, read from each worker's load
counts (`Load over …` lines, logged every 500 ms here).

A third burst makes changes on A alone while a client of A's reads its listings
after each, as the apps do: B's parts are asked again only after B changes.

A's list order recomputes at most every 2 s through a burst and re-reads only
the listing that changed: B's history, read through the coordinator, only
after B's History events, never after Agents events. A status record written
on one worker reads the other's agents through the coordinator only after
their own change.

Usage, after cargo build --profile itest --locked:
    python3 tests/list_order_burst.py [--seconds N] [--report]
Run it under `tests/slot --integration`. --report prints the counts without
asserting them, as before a change.
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import owned_worker  # noqa: E402
from fixtures import build, waiting  # noqa: E402

BINARY = build.BIN / 'vendetta'
BOOT = Path('/proc/sys/kernel/random/boot_id').read_text().strip()
HISTORY = 2000
# Between two events of a burst.
PACE = 0.05

# A stand-in Codex: named `codex`, with a status record the test rewrites.
AGENT = r'''
import ctypes, json, os, pathlib, sys, time
state, ready = sys.argv[1:]
ctypes.CDLL(None).prctl(15, b"codex", 0, 0, 0)
me = os.getpid()
start = pathlib.Path(f"/proc/{me}/stat").read_text().rsplit(")", 1)[1].split()[19]
pathlib.Path(ready).write_text(json.dumps(dict(pid=me, start=start)))
while True:
    time.sleep(3600)  # sleep-ok: the stand-in agent idles until killed
'''


def kill(pid):
    with contextlib.suppress(ProcessLookupError):
        os.kill(pid, signal.SIGKILL)


def load_counts(text):
    """The counts of every `Load over` line in `text`, summed by label."""
    counts = {}
    for line in text.splitlines():
        if 'Load over ' not in line:
            continue
        for label, n in re.findall(r'([a-z][a-z_ ]+?) (\d+) \(', line.split(': ', 1)[1]):
            counts[label.strip()] = counts.get(label.strip(), 0) + int(n)
    return counts


def message(role, text):
    body = {'role': role, 'content': [{'type': 'text', 'text': text}]}
    if role == 'assistant':
        body['stopReason'] = 'stop'
    return json.dumps({'type': 'message', 'message': body}) + '\n'


def write_history(env, root, count):
    """`count` exited OMP conversations in `env`'s history."""
    history = Path(env['XDG_STATE_HOME']) / 'vendetta/history'
    history.mkdir(parents=True, exist_ok=True)
    sessions = Path(env['XDG_DATA_HOME']) / 'omp/sessions'
    cwd = root / 'project'
    now = int(time.time() * 1000)
    for i in range(count):
        sid = f'hist-{i:04d}'
        path = sessions / 'project' / f'2026-11-01_{sid}.jsonl'
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({'type': 'session', 'id': sid, 'cwd': str(cwd), 'title': f'Title {sid}'}) + '\n'
                        + message('user', f'prompt {i}') + message('assistant', f'answer {i}'))
        pid, start = 3_000_000 + i, str(1000 + i)
        entry = dict(boot=BOOT, server='', managed=False, pane=f'%{i}', tmux_session='$1', provider='omp',
                     pid=pid, process_start=start, session_id=sid, cwd=str(cwd), session_file=str(path),
                     state='idle', activity='completed', detail='done', updated_ms=now - 60_000 * (i + 1),
                     title=f'Title {sid}', project='project', tab='0: Agents')
        # Eight to a journal: a listing reads the newest 256 journals.
        journal = history / f'observed-omp-{3_000_000 + i // 8}-{1000 + i // 8}.json'
        entries = json.loads(journal.read_text()) if journal.exists() else []
        journal.write_text(json.dumps([*entries, entry]))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('--seconds', type=float, default=10)
    parser.add_argument('--report', action='store_true', help='print the counts without asserting them')
    args = parser.parse_args()
    assert BINARY.is_file(), f'Build the test binary first: {BINARY}'
    with tempfile.TemporaryDirectory(prefix='vt-') as temporary, contextlib.ExitStack() as stack:
        temp = Path(temporary)
        base = {key: value for key, value in os.environ.items() if key not in ('TMUX', 'TMUX_PANE')}

        def environment(name):
            env = {**base, 'XDG_STATE_HOME': str(temp / name / 'state'),
                   'XDG_CONFIG_HOME': str(temp / name / 'config'),
                   'XDG_DATA_HOME': str(temp / name / 'data'),
                   'VENDETTA_TEST_COORDINATOR_POLL_MS': '200',
                   'VENDETTA_TEST_LOAD_LOG_MS': '500'}
            (temp / name / 'config/vendetta').mkdir(parents=True)
            return env

        coordinator_env = environment('coordinator')
        port = waiting.free_port()
        (temp / 'coordinator/config/vendetta/coordinator.toml').write_text(
            f'[coordinator]\nlisten = "127.0.0.1:{port}"\n')
        log = open(temp / 'coordinator.log', 'ab')
        coordinator = subprocess.Popen([str(BINARY), 'coordinator', 'run'], env=owned_worker.guarded(coordinator_env),
                                       stdout=log, stderr=log)
        stack.callback(lambda: (coordinator.terminate(), coordinator.wait(timeout=30)))

        workers = {}
        for name in ('a', 'b'):
            env = environment(name)
            (temp / name / 'project').mkdir(parents=True)
            subprocess.run(['git', 'init', '-q', str(temp / name / 'project')], check=True)
            if name == 'b':
                write_history(env, temp / name, HISTORY)
            config = temp / name / 'worker.toml'
            config.write_text(f'icons = "text"\n[plugins.terminal-tmux]\nsocket = {str(temp / name / "tmux.sock")!r}\n')
            stack.enter_context(owned_worker.worker(BINARY, str(temp / name / 'tmux.sock'), config, env,
                                                    temp / f'{name}.log'))
            workers[name] = dict(env=env, config=config, log=temp / f'{name}.log',
                                 control=owned_worker.Control(env, f'burst-{name}'))
        url = f'http://127.0.0.1:{port}'
        for name in ('a', 'b'):
            invited = waiting.wait(lambda: (lambda done: done if done.returncode == 0 else None)(subprocess.run(
                [str(BINARY), 'coordinator', 'invite'], env=coordinator_env, capture_output=True, text=True,
                timeout=30)), 'The coordinator gave no invite', 30)
            joined = subprocess.run([str(BINARY), '--config', str(workers[name]['config']), 'coordinator', 'join',
                                     url, invited.stdout.strip(), '--name', name],
                                    env=workers[name]['env'], capture_output=True, text=True, timeout=30)
            assert joined.returncode == 0, joined
        for name in ('a', 'b'):
            waiting.wait(lambda: workers[name]['control'].call('coordinator_status')['state'] == 'linked',
                         lambda: f'{name} did not link: ' + workers[name]['log'].read_text(errors='replace')[-2000:],
                         30)
        a = workers['a']['control']
        waiting.wait(lambda: len(a.call('list_history', {'limit': HISTORY})['entries']) >= HISTORY,
                     lambda: f'A never listed B\'s history: A lists {len(a.call("list_history", {"limit": HISTORY})["entries"])}, '
                     f'B its own {len(workers["b"]["control"].call("list_history", {"limit": HISTORY})["entries"])}', 60)

        # An agent on each worker, in its tmux server, whose status the bursts rewrite.
        launcher = temp / 'agent.py'
        launcher.write_text(AGENT)
        agents = {}
        for name in ('a', 'b'):
            ready = temp / f'agent-ready-{name}'
            socket = str(temp / name / 'tmux.sock')
            subprocess.run(['tmux', '-S', socket, '-f', '/dev/null', 'new-session', '-d', '-s', 'burst',
                            '-x', '160', '-y', '40', '-c', str(temp / name / 'project'),
                            sys.executable, str(launcher), str(temp / name / 'state/vendetta'), str(ready)],
                           env=workers[name]['env'], check=True)
            stack.callback(lambda socket=socket, env=workers[name]['env']: subprocess.run(
                ['tmux', '-S', socket, 'kill-server'], env=env, check=False))
            started = json.loads(waiting.wait(lambda: ready.exists() and ready.read_text(),
                                              f'{name}\'s agent never started', 30))
            stack.callback(lambda pid=started['pid']: kill(pid))
            agents[name] = dict(started, record=temp / name / 'state/vendetta' / f'{started["pid"]}.json', flips=0)

        def flip(name):
            agent = agents[name]
            agent['flips'] += 1
            hook = dict(provider='codex', pid=agent['pid'], process_start=agent['start'],
                        session_id=f'burst-{agent["pid"]}', state='running' if agent['flips'] % 2 else 'idle',
                        detail=f'Step {agent["flips"]}', updated_ms=int(time.time() * 1000))
            record = agent['record']
            record.with_suffix('.tmp').write_text(json.dumps(hook))
            record.with_suffix('.tmp').replace(record)
        for name in ('a', 'b'):
            flip(name)
            waiting.wait(lambda: any(entry.get('session_id', '').startswith('burst-')
                                     for entry in workers[name]['control'].call('list_agents', {'local': True})['agents']),
                         lambda: f'{name} never listed its agent', 30)

        # A's list order is listened to, as the apps do.
        listener = owned_worker.Control(workers['a']['env'], 'burst-listener')
        listener.call('subscribe', {'topics': ['list_order']})
        time.sleep(3)  # sleep-ok: the first list order is read before the bursts

        def burst(label, history, on=('b',), reads=False):
            """Events for `args.seconds`: the agent's status on each worker of `on`
            every PACE, and with `history` a new conversation in their history as
            often; with `reads`, a client of A's reading its listings after each,
            as the apps do. The load counts each worker logged meanwhile, and a
            little after."""
            marks = {name: worker['log'].stat().st_size for name, worker in workers.items()}
            end = time.monotonic() + args.seconds
            n = 0
            client = owned_worker.Control(workers['a']['env'], 'burst-reader') if reads else None
            while time.monotonic() < end:
                for name in on:
                    flip(name)
                if client:
                    client.call('list_agents')
                    client.call('list_history', {'limit': HISTORY})
                    client.call('overview')
                if history:
                    for name in on:
                        folder = temp / name / 'state/vendetta/history'
                        folder.mkdir(parents=True, exist_ok=True)
                        # One journal rewritten in place, as a running agent's is.
                        (folder / 'burst.tmp').write_text('[]')
                        (folder / 'burst.tmp').replace(folder / 'observed-burst.json')
                n += 1
                time.sleep(PACE)  # sleep-ok: the burst's pace
            # The last events settle and the counts are logged.
            time.sleep(3)  # sleep-ok: the counts' window closes after the burst
            counts = {}
            for name, worker in workers.items():
                with worker['log'].open(errors='replace') as file:
                    file.seek(marks[name])
                    counts[name] = load_counts(file.read())
            seconds = args.seconds + 3
            print(f'{label}: {n} rounds of events in {args.seconds:.0f} s')
            for name in ('a', 'b'):
                for key, value in sorted(counts[name].items()):
                    print(f'  {name}: {key} {value} ({value / seconds:.2f}/s)')
            return counts, seconds

        mixed, seconds = burst('History and Agents', True, on=('a', 'b'))
        agents_only, _ = burst('Agents alone', False)
        reading, _ = burst('A busy and read as the apps do, B quiet', True, on=('a',), reads=True)
        if args.report:
            return
        a_mixed, a_agents, b_agents = mixed['a'], agents_only['a'], agents_only['b']
        most = seconds / 2 + 2
        for counts in (a_mixed, a_agents):
            assert counts.get('list order recomputed', 0) <= most, counts
            assert counts.get('list order read fleet history', 0) <= most, counts
        print('PASS a burst recomputes the list order at most every 2 s')
        # Agents events alone: A's own history is never read again, and B's only
        # as often as B's own History events say it changed.
        assert a_agents.get('list order read own history', 0) == 0, a_agents
        assert a_agents.get('list order read fleet history', 0) <= b_agents.get('list order read own history', 0) + 1, \
            (a_agents, b_agents)
        assert a_agents.get('list order read fleet agents', 0) >= 1, a_agents
        print('PASS Agents events read only agents; B\'s history is read again only after its History events')
        # B's status records, written 20 times a second, ask A for its agents only as A's change.
        assert b_agents.get('asked the fleet list_agents', 0) <= 2 * most, b_agents
        print('PASS a status record written on B asks A for its agents only after A changes')
        # A's clients read its listings on every change of A's own: B's parts are
        # asked again only after B's change, or once they are 10 s old.
        a_reading = reading['a']
        for method in ('list_agents', 'list_history', 'overview'):
            asked = a_reading.get(f'asked the fleet {method}', 0)
            reused = a_reading.get(f'reused the fleet {method}', 0)
            assert asked <= seconds / 10 + 3 and reused >= 10, (method, a_reading)
        print('PASS reads of A\'s own changes reuse B\'s listings until B changes')

if __name__ == '__main__':
    main()
