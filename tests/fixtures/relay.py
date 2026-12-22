"""Passes a signal on to a command unless the command already had it.

Ctrl-C, `timeout` and killpg reach a whole process group, so the command too: sent again, a second
one would cut short the cleaning up the first began. A signal to one PID reaches nobody else."""

import os
import signal

CUTS = (signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGTERM)


def cuts():
    """The signals that end this process: not one it was started to ignore (`nohup`)."""
    return [number for number in CUTS if signal.getsignal(number) != signal.SIG_IGN]


def relay(heard):
    """From now on calls `heard(number, alone)` for each of `cuts()`: `alone` when only this process
    was sent it, not its group. A witness in the group tells: a child that ends with this process."""
    numbers = cuts()
    signal.pthread_sigmask(signal.SIG_BLOCK, numbers)
    asked, ask = os.pipe()
    answers, answer = os.pipe()
    if os.fork() == 0:
        try:
            os.close(ask)
            for number in numbers:
                signal.signal(number, lambda number, _: os.write(answer, bytes([number])))
            signal.pthread_sigmask(signal.SIG_UNBLOCK, numbers)
            # A signal sent before the question is handled, so written, before its answer.
            while os.read(asked, 1):
                os.write(answer, b'\0')
        finally:
            os._exit(0)
    os.close(asked)
    os.close(answer)

    said = set()

    def cut(number, _):
        # One at a time: another's handler would read this one's answer.
        before = signal.pthread_sigmask(signal.SIG_BLOCK, numbers)
        try:
            os.write(ask, b'?')
            while (more := os.read(answers, 64)):
                said.update(more)
                if more.endswith(b'\0'):
                    break
        except OSError:
            pass  # The witness was killed: with the group, or by who ends each process of it.
        alone = number not in said
        said.discard(number)
        heard(number, alone)
        signal.pthread_sigmask(signal.SIG_SETMASK, before)

    for number in numbers:
        signal.signal(number, cut)
    signal.pthread_sigmask(signal.SIG_UNBLOCK, numbers)
