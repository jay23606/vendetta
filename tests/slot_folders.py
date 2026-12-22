#!/usr/bin/env python3
"""tests/slot --integration gives each check folders of its own and fails one whose workers
leave sockets or locks in the real runtime folder's vendetta/.

A stand-in real runtime folder, with a stand-in desktop socket, takes the place of the
user's: a check under tests/slot sees its own state, config, data, and runtime folders, the
desktop socket linked into its runtime folder and Vendetta's own entries not; what it writes
under vendetta/ there goes with its folders. With --real-dirs it sees the real folders, and a
lock it leaves in vendetta/control, named after its state folder, fails it; one another worker
leaves meanwhile does not. A check whose process uses a state folder too long for native
bridges' sockets fails. A Deploy round's build (VENDETTA_DEPLOY_ROUND=1) takes no shared build slot.
A check that adds its own providers' gitconfig to the user's global git
config fails; one that leaves it alone passes. A command holds its locks while it runs, and a
process it leaves behind holds none of them. All of it again on the paths for hosts without
/proc and util-linux (macOS), forced (tests/portable_tools.py).

Run: python3 tests/slot_folders.py
"""

import fcntl
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests/fixtures'))
from own_folders import MAX_STATE, state_hash  # noqa: E402
sys.path.insert(0, str(ROOT / 'tests'))
from portable_tools import stub_path  # noqa: E402

# The environment of the run: the portable pass adds its own.
EXTRA = {}

CHECK = r'''
import json, os, sys, time
from pathlib import Path
sys.path.insert(0, sys.argv[2])
from own_folders import state_hash
seen = {name: os.environ.get(name) for name in
        ("XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR")}
runtime = Path(seen["XDG_RUNTIME_DIR"])
seen["entries"] = sorted(os.listdir(runtime))
seen["desktop"] = (runtime / "wayland-9").exists()
control = runtime / "vendetta/control"
control.mkdir(parents=True, exist_ok=True)
(control / f"{state_hash(seen['XDG_STATE_HOME'])}.lock").write_text("")
(control / sys.argv[1]).write_text("")
# Running long enough for the wrapper to see it, as a worker would.
time.sleep(0.5)
print(json.dumps(seen))
'''


def slot(real, locks, state, *flags):
    env = {**os.environ, 'XDG_RUNTIME_DIR': str(real), 'XDG_STATE_HOME': str(state),
           'VENDETTA_SLOT_LOCKS': str(locks), 'VENDETTA_SLICE': '0', 'VENDETTA_MAX_CPU_PRESSURE': '101',
           'VENDETTA_TEST_OWN_FOLDERS_MS': '50', **EXTRA}
    env.pop('VENDETTA_SLOT', None)
    # The other worker's lock: no state folder of the check's is named so.
    return subprocess.run([str(ROOT / 'tests/slot'), '--integration', *flags, sys.executable, '-c', CHECK,
                           'ffffffffffffffff.lock', str(ROOT / 'tests/fixtures')],
                          env=env, capture_output=True, text=True, timeout=120)


# A `vendetta` of the check's (a copy of `sleep` so named) with a state folder of `sys.argv[1]` bytes.
LONG = r'''
import os, shutil, subprocess, sys, tempfile
state = "/tmp/" + "s" * (int(sys.argv[1]) - 5)
with tempfile.TemporaryDirectory() as directory:
    core = os.path.join(directory, "vendetta")
    shutil.copy(shutil.which("sleep"), core)
    subprocess.run([core, "0.5"], env={**os.environ, "XDG_STATE_HOME": state}, check=True)
'''


def state_of(real, locks, length):
    env = {**os.environ, 'XDG_RUNTIME_DIR': str(real), 'VENDETTA_SLOT_LOCKS': str(locks), 'VENDETTA_SLICE': '0',
           'VENDETTA_MAX_CPU_PRESSURE': '101', 'VENDETTA_TEST_OWN_FOLDERS_MS': '50', **EXTRA}
    env.pop('VENDETTA_SLOT', None)
    return subprocess.run([str(ROOT / 'tests/slot'), '--integration', sys.executable, '-c', LONG, str(length)],
                          env=env, capture_output=True, text=True, timeout=120)


