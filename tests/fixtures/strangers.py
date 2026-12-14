"""Agents a test's worker lists that the test did not start, described once
each on stderr: where they came from, for a run that only shows a stray key."""

from pathlib import Path
import sys

_told = set()


def _describe(pid):
    lines = []
    while pid > 1 and len(lines) < 6:
        folder = Path(f'/proc/{pid}')
        try:
            argv = (folder / 'cmdline').read_bytes().split(b'\0')
            parent = int((folder / 'stat').read_text().rsplit(')', 1)[1].split()[1])
        except (OSError, IndexError, ValueError):
            lines.append(f'{pid}: gone')
            break
        try:
            environment = dict(entry.split(b'=', 1) for entry in (folder / 'environ').read_bytes().split(b'\0')
                               if b'=' in entry)
            keys = {key.decode(): environment.get(key.encode(), b'').decode(errors='replace')
                    for key in ('HOME', 'XDG_STATE_HOME', 'VENDETTA_INTERNAL')}
        except OSError as error:
            keys = repr(error)
        lines.append(f'{pid}: {b" ".join(argv[:4]).decode(errors="replace")[:160]} {keys}')
        pid = parent
    return '\n  '.join(lines)


def mine(agents, keep):
    """`agents` that `keep` takes; any other is described once."""
    kept = []
    for agent in agents:
        if keep(agent):
            kept.append(agent)
        elif agent.get('pid') and agent['pid'] not in _told:
            _told.add(agent['pid'])
            print(f'a stranger listed: {agent.get("provider")} {agent.get("process_key")}\n  '
                  f'{_describe(agent["pid"])}', file=sys.stderr)
    return kept
