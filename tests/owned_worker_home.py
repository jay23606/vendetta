#!/usr/bin/env python3
"""An owned worker keeps VENDETTA_TEST_HARNESS_HOME: the tests' env filters leave it in, and
`owned_worker.worker` puts it back into an env that lost it, so no worker registers in the
user's harness configs. A stand-in program takes the worker's place; none starts.

Usage: tests/slot --integration python3 tests/owned_worker_home.py
"""
import os
from pathlib import Path
import re
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import owned_worker  # noqa: E402

# Any `startswith(...)` naming a 'VENDETTA prefix, however the other prefixes come first.
FILTER = re.compile(r"startswith\([^\n]*'VENDETTA'?[,)]")


def main():
    # Every env filter that strips VENDETTA* names the one variable it keeps.
    bare = []
    for path in sorted(Path(__file__).resolve().parent.glob('*.py')):
        if path.name == Path(__file__).name:
            continue
        lines = path.read_text().splitlines()
        for number, line in enumerate(lines):
            # The keep may sit on the filter's next line.
            if FILTER.search(line) and 'VENDETTA_TEST_HARNESS_HOME' not in '\n'.join(lines[number:number + 3]):
                bare.append(f'{path.name}:{number + 1}')
    assert not bare, f'an env filter strips VENDETTA_TEST_HARNESS_HOME: {bare}'

    home = os.environ['VENDETTA_TEST_HARNESS_HOME']
    with tempfile.TemporaryDirectory(prefix='vt-home-', dir='/tmp') as temporary:
        root = Path(temporary)
        seen = root / 'seen'
        stub = root / 'vendetta'
        # `notify run` records its environment's home; `notify status` says it runs.
        stub.write_text('#!/bin/sh\n'
                        'case "$*" in\n'
                        f'  *"notify run"*) echo "$VENDETTA_TEST_HARNESS_HOME" > {seen}; command -v systemd-creds > {root / "creds"}; sleep 2 ;;\n'
                        '  *"notify status"*) echo "Notification worker running" ;;\n'
                        'esac\n')
        stub.chmod(0o755)
        config = root / 'config.toml'
        config.write_text('')
        # An env a test's filter built, without the variable.
        env = {key: value for key, value in os.environ.items() if not key.startswith('VENDETTA')}
        # A direct run: no guard on the PATH it was given.
        env['PATH'] = os.pathsep.join(folder for folder in env['PATH'].split(os.pathsep)
                                      if not Path(folder).name.startswith('vt-g-'))
        env['XDG_STATE_HOME'] = str(root / 'state')
        (root / 'state').mkdir()
        with owned_worker.worker(stub, root / 'sock', config, env, root / 'log'):
            for _ in range(100):
                if seen.exists():
                    break
                time.sleep(0.05)
            assert seen.read_text().strip() == home, (seen.read_text(), home)
            # Never the real systemd-creds: the worker's own guard is first on its PATH, and
            # local-secrets is told to keep its key in a file.
            for _ in range(100):
                if (root / 'creds').exists() and (root / 'creds').read_text().strip():
                    break
                time.sleep(0.05)
            found = (root / 'creds').read_text().strip()
            assert Path(found).parent.name.startswith('vt-g-'), found
            assert 'key = "file"' in config.read_text(), config.read_text()
    print('PASS an owned worker keeps VENDETTA_TEST_HARNESS_HOME')


if __name__ == '__main__':
    main()
