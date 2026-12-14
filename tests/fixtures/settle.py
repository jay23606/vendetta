"""Waits for the processes a test started in its folder to end before the folder goes:
one still writing there makes its removal fail, and names nothing."""

import os
from pathlib import Path
import time


def _inside(pid, folder):
    proc = Path(f'/proc/{pid}')
    try:
        if os.readlink(proc / 'cwd').startswith(folder):
            return True
    except OSError:
        pass
    try:
        return folder.encode() in (proc / 'environ').read_bytes()
    except OSError:
        return False


def _argv(pid):
    try:
        return Path(f'/proc/{pid}/cmdline').read_bytes().replace(b'\0', b' ').decode(errors='replace')[:200]
    except OSError:
        return '(gone)'


def processes(folder):
    """This user's processes working in `folder` or naming it in their environment, but this one."""
    folder = str(folder)
    mine = os.getpid()
    return [int(entry.name) for entry in Path('/proc').iterdir()
            if entry.name.isdigit() and int(entry.name) != mine and _inside(entry.name, folder)]


def wait(folder, timeout=20):
    """Waits until no process works in `folder`; one left past `timeout` fails, named."""
    deadline = time.monotonic() + timeout
    while (left := processes(folder)) and time.monotonic() < deadline:
        time.sleep(.1)
    assert not left, f'still running in {folder}:\n' + '\n'.join(f'  {pid}: {_argv(pid)}' for pid in left)
