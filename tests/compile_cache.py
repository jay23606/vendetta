#!/usr/bin/env python3
"""A compile cache that stopped answering holds no build.

A stand-in `sccache` takes the real one's place: its server takes connections and answers them
until it is told to hang, its client waits for the answer, as sccache's does. tests/slot gives a
build the cache while its server answers, and builds without it, saying so in one line, when it
does not; so does a compile whose server goes away under it. The unit tests/slot installs
(vendetta-sccache.service) runs the server while it answers and ends it, killed, once it does
not, for systemd to start anew.

Run: python3 tests/compile_cache.py
"""

import os
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LINE = 'tests/slot: the compile cache (sccache) does not answer; building without it'

# PORT is the server's; HANG, a file: while it is there, the server answers nobody. ASKED gets a
# line per answer.
SCCACHE = f'''#!{sys.executable}
import os, socket, sys
port, hang = int(os.environ['PORT']), os.environ['HANG']
if os.environ.get('SCCACHE_START_SERVER'):
    listener = socket.create_server(('127.0.0.1', port))
    held = []
    while True:
        client, _ = listener.accept()
        if os.path.exists(hang):
            held.append(client)
            continue
        with open(os.environ['ASKED'], 'a') as asked:
            asked.write('asked\\n')
        client.sendall(b'{{"stats": 1}}')
        client.close()
if sys.argv[1] == '--start-server':
    sys.exit(2)
with socket.create_connection(('127.0.0.1', port)) as client:
    answer = client.recv(100)
print(answer.decode())
'''
SYSTEMCTL = '#!/bin/sh\nexit 0\n'


def script(path, text):
    path.write_text(text)
    path.chmod(0o755)
    return path


def until(what, ready, seconds=30):
    deadline = time.monotonic() + seconds
    while not ready():
        assert time.monotonic() < deadline, f'not in {seconds} s: {what}'
        time.sleep(0.02)


def answers(port):
    try:
        socket.create_connection(('127.0.0.1', port), timeout=1).close()
        return True
    except OSError:
        return False


def slot(env):
    """The cache tests/slot gives a build, what it said, and how long it took."""
    started = time.monotonic()
    done = subprocess.run([str(ROOT / 'tests/slot'), 'sh', '-c', 'echo "$VENDETTA_SCCACHE|$RUSTC_WRAPPER"'],
                          cwd=env['HOME'], env=env, capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, done
    cache, wrapper = done.stdout.strip().split('|')
    assert wrapper == str(ROOT / 'tests/fixtures/rustc-wrapper'), done.stdout
    return cache, done.stderr.splitlines(), time.monotonic() - started


def check_slot(env, sccache, hang):
    with subprocess.Popen([str(sccache)], env={**env, 'SCCACHE_START_SERVER': '1'}) as server:
        try:
            until('the stand-in serves', lambda: answers(int(env['PORT'])))
            cache, said, _ = slot(env)
            assert (cache, said) == (str(sccache), []), (cache, said)
            hang.touch()
            cache, said, took = slot(env)
            assert (cache, said) == ('', [LINE]), (cache, said)
            assert 4 < took < 30, took
        finally:
            server.kill()
            hang.unlink(missing_ok=True)
    print('PASS tests/slot builds with a cache that answers, without one that hangs, and says so')


def check_wrapper(env, temp):
    """A compile whose cache fails under it is rustc's own; rustc's failure is passed on once."""
    rustc = script(temp / 'rustc', '#!/bin/sh\necho "rustc $*"\n')
    for code, out, err in ((0, 'cache', ''), (1, 'cache', ''),
                           (2, f'cache\nrustc --crate-name dep',
                            'rustc-wrapper: the compile cache failed; compiling without it')):
        cache = script(temp / 'cache', f'#!/bin/sh\necho cache\nexit {code}\n')
        done = subprocess.run([str(ROOT / 'tests/fixtures/rustc-wrapper'), str(rustc), '--crate-name', 'dep'],
                              env={**env, 'VENDETTA_SCCACHE': str(cache)}, capture_output=True, text=True, timeout=30)
        assert (done.stdout.strip(), done.stderr.strip()) == (out, err), done
        assert done.returncode == (0 if code == 2 else code), done
    print('PASS a compile whose cache goes away is compiled by rustc itself')


def check_unit(env, temp, hang):
    """The unit's own command line, as systemd would run it, asking sooner than each minute."""
    tools = temp / 'tools'
    tools.mkdir()
    script(tools / 'systemctl', SYSTEMCTL)
    config = temp / 'config'
    subprocess.run([str(ROOT / 'tests/slot'), 'true'], cwd=temp, capture_output=True, timeout=60, check=True, env={
        **{name: value for name, value in env.items() if name not in ('SCCACHE_SERVER_PORT', 'VENDETTA_SLICE')},
        'PATH': f'{tools}:{env["PATH"]}', 'XDG_CONFIG_HOME': str(config), 'VENDETTA_IN_SLICE': '1'})
    unit = (config / 'systemd/user/vendetta-sccache.service').read_text().splitlines()
    assert 'Restart=on-failure' in unit, unit
    given = dict(line.split('=', 1) for line in unit if '=' in line)
    command = given['ExecStart']
    for real, sooner in (('sleep 60', 'sleep 0.1'), ('timeout 10', 'timeout 0.5')):
        assert command.count(real) == 1, command
        command = command.replace(real, sooner)
    asked = Path(env['ASKED'])
    asked.unlink(missing_ok=True)
    server = subprocess.Popen([word.replace('$$', '$') for word in shlex.split(command)], start_new_session=True,
                              env={**env, **dict(word.split('=', 1) for word in given['Environment'].split())})
    try:
        until('the unit asks a server that answers', lambda: asked.exists() and len(asked.read_text().split()) > 5)
        assert server.poll() is None, server.returncode
        hang.touch()
        assert server.wait(timeout=30) == -signal.SIGKILL, server.returncode
    finally:
        try:
            os.killpg(server.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        server.wait()
    print('PASS the unit keeps a server that answers and kills one that hangs')


def main():
    temp = Path(tempfile.mkdtemp(prefix='vt-cache-'))
    try:
        tools = temp / 'bin'
        tools.mkdir()
        sccache = script(tools / 'sccache', SCCACHE)
        with socket.create_server(('127.0.0.1', 0)) as free:
            port = free.getsockname()[1]
        hang = temp / 'hang'
        env = {**os.environ, 'PATH': f'{tools}:{os.environ["PATH"]}', 'HOME': str(temp), 'VENDETTA_SLICE': '0',
               'VENDETTA_SLOT_LOCKS': str(temp / 'locks'), 'PORT': str(port), 'SCCACHE_SERVER_PORT': str(port),
               'HANG': str(hang), 'ASKED': str(temp / 'asked')}
        for name in ('RUSTC_WRAPPER', 'VENDETTA_SCCACHE', 'VENDETTA_SLOT_HELD', 'VENDETTA_PORTABLE', 'OUT_DIR'):
            env.pop(name, None)
        check_slot(env, sccache, hang)
        check_wrapper(env, temp)
        if sys.platform.startswith('linux'):
            check_unit(env, temp, hang)
    finally:
        shutil.rmtree(temp, ignore_errors=True)
    return 0


if __name__ == '__main__':
    sys.exit(main())
