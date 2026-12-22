"""Waits in line for a slot of tests/slot's, then becomes the command; a holder (slot_hold.py) has the locks.

    python3 tests/fixtures/slot_queue.py TOKEN [DIR POOL [OPTION...] NAME...] -- COMMAND [ARGS...]

The slot is the first of the lock files NAME in DIR that is free; the command finds its number, from
1, in VENDETTA_SLOT_NUMBER. Whoever has waited longest in POOL gets it. How many slots there are can
differ from one waiter to the next (VENDETTA_SLOTS): what the last to come says holds for all in line,
so nobody is passed for having come when there were fewer. With the slot come, all or none:

    --own NAME      a lock only some want (a resource, a checkout): while it is taken, those waiting
                    for it hold up nobody else
    --shared NAME   a lock held together with others who share it
    --after NAME    nobody may hold this lock just then; it is not taken
    --first NAME    a lock kept from the moment it is this one's turn: it keeps out a tests/slot that
                    knows no line (another checkout's, from before it)
    --calm          the host is not too busy for a test that measures time, or 2 minutes passed

A waiter's place is a file in DIR/line-POOL, named by when it came, which it locks and touches each
time it asks. A killed one loses the lock, and its file is removed; one that is stopped or frozen
stops touching it, and is passed until it goes on. Until its turn a waiter holds none of the locks."""

import argparse
import fcntl
import os
import signal
import sys
import time
from pathlib import Path

import procs
import slot_hold

ASK = float(os.environ.get('VENDETTA_TEST_SLOT_ASK_MS', '1000')) / 1000
# Longer than a busy host keeps a waiter from asking; one passed by mistake only loses that turn.
SILENT = float(os.environ.get('VENDETTA_TEST_SLOT_SILENT_MS', '10000')) / 1000
CALM = 120


def lock(path, how=fcntl.LOCK_EX, create=os.O_CREAT):
    """The file open and locked, on a descriptor no command inherits; or None."""
    found = os.open(path, os.O_RDWR | create, 0o666)
    try:
        fcntl.flock(found, how | fcntl.LOCK_NB)
        return found
    except BlockingIOError:
        os.close(found)
        return None


def free(path, create=os.O_CREAT):
    if (found := lock(path, fcntl.LOCK_SH, create)) is None:
        return False
    os.close(found)
    return True


def awaited(path):
    """Whether somebody waits to have the lock alone: sharing it on and on would keep them out."""
    try:
        with open('/proc/locks') as file:
            # By inode alone: on btrfs /proc/locks names another device than stat does.
            inode = f':{os.stat(path).st_ino}'
            return any(words[1] == '->' and words[4] == 'WRITE' and words[6].endswith(inode)
                       for words in map(str.split, file) if len(words) > 6)
    except OSError:
        return False


def pressure():
    """The share of the last 10 s some task in the tests slice waited for a CPU, in percent. Not the
    load average: the slice's throttled threads count toward it, so it reads high while tests run
    fine under the slice's quota."""
    group = Path('/proc/self/cgroup').read_text().rpartition('0::')[2].split('\n')[0]
    for path in (Path('/sys/fs/cgroup' + os.path.dirname(group), 'cpu.pressure'), Path('/proc/pressure/cpu')):
        try:
            return float(path.read_text().split('avg10=')[1].split()[0])
        except (OSError, IndexError):
            continue
    return 0


def busy():
    if procs.PROCFS:
        return pressure() >= float(os.environ.get('VENDETTA_MAX_CPU_PRESSURE', '30'))
    return os.getloadavg()[0] >= float(os.environ.get('VENDETTA_MAX_LOAD') or os.environ.get('VENDETTA_CORES') or 4)