# Adds `[include] path = <the check's state>/vendetta/providers/gitconfig` to the global git config,
# as a worker of the check's would, unless told `keep`.
GIT = r'''
import os, sys
if sys.argv[1] != "keep":
    with open(os.environ["GIT_CONFIG_GLOBAL"], "a") as config:
        config.write(f"[include]\n\tpath = {os.environ['XDG_STATE_HOME']}/vendetta/providers/gitconfig\n")
'''


def git_config(real, locks, state, config, mode):
    env = {**os.environ, 'XDG_RUNTIME_DIR': str(real), 'XDG_STATE_HOME': str(state), 'GIT_CONFIG_GLOBAL': str(config),
           'VENDETTA_SLOT_LOCKS': str(locks), 'VENDETTA_SLICE': '0', 'VENDETTA_MAX_CPU_PRESSURE': '101',
           'VENDETTA_TEST_OWN_FOLDERS_MS': '50', **EXTRA}
    env.pop('VENDETTA_SLOT', None)
    return subprocess.run([str(ROOT / 'tests/slot'), '--integration', sys.executable, '-c', GIT, mode],
                          env=env, capture_output=True, text=True, timeout=120)


# Names the locks held while it runs, then ends and leaves a process behind, its PID the last line.
LEAVES = r'''
for lock in "$VENDETTA_SLOT_LOCKS"/*; do flock -n "$lock" true || echo "${lock##*/}"; done
sleep 60 </dev/null >/dev/null 2>&1 &  # sleep-ok: the process left behind; the test ends it
echo $!
'''

# tests/slot's flags, what marks the command as that kind of check, and the locks it takes.
KINDS = [
    ([], '', {'slot1'}),
    (['--gate'], '', {'gate1'}),
    (['--integration'], '', {'integration', 'integration-slot1'}),
    (['--integration', '--exclusive'], '', {'integration', 'integration-gate'}),
    (['--integration', '--exclusive=desk'], '', {'integration', 'integration-slot1', 'resource-desk'}),
    (['--integration'], '# bun run e2e', {'web'}),
    (['--integration'], '# isim', {'ios', 'ios-checkout', 'ios-slot1'}),
]


