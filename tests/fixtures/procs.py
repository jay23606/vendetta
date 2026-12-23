"""This user's processes where there is no /proc (macOS), from `ps`: the reaper and own_folders read
/proc on Linux and this elsewhere. VENDETTA_PORTABLE=1 takes this path on Linux too, to test it.

`ps` prints a process's arguments and then its environment as one line split at spaces, so a word
with a space in it is cut in two. What the callers look for has none: a `NAME=TOKEN` mark, the
`XDG_*` folders, a tmux `-S` socket under /tmp."""

import os
import subprocess
import sys

PROCFS = os.environ.get('VENDETTA_PORTABLE') != '1' and os.path.isdir('/proc/self')


def listed(environ=False):
    """(pid, words) of each process of this user but this one: its arguments, then with `environ`
    its environment's `NAME=VALUE` words."""
    if environ:
        # BSD ps (macOS) appends the environment with -E, procps with the `e` modifier.
        flags, modifier = (['-E'], []) if sys.platform == 'darwin' else ([], ['e'])
    else:
        flags, modifier = [], []
    done = subprocess.run(['ps', '-A', '-ww', *flags, '-o', 'pid=,uid=,args=', *modifier],
                          capture_output=True, text=True, errors='surrogateescape', check=False)
    me, uid = os.getpid(), str(os.getuid())
    for line in done.stdout.splitlines():
        fields = line.split(None, 2)
        if len(fields) < 3 or not fields[0].isdigit() or fields[1] != uid or int(fields[0]) == me:
            continue
        yield int(fields[0]), fields[2].split(' ')


def environment(words):
    """The `NAME=VALUE` words as a dict; the environment, printed after the arguments, wins."""
    return dict(word.split('=', 1) for word in words[1:] if '=' in word and not word.startswith('='))


def comm(words):
    return os.path.basename(words[0]) if words else '?'


def stat(pid):
    """The state, flags and number of threads /proc has of a process; None once it is gone."""
    try:
        # A name is cut at 15 bytes, which may be in the middle of a letter.
        with open(f'/proc/{pid}/stat', errors='replace') as file:
            fields = file.read().rpartition(')')[2].split()
    except OSError:
        return None
    return (fields[0], int(fields[6]), int(fields[17])) if len(fields) > 17 else None


def environ(pid):
    """The environment /proc has of a process, as bytes: empty once all its threads are ending. That of
    its first thread is gone when that has ended, though others still run."""
    def read(path):
        try:
            with open(f'{path}/environ', 'rb') as file:
                return file.read()
        except ProcessLookupError:
            return b''
    path = f'/proc/{pid}'
    return read(path) or next(filter(None, (read(f'{path}/task/{thread}') for thread in os.listdir(f'{path}/task'))), b'')


def alive(pid):
    """Whether it still has what it held, its open files and ports: not one that has ended and waits for
    its parent to take note."""
    if PROCFS:
        found = stat(pid)
        return found is not None and (found[0] not in 'ZX' or found[2] > 1)
    state = subprocess.run(['ps', '-o', 'stat=', '-p', str(pid)], capture_output=True, text=True, check=False).stdout.strip()
    return bool(state) and state[0] not in 'ZX'


def ending():
    """This user's processes in the middle of ending: their environment, and any mark in it, is gone
    already, their open files and ports may not be."""
    if not PROCFS:
        # BSD's `E`; procps shows none.
        done = subprocess.run(['ps', '-A', '-o', 'pid=,uid=,stat='], capture_output=True, text=True, check=False)
        rows = (line.split() for line in done.stdout.splitlines())
        return [int(row[0]) for row in rows if len(row) == 3 and row[1] == str(os.getuid()) and 'E' in row[2]]
    found = []
    for name in filter(str.isdigit, os.listdir('/proc')):
        try:
            # 4 is the kernel's PF_EXITING.
            if (os.stat(f'/proc/{name}').st_uid == os.getuid() and (seen := stat(name)) and seen[1] & 4
                    and alive(name) and not environ(name)):
                found.append(int(name))
        except OSError:
            pass
    return found
