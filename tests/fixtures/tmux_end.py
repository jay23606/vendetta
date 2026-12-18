"""Ends a test's tmux server and waits for its panes' processes, before the test removes its
temporary folder: a harness (Claude, omp, OpenCode, Codex) writes its sessions and settings
there until it exits, which the server's end only starts, and a folder removed meanwhile is
refilled under the removal ("Directory not empty")."""

from pathlib import Path
import os
import subprocess

from fixtures.waiting import wait

# How long the panes' processes may take to end once hung up.
ENDS_WITHIN = 20


def _running(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    try:
        # A zombie has ended: it writes nothing more.
        return Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()[0] != 'Z'
    except (OSError, IndexError):
        return True


def kill_server(tmux, env=None):
    """Ends the server `tmux` (its command up to the subcommand, as ['tmux', '-S', SOCKET])
    addresses, then waits until every process its panes ran has ended."""
    listed = subprocess.run([*tmux, 'list-panes', '-a', '-F', '#{pane_pid}'], env=env,
                            capture_output=True, text=True, timeout=10).stdout.split()
    panes = [int(pid) for pid in listed if pid.isdigit()]
    subprocess.run([*tmux, 'kill-server'], env=env, capture_output=True, timeout=10)
    wait(lambda: not any(_running(pid) for pid in panes),
         lambda: f'tmux panes outlived their server: {panes}', timeout=ENDS_WITHIN, every=0.05)
