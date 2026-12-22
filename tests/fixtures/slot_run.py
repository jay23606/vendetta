"""Runs a command for tests/slot, which holds its locks open on descriptors 5 to 9.

    python3 tests/fixtures/slot_run.py TOKEN COMMAND [ARGS...]

The command never gets the locks. A holder does: a child of this process, and the command's parent.
It keeps them until the command has ended and, with a TOKEN, what the command left running is ended
too: whatever carries VENDETTA_TEST_RUN=TOKEN (tests/fixtures/reaper.py). So nothing left behind
keeps a slot, and none is let go early, though this process is killed.

A signal to this process alone goes on to the command; one to the group it had already. It takes
the time it needs to end, and then this process ends of the same signal, so a script that called
tests/slot stops too."""

import contextlib
import os
import select
import signal
import sys

import relay

LOCKS = range(5, 10)


def opened(numbers):
    found = []
    for number in numbers:
        with contextlib.suppress(OSError):
            os.fstat(number)
            found.append(number)
    return found


def close(numbers):
    for number in numbers:
        os.close(number)


def start(token, command, locks, cuts):
    """The command's process."""
    if pid := os.fork():
        return pid
    try:
        close(locks)
        for number in (*cuts, signal.SIGPIPE, signal.SIGXFSZ):
            signal.signal(number, signal.SIG_DFL)
        signal.pthread_sigmask(signal.SIG_UNBLOCK, cuts)
        os.execvpe(command[0], command, {**os.environ, **({'VENDETTA_TEST_RUN': token} if token else {})})
    except OSError as error:
        os.write(2, f'tests/slot: {command[0]}: {error.strerror}\n'.encode())
        os._exit(127 if isinstance(error, FileNotFoundError) else 126)


def hold(token, command, locks, tell, cuts):
    """Runs the command holding the locks, ends what it left, and returns its exit code."""
    for number in cuts:
        signal.signal(number, lambda *_: None)
    if signal.sigpending() & set(cuts):
        return 1  # Cut off before it began.
    pid = start(token, command, locks, cuts)
    signal.pthread_sigmask(signal.SIG_UNBLOCK, cuts)
    # Nobody reads it once tests/slot was killed.
    with contextlib.suppress(BrokenPipeError):
        os.write(tell, b'%d\n' % pid)
    code = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
    with contextlib.suppress(BrokenPipeError):
        os.write(tell, b'ended')
    if token:
        import reaper
        if left := reaper.kill_marked(reaper.RUN, token):
            names = ', '.join(f'{pid} {comm}' for pid, comm in sorted(left.items()))
            print(f'tests/slot: stopped what {" ".join(command)[:120]!r} left running: {names}', file=sys.stderr, flush=True)
    return code


def main(token, *command):
    # Before any pipe takes one of the numbers.
    locks = opened(LOCKS)
    cuts = relay.cuts()
    signal.pthread_sigmask(signal.SIG_BLOCK, cuts)
    told, tell = os.pipe()
    holder = os.fork()
    if holder == 0:
        code = 1
        try:
            os.close(told)
            code = hold(token, command, locks, tell, cuts)
        finally:
            os._exit(code if code >= 0 else 128 - code)
    close([*locks, tell])
    pid, _, ended = os.read(told, 32).partition(b'\n')
    got = []

    def heard(number, alone):
        got.append(number)
        # Once it ended, its PID may be another's.
        if alone and pid and not ended and not select.select([told], [], [], 0)[0]:
            with contextlib.suppress(ProcessLookupError):
                os.kill(int(pid), number)

    relay.relay(heard)
    code = os.waitstatus_to_exitcode(os.waitpid(holder, 0)[1])
    if got:
        signal.signal(got[0], signal.SIG_DFL)
        os.kill(os.getpid(), got[0])
    return code if code >= 0 else 128 - code


if __name__ == '__main__':
    sys.exit(main(*sys.argv[1:]))
