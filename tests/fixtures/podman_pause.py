"""Rootless Podman's pause process for a runtime folder of a test's own.

Podman run with an `XDG_RUNTIME_DIR` of its own starts a pause process (`catatonit -P`, in a
`podman-pause-*.scope`) and names it in `libpod/tmp/pause.pid` there. Removing the folder leaves the
process running for good, so a test that gives Podman, or the product that runs it, such a folder
stops what it finds there before it removes it."""

import os
from pathlib import Path
import signal

from fixtures import waiting


def found(*runtime_dirs):
    """The pause processes `runtime_dirs` name, still running: this user's `catatonit` only."""
    pids = []
    for folder in runtime_dirs:
        try:
            pid = int((Path(folder) / 'libpod/tmp/pause.pid').read_text().strip())
            process = Path(f'/proc/{pid}')
            if process.stat().st_uid == os.getuid() and (process / 'comm').read_text().strip() == 'catatonit':
                pids.append(pid)
        except (OSError, ValueError):
            continue
    return pids


def stop(pids, timeout=10):
    """Ends `pids`, as `found` named them; fails when one outlives `timeout`."""
    for pid in pids:
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass

    def running():
        return [pid for pid in pids if Path(f'/proc/{pid}').exists()]
    waiting.wait(lambda: not running(), lambda: f'pause processes outlived SIGTERM: {running()}',
                 timeout=timeout, every=0.05)


def stop_in(*runtime_dirs):
    """Ends the pause processes `runtime_dirs` name."""
    stop(found(*runtime_dirs))