def leaves(directory, number):
    """A process a finished command left running holds none of the locks the command ran under."""
    flags, mark, taken = KINDS[number]
    locks = directory / f'left-{number}'
    env = {**os.environ, 'VENDETTA_SLICE': '0', 'VENDETTA_MAX_CPU_PRESSURE': '101', **EXTRA,
           'VENDETTA_SLOT_LOCKS': str(locks)}
    env.pop('VENDETTA_SLOT_HELD', None)
    done = subprocess.run([str(ROOT / 'tests/slot'), *flags, 'sh', '-c', LEAVES + mark],
                          cwd=directory, env=env, capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, (flags, mark, done.stdout, done.stderr)
    *during, pid = done.stdout.split()
    try:
        os.kill(int(pid), 0)
        assert {re.sub('^(ios-checkout)-.*', r'\1', name) for name in during} == taken, (flags, mark, during)
        for lock in locks.iterdir():
            with open(lock) as file:
                try:
                    fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    raise AssertionError(f'a process left behind holds {lock.name} ({flags} {mark})') from None
    finally:
        os.kill(int(pid), signal.SIGKILL)


def main():
    if sys.argv[1:] == ['--portable']:
        with tempfile.TemporaryDirectory(prefix='vt-path-') as directory:
            EXTRA.update(PATH=stub_path(Path(directory) / 'bin'), VENDETTA_PORTABLE='1', VENDETTA_MAX_LOAD='100000')
            checks()
        return
    # Both passes at once: each has a runtime folder and locks of its own.
    portable = subprocess.Popen([sys.executable, __file__, '--portable'], stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True) if sys.platform == 'linux' else None
    try:
        checks()
    finally:
        if portable:
            said, _ = portable.communicate()
            print(f'-- without /proc, flock or systemd\n{said}', end='')
    assert not portable or portable.returncode == 0, 'the pass without /proc, flock or systemd failed'


def checks():
    with tempfile.TemporaryDirectory(prefix='vt-real-') as directory:
        real = Path(directory) / 'runtime'
        locks = Path(directory) / 'locks'
        (real / 'vendetta/control').mkdir(parents=True)
        (real / 'vendetta/control/owner.sock').write_text('')
        desktop = socket.socket(socket.AF_UNIX)
        desktop.bind(str(real / 'wayland-9'))

        state = Path(directory) / 'state'
        done = slot(real, locks, state)
        assert done.returncode == 0, done.stderr
        seen = json.loads(done.stdout.splitlines()[-1])
        for name in ('XDG_STATE_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_RUNTIME_DIR'):
            assert seen[name] and seen[name] != os.environ.get(name) and Path(seen[name]) != real, (name, seen)
            assert not Path(seen[name]).exists(), f'{name} outlived its check: {seen[name]}'
        assert seen['desktop'] and 'wayland-9' in seen['entries'], seen
        assert not any(entry.startswith('vendetta-') for entry in seen['entries']), seen
        assert sorted(os.listdir(real / 'vendetta/control')) == ['owner.sock'], os.listdir(real / 'vendetta/control')
        print('PASS a check gets its own folders, the desktop linked, nothing left in the real runtime folder')

        # A Python check named for an end-to-end run is still an integration test with its
        # own folders and harness home, never a web check's lock without them.
        env = {**os.environ, 'XDG_RUNTIME_DIR': str(real), 'XDG_STATE_HOME': str(state),
               'VENDETTA_SLOT_LOCKS': str(locks), 'VENDETTA_SLICE': '0', 'VENDETTA_MAX_CPU_PRESSURE': '101',
               'VENDETTA_TEST_OWN_FOLDERS_MS': '50', **EXTRA}
        env.pop('VENDETTA_SLOT', None)
        env.pop('VENDETTA_TEST_HARNESS_HOME', None)
        tmp = Path(directory) / 'work'
        tmp.mkdir()
        script = tmp / 'x_e2e.py'
        script.write_text(f'#!{sys.executable}\nimport os; print(os.environ["XDG_RUNTIME_DIR"]); print(os.environ.get("VENDETTA_TEST_HARNESS_HOME") or "")\n')
        script.chmod(0o755)
        pytest_bin = tmp / 'bin/pytest'
        pytest_bin.parent.mkdir(exist_ok=True)
        pytest_bin.write_text('#!/bin/sh\necho "$XDG_RUNTIME_DIR"\n')
        pytest_bin.chmod(0o755)
        stamp = 'python3 -c "import time; print(time.time())" > /dev/null'
        def named_e2e(argv):
            if argv[0] == 'python' and not shutil.which('python'):
                argv = ['/usr/bin/env', sys.executable, *argv[1:]]
            named = subprocess.run([str(ROOT / 'tests/slot'), '--integration', *argv],
                                   env=env, capture_output=True, text=True, timeout=120)
            assert named.returncode == 0, (argv, named.stdout, named.stderr)
            assert named.stdout.strip() not in ('', str(real)), (argv, named.stdout, named.stderr)
            if argv[-1] == str(script) and argv[0] == sys.executable:
                assert len(named.stdout.split()) == 2, ('no harness home', argv, named.stdout, named.stderr)

        with ThreadPoolExecutor() as pool:
            list(pool.map(named_e2e, ([sys.executable, str(script)], [str(script)], ['python', str(script)],
                     [str(pytest_bin), 'tests/x_e2e_test.py'],
                     ['bash', '-c', f'date +%s.%N > /dev/null; {sys.executable} {script}'],
                     ['bash', '-c', f'{stamp}; {sys.executable} {script}'])))
        print('PASS a Python check named e2e gets its own folders, however it is run, behind run.py\'s stamp too')

        # A web check stays a web check behind macOS's stamp, which runs python3: its lock gives
        # it its own ports.
        web = {**env}
        for port in ('E2E_MOCK_PORT', 'E2E_WEB_PORT', 'E2E_WEBKIT_PORT'):
            web.pop(port, None)
        ported = subprocess.run([str(ROOT / 'tests/slot'), '--integration', 'bash', '-c',
                                 f'{stamp}; echo "$E2E_WEB_PORT" # bun run e2e'],
                                env=web, cwd=tmp, capture_output=True, text=True, timeout=120)
        assert ported.returncode == 0 and ported.stdout.strip().isdigit(), (ported.stdout, ported.stderr)
        print("PASS a web e2e check behind run.py's macOS stamp takes the web lock and its ports")

        done = slot(real, locks, state, '--real-dirs')
        seen = json.loads(done.stdout.splitlines()[-1])
        assert seen['XDG_RUNTIME_DIR'] == str(real) and seen['XDG_STATE_HOME'] == str(state), seen
        assert done.returncode != 0, done
        own = real / 'vendetta/control' / f'{state_hash(str(state))}.lock'
        listed = done.stderr.split('left 1 files in the real runtime folder:', 1)
        assert len(listed) == 2 and listed[1].split() == [str(own)], done.stderr
        print('PASS --real-dirs keeps the real folders; a lock named after its state fails it, another worker\'s not')

        done = state_of(real, locks, MAX_STATE)
        assert done.returncode == 0, done.stderr
        done = state_of(real, locks, MAX_STATE + 1)
        assert done.returncode != 0 and f'({MAX_STATE + 1} bytes)' in done.stderr, done
        print(f'PASS a check whose worker\'s state folder is past {MAX_STATE} bytes fails')

        config = Path(directory) / 'global.gitconfig'
        real_include = f'[include]\n\tpath = {state}/vendetta/providers/gitconfig\n'
        config.write_text(f'[user]\n\tname = Test\n{real_include}')
        done = git_config(real, locks, state, config, 'keep')
        assert done.returncode == 0, done.stderr
        done = git_config(real, locks, state, config, 'add')
        assert done.returncode != 0 and 'changed the user\'s global git config' in done.stderr, done
        assert '/vendetta/providers/gitconfig' in done.stderr.split('global git config:', 1)[1], done.stderr
        print('PASS a check that adds its own providers\' gitconfig to the global git config fails')

        # A build slot's command that runs tests/slot again (tests/config_docs.py --write's
        # cargo test) runs in place: with the one slot held, waiting for another never ends.
        env = {**os.environ, **EXTRA, 'XDG_RUNTIME_DIR': str(real), 'VENDETTA_SLOT_LOCKS': str(locks),
               'VENDETTA_SLICE': '0', 'VENDETTA_SLOTS': '1'}
        env.pop('VENDETTA_SLOT_HELD', None)
        done = subprocess.run([str(ROOT / 'tests/slot'), str(ROOT / 'tests/slot'), 'sh', '-c', 'echo nested'],
                              env=env, capture_output=True, text=True, timeout=60)
        assert done.returncode == 0 and done.stdout.strip() == 'nested', done
        print('PASS a command inside a build slot that asks for one again runs in place')

        # A Deploy round's build waits for no shared slot: here another checkout holds the only one.
        holder = subprocess.Popen(['flock', str(locks / 'slot1'), 'sh', '-c', 'echo held; exec sleep 30'],  # sleep-ok: holds the slot
                                  stdout=subprocess.PIPE, text=True, start_new_session=True)
        try:
            assert holder.stdout.readline().strip() == 'held'
            done = subprocess.run([str(ROOT / 'tests/slot'), 'sh', '-c', 'echo round ${VENDETTA_DEPLOY_ROUND:-unset}'],
                                  env={**env, 'VENDETTA_DEPLOY_ROUND': '1'}, capture_output=True, text=True, timeout=20)
            # The mark stays with the round's own call: a check's own tests/slot calls take slots as ever.
            assert done.returncode == 0 and done.stdout.strip() == 'round unset', done
        finally:
            os.killpg(holder.pid, signal.SIGKILL)
            holder.wait()
        print('PASS a Deploy round\'s build takes no shared slot: it runs while another holds the only one')

        # Side by side: each has lock files of its own.
        with ThreadPoolExecutor() as pool:
            list(pool.map(lambda number: leaves(Path(directory), number), range(len(KINDS))))
        print('PASS a command holds its locks while it runs; a process it leaves behind holds none')
        desktop.close()


if __name__ == '__main__':
    main()
