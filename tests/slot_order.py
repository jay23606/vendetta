#!/usr/bin/env python3
"""tests/slot gives a free slot to whoever has waited longest, and says how many are before a waiter.

With lock folders of the test's own, whose locks the test holds as a tests/slot that knows no line
does. A build waits behind one that is killed and one that is stopped: both are passed, and the
stopped one still has its turn once it goes on. One that came when there were fewer slots is not
passed by one that came when there were more. Among integration tests one that wants a taken
resource holds up nobody; one that runs alone keeps its turn, and the older tests/slot out, but not
while it is stopped. A check run inside a check, and a build in one, wait for nobody.

It signals only the tests/slot it started.

Run: python3 tests/slot_order.py
"""

import faulthandler
import fcntl
import os
import signal
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SLOT = str(ROOT / 'tests/slot')
sys.path.insert(0, str(ROOT / 'tests/fixtures'))
import reaper  # noqa: E402

# A guard no case comes near but on a very busy machine.
PATIENCE = 240


def environment(locks, slots=1):
    env = {**os.environ, 'VENDETTA_SLOT_LOCKS': str(locks), 'VENDETTA_SLICE': '0', 'RUSTC_WRAPPER': 'true',
           'VENDETTA_MAX_CPU_PRESSURE': '101', 'VENDETTA_MAX_LOAD': '100000', 'VENDETTA_SLOTS': str(slots),
           'VENDETTA_INTEGRATION_SLOTS': '1', 'VENDETTA_TEST_SLOT_ASK_MS': '50', 'VENDETTA_TEST_SLOT_SILENT_MS': '3000'}
    for name in ('VENDETTA_SLOT_HELD', 'VENDETTA_CHECK_HELD', 'VENDETTA_TEST_RUN', 'VENDETTA_SLOT_TOKEN'):
        env.pop(name, None)
    return env


@contextmanager
def holding(path, how=fcntl.LOCK_EX):
    with open(path, 'a') as file:
        fcntl.flock(file, how)
        yield


class Waiters:
    """Those waiting, in the order they came; each writes its name once it runs."""

    def __init__(self, folder):
        folder.mkdir()
        self.folder, self.locks, self.started = folder, folder / 'locks', []
        self.locks.mkdir()
        os.mkfifo(folder / 'ran')
        self.ran = os.open(folder / 'ran', os.O_RDWR)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        for process in self.started:
            if process.poll() is None:
                process.kill()
            process.communicate()
        os.close(self.ran)

    def add(self, name, *flags, before=None, slots=1):
        process = subprocess.Popen([SLOT, *flags, 'sh', '-c', f'echo {name} > {self.folder}/ran'], cwd=self.folder,
                                   env=environment(self.locks, slots),
                                   stdin=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        self.started.append(process)
        said = before is None or process.stderr.readline()
        assert before is None or said.startswith('tests/slot: waiting') and said.endswith(f', {before} before this one\n'), (name, said)
        return process

    def next(self):
        return os.read(self.ran, 64).decode().split()


def builds(temp):
    with Waiters(temp / 'builds') as line:
        with holding(line.locks / 'slot1'):
            killed = line.add('killed', before=0)
            stopped = line.add('stopped', before=1)
            line.add('third', before=2)
            line.add('fourth', before=3)
            killed.kill()
            stopped.send_signal(signal.SIGSTOP)
        assert line.next() == ['third'] and line.next() == ['fourth']
        stopped.send_signal(signal.SIGCONT)
        assert line.next() == ['stopped']


def counts(temp):
    with Waiters(temp / 'counts') as line:
        with holding(line.locks / 'slot1'), holding(line.locks / 'slot2'), holding(line.locks / 'slot4'):
            line.add('two', before=0, slots=2)
            line.add('four', slots=4)
            assert line.next() == ['two'] and line.next() == ['four']


def integration(temp):
    with Waiters(temp / 'integration') as line:
        with holding(line.locks / 'resource-desk'):
            with holding(line.locks / 'integration', fcntl.LOCK_SH):
                line.add('desk', '--integration', '--exclusive=desk', before=0)
                alone = line.add('alone', '--integration', '--exclusive', before=0)
                line.add('parallel', '--integration', before=1)
                with open(line.locks / 'integration-gate', 'a') as gate:
                    try:
                        fcntl.flock(gate, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        raise AssertionError('an older tests/slot is not kept out')
                    except BlockingIOError:
                        pass
                alone.send_signal(signal.SIGSTOP)
                assert line.next() == ['parallel']
                alone.send_signal(signal.SIGCONT)
            assert line.next() == ['alone']
        assert line.next() == ['desk']
        for process in line.started:
            assert process.wait(timeout=PATIENCE) == 0
        assert not list(line.locks.glob('line-*/*')), 'left in the line'


def nested(temp):
    locks = temp / 'nested'
    locks.mkdir()
    with holding(locks / 'slot1'):
        inner = f'"{SLOT}" --integration --exclusive echo check && "{SLOT}" echo build'
        done = subprocess.run([SLOT, '--integration', 'sh', '-c', inner], cwd=temp, env=environment(locks),
                              capture_output=True, text=True, timeout=PATIENCE)
    assert done.returncode == 0 and done.stdout.split() == ['check', 'build'], done


def main():
    # Whatever it waits for, it ends: with every thread's stack, and the reaper ends what it started.
    reaper.start()
    faulthandler.dump_traceback_later(PATIENCE, exit=True)
    with tempfile.TemporaryDirectory(prefix='vt-order-') as directory, ThreadPoolExecutor() as pool:
        for case in [pool.submit(check, Path(directory)) for check in (builds, counts, integration, nested)]:
            case.result()
    print('PASS a free slot goes to whoever waited longest, past those killed, stopped or waiting for their own')


if __name__ == '__main__':
    main()
