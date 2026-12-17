#!/usr/bin/env python3
"""tests/fixtures/crate_cache.py shares our crates' type checks between checkouts.

Two checkouts of a two-crate project, compiled with the real rustc through
tests/fixtures/rustc-wrapper: a check the other checkout already made is copied, with its
warning and its dep-info naming this checkout's files, rustc never run; an edited file, a
changed variable the crate read, a changed crate it links, or a build with code compile again,
as does every compile with VENDETTA_CRATE_CACHE=0. Without bwrap the checks are skipped.

Run: python3 tests/crate_cache.py
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LIB = 'pub fn answer() -> u32 { let unused = 1; option_env!("CC_TEST").map_or(41, |_| 42) }\n'
APP = 'pub fn twice() -> u32 { dep::answer() * 2 }\n'


def checkout(path):
    for script in ('tests/fixtures/rustc-wrapper', 'tests/fixtures/crate_cache.py'):
        (path / script).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / script, path / script)
    (path / 'Cargo.lock').write_text('')
    (path / 'dep/src').mkdir(parents=True)
    (path / 'dep/src/lib.rs').write_text(LIB)
    (path / 'app/src').mkdir(parents=True)
    (path / 'app/src/lib.rs').write_text(APP)


def main():
    if not shutil.which('bwrap') or not shutil.which('rustc'):
        print('crate_cache: no bwrap or rustc, skipped')
        return 0
    with tempfile.TemporaryDirectory() as tmp:
        temp = Path(tmp)
        store = temp / 'store'
        a, b = temp / 'a', temp / 'b'
        for path in (a, b):
            checkout(path)
        env = {**os.environ, 'VENDETTA_FIXED_ROOT': str(temp / 'fixed'), 'VENDETTA_CRATE_CACHE_DIR': str(store)}
        env.pop('VENDETTA_SCCACHE', None)
        env.pop('CC_TEST', None)

        def compile(where, name, emit='dep-info,metadata', **more):
            out = where / 'target' / name
            out.mkdir(parents=True, exist_ok=True)
            args = ['rustc', '--crate-name', name, '--edition', '2021', '--crate-type', 'lib',
                    f'--emit={emit}', '-C', f'incremental={where}/target/incremental', '-C', 'extra-filename=-x',
                    '--out-dir', str(out), '--error-format=json', '--json=diagnostic-rendered-ansi,artifacts',
                    f'{name}/src/lib.rs']
            if name == 'app':
                args += ['--extern', f'dep={where}/target/dep/libdep-x.rmeta', '-L', f'dependency={where}/target/dep']
            done = subprocess.run([str(where / 'tests/fixtures/rustc-wrapper'), *args], cwd=where,
                                  env={**env, **more}, capture_output=True, text=True, timeout=120)
            assert done.returncode == 0, done.stderr
            return done.stderr

        def last():
            return json.loads((store / 'log.jsonl').read_text().splitlines()[-1])

        first = compile(a, 'dep')
        assert not last()['hit'] and last()['kept'], last()
        assert 'unused' in first and str(temp / 'fixed') in first, first
        assert str(a) in (a / 'target/dep/dep-x.d').read_text()
        compile(a, 'app')
        assert not last()['hit'], last()

        # The other checkout: copied, its messages and dep-info as its own compile would leave them.
        again = compile(b, 'dep')
        assert last()['hit'] and last()['cwd'] == str(b), last()
        assert again == first, (again, first)
        assert (b / 'target/dep/libdep-x.rmeta').read_bytes() == (a / 'target/dep/libdep-x.rmeta').read_bytes()
        depinfo = (b / 'target/dep/dep-x.d').read_text()
        assert str(b) in depinfo and str(a) not in depinfo and '\0' not in depinfo, depinfo
        compile(b, 'app')
        assert last()['hit'], last()

        # What the check read changed: it compiles again.
        compile(b, 'dep', CC_TEST='1')
        assert not last()['hit'], last()
        compile(b, 'app', CC_TEST='1')
        assert not last()['hit'], 'app links a different dep'
        (b / 'dep/src/lib.rs').write_text(LIB.replace('41', '40'))
        compile(b, 'dep')
        assert not last()['hit'], last()
        # Back as it was: the first compile's check again.
        (b / 'dep/src/lib.rs').write_text(LIB)
        compile(b, 'dep')
        assert last()['hit'], last()

        # Builds with code, and every compile with the cache off, are not kept.
        lines = len((store / 'log.jsonl').read_text().splitlines())
        compile(b, 'dep', emit='dep-info,metadata,link')
        compile(b, 'dep', VENDETTA_CRATE_CACHE='0')
        assert len((store / 'log.jsonl').read_text().splitlines()) == lines
    print('crate_cache: ok')
    return 0


if __name__ == '__main__':
    sys.exit(main())
