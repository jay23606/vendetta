#!/usr/bin/env python3
"""What a coordinator costs, on owned processes only: an owned coordinator and
owned workers that join it. Times the reads a worker's fleet routes (listings,
overview, alerts) as a client of its control socket does, the coordinator's own
`list_workers` (a fan-out to every linked worker), and a burst of them at once;
then counts the coordinator's threads by name, its memory, and its CPU, idle
and under the calls.

Usage, after cargo build --profile itest --locked:
    python3 tests/coordinator_bench.py [BINARY_DIR] [--coordinator BINARY] [--calls N] [--workers N] [--clients N]
Run it under `tests/slot --integration`, before and after a change.
"""
import argparse
import collections
import concurrent.futures
import contextlib
import json
import os
import socket
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import owned_worker  # noqa: E402
from fixtures import build, waiting  # noqa: E402

TICKS = os.sysconf('SC_CLK_TCK')


class Hub(owned_worker.Control):
    """A client of the coordinator's control socket."""

    def connect(self):
        path = owned_worker.control_socket(self.env).with_name(
            owned_worker.state_key(Path(self.env['XDG_STATE_HOME']) / 'vendetta-coordinator') + '.sock')
        waiting.wait(path.exists, "The coordinator's control socket is missing", 30, every=.05)
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.connect(str(path))
        self.socket.setblocking(False)
        self.buffer = bytearray()
        self.sequence = 0


def cpu_seconds(pid):
    fields = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / TICKS


def threads(pid):
    names = collections.Counter()
    for task in Path(f'/proc/{pid}/task').iterdir():
        with contextlib.suppress(OSError):
            names[(task / 'comm').read_text().strip()] += 1
    return names


def per_thread(pid):
    """CPU time (ns) and voluntary switches by thread name."""
    names = collections.defaultdict(lambda: [0, 0])
    for task in Path(f'/proc/{pid}/task').iterdir():
        with contextlib.suppress(OSError):
            name = (task / 'comm').read_text().strip()
            ran = int((task / 'schedstat').read_text().split()[0])
            switches = next(line for line in (task / 'status').read_text().splitlines()
                            if line.startswith('voluntary_ctxt_switches'))
            names[name][0] += ran
            names[name][1] += int(switches.split()[1])
    return names


def memory(pid):
    """RssAnon and PSS, in MB."""
    status = dict(line.split(':', 1) for line in Path(f'/proc/{pid}/status').read_text().splitlines())
    rollup = dict(line.split(':', 1) for line in Path(f'/proc/{pid}/smaps_rollup').read_text().splitlines()[1:])
    kb = lambda value: int(value.split()[0]) / 1024  # noqa: E731
    return kb(status['RssAnon']), kb(rollup['Pss'])


def timed(call, count):
    times = []
    for _ in range(count):
        started = time.perf_counter()
        call()
        times.append(1000 * (time.perf_counter() - started))
    times.sort()
    return times


