#!/usr/bin/env python3
"""A command's own time: how long it would have taken with a CPU for each of its threads that was
ready to run. Its wall time, less the time its threads waited for a CPU, or for the disk (a machine
that swaps): what other work on the machine adds. A sleep, a timer or a slow peer counts whole.

It runs the command in a cgroup of its own and, every STEP seconds, looks at the state of the
threads in it. While some are ready to run (R), the command wanted that many CPUs, up to nproc's;
the CPU time it got, over the CPU time it wanted, is the speed it ran at, and its busy time counts at that
speed. The kernel's own count of such waits (PSI, cpu.pressure) misses most of them under a sched_ext
scheduler.

    python3 tests/fixtures/own_time.py FOLDER COMMAND...

runs COMMAND, exits as it does, and leaves {command, test, binary, seconds, wall} in a JSON file in
FOLDER; tests/fixtures/gate_budget.py gives it to nextest as the test binaries' runner. Where no cgroup can be
made (macOS, a container), COMMAND runs unmeasured and leaves nothing: its wall time stands.
"""

import json
import os
import signal
import subprocess
import sys
import time
import uuid
from pathlib import Path

STEP = 0.01


def new_cgroup():
    """A new cgroup below this process's, or None where there can be none."""
    try:
        own = Path('/proc/self/cgroup').read_text().strip().split('\n')[-1]
        if not own.startswith('0::'):
            return None
        folder = Path('/sys/fs/cgroup' + own[3:]) / f'own-time-{uuid.uuid4().hex}'
        folder.mkdir()
        return folder
    except OSError:
        return None


def remove(cgroup):
    """Removes `cgroup`; one that still holds a process the command left goes with the scope."""
    try:
        cgroup.rmdir()
    except OSError:
        pass


def available():
    cgroup = new_cgroup()
    if cgroup:
        remove(cgroup)
    return cgroup is not None


def states(cgroup):
    """The scheduler states of the threads in `cgroup`: R ready or running, D waiting for the disk."""
    found = []
    for thread in (cgroup / 'cgroup.threads').read_text().split():
        try:
            with open(f'/proc/{thread}/stat', 'rb') as file:
                found.append(file.read().rsplit(b')', 1)[1].split()[0])
        except (OSError, IndexError):
            pass  # it ended meanwhile
    return found


def cpus():
    """The CPUs a command here may use at once: the slice's quota, where nproc reads it."""
    done = subprocess.run(['nproc'], capture_output=True, text=True)
    return int(done.stdout) if done.returncode == 0 else os.cpu_count() or 1


def run(command):
    """Runs `command`: (its exit code, own seconds or None, wall seconds)."""
    cgroup = new_cgroup()
    if cgroup is None:
        began = time.monotonic()
        return subprocess.run(command).returncode, None, time.monotonic() - began
    try:
        most = cpus()
        join = lambda: (cgroup / 'cgroup.procs').write_text(str(os.getpid()))
        busy = wanted = disk = 0.0
        began = last = time.monotonic()
        process = subprocess.Popen(command, preexec_fn=join)
        while process.poll() is None:
            time.sleep(STEP)
            seen = states(cgroup)
            now = time.monotonic()
            if (ready := seen.count(b'R')):
                busy += now - last
                wanted += (now - last) * min(ready, most)
            elif b'D' in seen:
                disk += now - last
            last = now
        wall = time.monotonic() - began
        used = next(int(line.split()[1]) for line in (cgroup / 'cpu.stat').read_text().splitlines()
                    if line.startswith('usage_usec')) / 1e6
        speed = min(1.0, used / wanted) if wanted else 1.0
        return process.returncode, wall - disk - busy * (1 - speed), wall
    finally:
        remove(cgroup)


def main():
    folder, command = Path(sys.argv[1]), sys.argv[2:]
    # The runner of a test binary that only lists its tests, or where nothing can be measured.
    if '--list' in command or not available():
        os.execvp(command[0], command)
    code, seconds, wall = run(command)
    test = command[command.index('--exact') + 1] if '--exact' in command[:-1] else None
    (folder / f'{uuid.uuid4().hex}.json').write_text(json.dumps({
        'command': command, 'test': test, 'binary': os.environ.get('NEXTEST_BINARY_ID'),
        'seconds': seconds, 'wall': wall}))
    if code < 0:  # ended by a signal: so does this, which nextest names
        if -code not in (signal.SIGKILL, signal.SIGSTOP):
            signal.signal(-code, signal.SIG_DFL)
        os.kill(os.getpid(), -code)
    return code


if __name__ == '__main__':
    sys.exit(main())
