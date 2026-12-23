"""Waits in line for a slot of tests/slot's, then becomes the command; a holder (slot_hold.py) has the locks.

    python3 tests/fixtures/slot_queue.py TOKEN [DIR POOL [OPTION...] NAME...] -- COMMAND [ARGS...]

The slot is the first of the lock files NAME in DIR that is free. Whoever has waited longest for POOL gets
it. How many slots there are can differ from one waiter to the next (VENDETTA_SLOTS), so each leaves the
slots that one before it could use to that one, and may take those beyond. With the slot come, all or none:

    --own NAME      a lock only some want (a resource, a checkout): while it is taken, those waiting
                    for it hold up nobody else; again for more, as the next
    --shared NAME   a lock held together with others who share it
    --after NAME    nobody may hold this lock just then; it is not taken
    --alone NAME    such a lock, held by nobody else: this one runs alone, and nobody in its line passes it
    --first NAME    a lock kept from the moment it is this one's turn: it keeps out a tests/slot that
                    knows no line (another checkout's)
    --line NAME     those of several pools wait in one line, for one that runs alone among them
    --calm          the host is not too busy for a test that measures time, or 2 minutes passed
    --ports         the web's ports in the command's environment are the slot's own
    --ctype=VALUE   LC_CTYPE as the caller has it: Python sets its own

A waiter's place is an empty file in DIR/line-NAME, named by when it came and what it wants, which it locks
and touches each time it asks. A killed one loses the lock, and its file is removed; one that is stopped or
frozen stops touching it, and is passed until it goes on, as is one whose name says nothing here. Until its turn a waiter holds none of the locks.

It says what it waits for on stderr, or in the file VENDETTA_SLOT_SAYS names (tests/run.py's)."""

import argparse
import contextlib
import fcntl
import os
import re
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
# The slots one that runs alone leaves to nobody.
ALL = 10 ** 6
PORTS = {'E2E_MOCK_PORT': 8798, 'E2E_WEB_PORT': 5181, 'E2E_WEBKIT_PORT': 8796}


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
    def __init__(self, folder, name, pool, own, slots):
        self.folder, self.pool, self.own, self.slots = folder, pool, own, slots
        self.line = folder / f'line-{name}'
        self.line.mkdir(exist_ok=True)
        # The monotonic clock is one for all processes, and no change of the time of day reorders them.
        self.path = self.line / f'{time.monotonic_ns():020}-{os.getpid()}-{slots}-{",".join((pool, *own))}'
        while True:
            self.place = os.open(self.path, os.O_RDWR | os.O_CREAT, 0o666)
            fcntl.flock(self.place, fcntl.LOCK_EX)
            self.touch()
            # Before it was locked another may have taken it for a dead one's.
            with contextlib.suppress(FileNotFoundError):
                if os.path.samestat(os.stat(self.path), os.fstat(self.place)):
                    return
            os.close(self.place)

    def touch(self):
        now = time.monotonic()
        os.utime(self.place, (now, now))
        return now

    def leave(self):
        self.path.unlink(missing_ok=True)
        os.close(self.place)

    def look(self):
        """How many are before this one in its way, how many slots they leave to nobody after them, and
        whether one more is silent."""
        now = self.touch()
        before, claimed, silent = 0, 0, False
        for name in sorted(os.listdir(self.line)):
            if name >= self.path.name:
                break
            # What is there may be another version's, or no waiter's at all.
            path, known = self.line / name, re.fullmatch(r'\d+-\d+-(\d+)-([^,]+),?(.*)', name)
            with contextlib.suppress(OSError):
                if free(path, 0):
                    path.unlink()
                elif not known:
                    continue
                elif abs(now - path.stat().st_mtime) > SILENT:
                    silent = True
                elif known[2] != self.pool and ALL not in (int(known[1]), self.slots):
                    continue
                elif all(own in self.own or free(self.folder / own) for own in known[3].split(',') if own):
                    before, claimed = before + 1, max(claimed, int(known[1]))
        return before, claimed, silent