class Line:
    def __init__(self, folder, pool, own, slots):
        self.folder, self.own, self.slots = folder, own, slots
        self.line = folder / f'line-{pool}'
        self.line.mkdir(exist_ok=True)
        # The monotonic clock is one for all processes, and no change of the time of day reorders them.
        self.name = f'{time.monotonic_ns():020}-{os.getpid()}-{own}'
        # Hidden until it is locked: an unlocked one is taken for a dead waiter's.
        hidden = self.line / f'.{self.name}'
        self.place = lock(hidden)
        os.write(self.place, ' '.join(slots).encode())
        hidden.rename(self.line / self.name)

    def leave(self):
        (self.line / self.name).unlink(missing_ok=True)
        os.close(self.place)

    def look(self):
        """How many to wait for, whether one before them is silent, and the slots there are."""
        os.utime(self.place)
        waiting, silent, slots = 0, False, self.slots
        for name in sorted(os.listdir(self.line)):
            if name == self.name or name.startswith('.'):
                continue
            path = self.line / name
            try:
                quiet = time.time() - path.stat().st_mtime > SILENT
                if free(path, 0):
                    path.unlink()
                elif quiet:
                    silent = silent or name < self.name
                elif name > self.name:
                    # Not those of one that runs alone, which wants another lock.
                    said = path.read_text().split()
                    slots = said if said[:1] == slots[:1] else slots
                elif (own := name.split('-', 2)[2]) in ('', self.own) or free(self.folder / own):
                    waiting += 1
            except FileNotFoundError:
                pass
        return waiting, silent, slots


def wait(asked):
    """Waits for the slot; its number. The locks stay open in this process."""
    folder, came = asked.folder, time.monotonic()
    line = Line(folder, asked.pool, asked.own or '', asked.names)
    first = None

    def take(silent, slots):
        """The slot's number once all the locks are free; else none is kept."""
        if asked.calm and time.monotonic() - came < CALM and busy():
            return None
        # A silent waiter may hold what it took first, which only keeps out who knows no line.
        if asked.after and not silent and not free(folder / asked.after):
            return None
        got = []
        if asked.own:
            got.append(lock(folder / asked.own))
        if asked.shared:
            shared = folder / asked.shared
            got.append(None if awaited(shared) else lock(shared, fcntl.LOCK_SH))
        if None not in got:
            for number, name in enumerate(slots, 1):
                if lock(folder / name) is not None:
                    return number
        for found in got:
            if found is not None:
                os.close(found)
        return None

    said = False
    while True:
        waiting, silent, slots = line.look()
        number = None
        if not waiting:
            if asked.first and first is None:
                first = lock(folder / asked.first)
            if not asked.first or first is not None or silent:
                number = take(silent, slots)
        elif first is not None:
            os.close(first)
            first = None
        if number:
            line.leave()
            return number
        if not said:
            said = True
            print(f'tests/slot: waiting for a slot ({asked.pool}), {waiting} before this one', file=sys.stderr, flush=True)
        time.sleep(ASK)


def main(argv):
    split = argv.index('--')
    parser = argparse.ArgumentParser()
    parser.add_argument('token')
    parser.add_argument('folder', type=Path, nargs='?')
    parser.add_argument('pool', nargs='?')
    parser.add_argument('names', nargs='*')
    for option in ('--own', '--shared', '--after', '--first'):
        parser.add_argument(option)
    parser.add_argument('--calm', action='store_true')
    asked, command = parser.parse_intermixed_args(argv[:split]), argv[split + 1:]
    # A waiter ends of Ctrl-C at once, unless it was started to ignore it.
    if signal.getsignal(signal.SIGINT) != signal.SIG_IGN:
        signal.signal(signal.SIGINT, signal.SIG_DFL)
    if asked.pool:
        os.environ['VENDETTA_SLOT_NUMBER'] = str(wait(asked))
    slot_hold.hold(asked.token, command)
    if asked.token:
        os.environ['VENDETTA_TEST_RUN'] = asked.token
    # Python ignores these, and the command would too.
    signal.signal(signal.SIGPIPE, signal.SIG_DFL)
    signal.signal(signal.SIGXFSZ, signal.SIG_DFL)
    # By bash, which runs a script without `#!` and says what it cannot run as a shell does.
    os.execvp('bash', ['bash', '-c', 'exec "$@"', 'tests/slot', *command])


if __name__ == '__main__':
    main(sys.argv[1:])