def line(label, times):
    return (f'{label:22} median {statistics.median(times):7.1f} ms  p90 {times[int(len(times) * .9)]:7.1f}  '
            f'max {times[-1]:7.1f}')


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('bin', type=Path, nargs='?', default=build.BIN)
    parser.add_argument('--coordinator', type=Path,
                        help="the coordinator's binary, to compare one against another under the same workers")
    parser.add_argument('--calls', type=int, default=20)
    parser.add_argument('--workers', type=int, default=1, help='owned workers that join')
    parser.add_argument('--clients', type=int, default=0,
                        help='idle control clients of the coordinator, each subscribed to workers')
    parser.add_argument('--burst', type=int, default=16, help='list_workers calls at once')
    parser.add_argument('--idle', type=float, default=20, help='seconds of idle CPU to measure')
    args = parser.parse_args()
    binary = (args.bin / 'vendetta').resolve(strict=True)
    hub_binary = (args.coordinator or binary).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='vt-') as temporary, \
            contextlib.ExitStack() as stack:
        temp = Path(temporary)
        base = {key: value for key, value in os.environ.items() if key not in ('TMUX', 'TMUX_PANE')}

        def environment(name):
            env = {**base, 'XDG_STATE_HOME': str(temp / name / 'state'),
                   'XDG_CONFIG_HOME': str(temp / name / 'config')}
            (temp / name / 'config/vendetta').mkdir(parents=True)
            return env
        coordinator_env = environment('coordinator')
        port = waiting.free_port()
        (temp / 'coordinator/config/vendetta/coordinator.toml').write_text(
            f'[coordinator]\nlisten = "127.0.0.1:{port}"\n')
        log = open(temp / 'coordinator.log', 'ab')
        coordinator = subprocess.Popen([str(hub_binary), 'coordinator', 'run'], env=owned_worker.guarded(coordinator_env),
                                       stdout=log, stderr=log)
        stack.callback(lambda: (coordinator.terminate(), coordinator.wait(timeout=30)))
        controls = []
        for index in range(args.workers):
            name = f'w{index}'
            env = environment(name)
            config = temp / f'{name}/worker.toml'
            config.write_text(f'icons = "text"\n[plugins.terminal-tmux]\nsocket = {str(temp / name / "tmux.sock")!r}\n')
            stack.enter_context(owned_worker.worker(binary, str(temp / name / 'tmux.sock'), config, env,
                                                    temp / f'{name}.log'))
            control = owned_worker.Control(env, 'coordinator-bench')
            # The coordinator's socket may not be up at once.
            invited = waiting.wait(lambda: (lambda done: done if done.returncode == 0 else None)(subprocess.run(
                [str(hub_binary), 'coordinator', 'invite'], env=coordinator_env, capture_output=True, text=True,
                timeout=30)), 'The coordinator gave no invite', 30)
            joined = subprocess.run([str(binary), '--config', str(config), 'coordinator', 'join',
                                     f'http://127.0.0.1:{port}', invited.stdout.strip(), '--name', name],
                                    env=env, capture_output=True, text=True, timeout=60)
            assert joined.returncode == 0, joined
            waiting.wait(lambda: control.call('coordinator_status')['state'] == 'linked',
                         lambda: f'{name} did not link: ' + (temp / f'{name}.log').read_text(errors='replace')[-2000:],
                         60)
            controls.append(control)
        hub = Hub(coordinator_env, 'coordinator-bench')
        waiting.wait(lambda: len(hub.call('list_workers')['workers']) == args.workers,
                     'Not every worker is listed', 30)
        clients = []
        for _ in range(args.clients):
            client = Hub(coordinator_env, 'coordinator-bench-idle')
            client.call('subscribe', {'topics': ['workers']})
            clients.append(client)
        pid = coordinator.pid
        control = controls[0]
        cpu = cpu_seconds(pid)
        phase = cpu
        for method in ('list_agents', 'list_history', 'list_projects', 'alerts', 'live'):
            control.call(method)
            print(line(method, timed(lambda: control.call(method), args.calls)))
        print(f'coordinator CPU under the worker reads {cpu_seconds(pid) - phase:.2f} s')
        phase, threads_before = cpu_seconds(pid), per_thread(pid)
        hub.call('list_workers')
        print(line('list_workers', timed(lambda: hub.call('list_workers'), args.calls)))
        print(f'coordinator CPU under list_workers {cpu_seconds(pid) - phase:.2f} s')
        threads_after = per_thread(pid)
        print('  by thread: ' + ', '.join(
            f'{name} {(threads_after[name][0] - threads_before[name][0]) / 1e6:.1f} ms '
            f'{threads_after[name][1] - threads_before[name][1]} wakes'
            for name in sorted(threads_after, key=lambda name: threads_before[name][0] - threads_after[name][0])
            if threads_after[name][1] > threads_before[name][1]))
        burst_clients = [Hub(coordinator_env, 'coordinator-bench-burst') for _ in range(args.burst)]

        def burst():
            with concurrent.futures.ThreadPoolExecutor(len(burst_clients)) as pool:
                list(pool.map(lambda client: client.call('list_workers'), burst_clients))
        print(line(f'list_workers x{args.burst}', timed(burst, max(3, args.calls // 4))))
        busy = cpu_seconds(pid) - cpu
        print(f'coordinator CPU under the calls {busy:.2f} s')
        for client in burst_clients:
            client.close()
        cpu, started, before = cpu_seconds(pid), time.monotonic(), per_thread(pid)
        time.sleep(args.idle)  # sleep-ok: the idle window whose CPU is measured.
        seconds = time.monotonic() - started
        idle = (cpu_seconds(pid) - cpu) / seconds
        after = per_thread(pid)
        wakes = {name: ((after[name][0] - before[name][0]) / 1e6, (after[name][1] - before[name][1]) / seconds)
                 for name in after}
        print('coordinator idle, by thread: ' + ', '.join(
            f'{name} {cpu:.1f} ms {rate:.1f} wakes/s'
            for name, (cpu, rate) in sorted(wakes.items(), key=lambda item: -item[1][1]) if rate >= .1 or cpu >= .1))
        anon, pss = memory(pid)
        print(f'coordinator idle CPU {100 * idle:.2f}% of a core  RssAnon {anon:.1f} MB  PSS {pss:.1f} MB')
        names = threads(pid)
        print(f'coordinator threads {sum(names.values())}: ' +
              ', '.join(f'{name} {count}' for name, count in names.most_common()))
        for client in clients:
            client.close()


if __name__ == '__main__':
    main()