def called(name):
    if name.startswith('resource-'):
        return f'the {name[len("resource-"):]}, which one check at a time may use'
    return 'the other iOS check of this checkout to end' if name.startswith('ios-checkout-') else f'a slot ({name})'


def say(what):
    if path := os.environ.get('VENDETTA_SLOT_SAYS'):
        with contextlib.suppress(OSError):
            Path(path).write_text(what)
    else:
        print(f'tests/slot: waiting for {what}', file=sys.stderr, flush=True)


def wait(asked):
    """Waits for the slot; its number, from 1. The locks stay open in this process."""
    folder, came, own = asked.folder, time.monotonic(), asked.own
    line = Line(folder, asked.line or asked.pool, asked.pool, own, ALL if asked.alone else len(asked.names))
    first, said, pause = None, set(), min(ASK, 0.05)
    alone = 'a test that runs alone to end'

    def take(slots, silent, got):
        """What this one still waits for; None once `got` has all the locks, by name."""
        def get(name, how=fcntl.LOCK_EX):
            if (found := lock(folder / name, how)) is not None:
                got[name] = found
            return found is not None
        for name in own:
            if not free(folder / name):
                return called(name)
        # A silent waiter may hold what it took first, which only keeps out who knows no line.
        if not silent and (asked.after and not free(folder / asked.after) or asked.first and slots and first is None):
            return alone
        if slots and asked.calm and time.monotonic() - came < CALM and busy():
            return 'a less busy computer'
        for name in asked.shared if slots else ():
            if awaited(folder / name) or not get(name, fcntl.LOCK_SH):
                return alone
        if slots and asked.alone and not get(asked.alone):
            return 'the running tests to end, to run alone'
        if not any(map(get, slots)):
            return called(asked.pool)
        # Last: others take one whose own lock is taken for one that waits for it, and pass it.
        return next((called(name) for name in own if not get(name)), None)

    while True:
        before, claimed, silent = line.look()
        slots = asked.names[claimed:] if not asked.alone or not before else []
        if asked.first and slots and first is None:
            first = lock(folder / asked.first)
        elif first is not None and not slots:
            os.close(first)
            first = None
        what = take(slots, silent, got := {})
        if not what:
            line.leave()
            return next(number for number, name in enumerate(asked.names, 1) if name in got)
        for found in got.values():
            os.close(found)
        if what not in said:
            said.add(what)
            say(what + (f', {before} before this one' if before and what == called(asked.pool) else ''))
        # Soon at first: one before this one may only be about to take one of many free slots.
        time.sleep(pause)
        pause = min(ASK, 2 * pause)


def main(argv):
    split = argv.index('--')
    parser = argparse.ArgumentParser()
    parser.add_argument('token')
    parser.add_argument('folder', type=Path, nargs='?')
    parser.add_argument('pool', nargs='?')
    parser.add_argument('names', nargs='*')
    for option in ('--own', '--shared'):
        parser.add_argument(option, action='append', default=[])
    for option in ('--alone', '--after', '--first', '--line', '--ctype'):
        parser.add_argument(option)
    for option in ('--calm', '--ports'):
        parser.add_argument(option, action='store_true')
    asked, command = parser.parse_intermixed_args(argv[:split]), argv[split + 1:]
    # A waiter ends of Ctrl-C at once, unless it was started to ignore it.
    if signal.getsignal(signal.SIGINT) != signal.SIG_IGN:
        signal.signal(signal.SIGINT, signal.SIG_DFL)
    number = wait(asked) if asked.pool else 1
    if asked.ports:
        for name, port in PORTS.items():
            os.environ[name] = os.environ.get(name) or str(port + 10 * (number - 1))
    os.environ.pop('VENDETTA_SLOT_SAYS', None)
    os.environ.pop('LC_CTYPE', None)
    if asked.ctype is not None:
        os.environ['LC_CTYPE'] = asked.ctype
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
