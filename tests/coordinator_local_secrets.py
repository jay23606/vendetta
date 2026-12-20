#!/usr/bin/env python3
"""The coordinator's own password manager: `[plugins.local-secrets]` in coordinator.toml
serves `local://VAULT/ITEM` on a coordinator with no worker linked.

A stand-in `tools` plugin (tests/fixtures/plugin_secrets_stub.py) calls `plugin_secret_save`,
`plugin_secret_update` and `plugin_secret_read` on the coordinator's control socket. Checks: it
saves, updates and reads its own item; a `pass://` vault is refused for want of an update; the
vault file holds neither the values nor the titles, in 0600 under a 0700 folder; a restarted
coordinator, still with no worker, reads the item and refuses a second save of its title; and no
value is in the coordinator's log or state beside the sealed vault.

Usage: tests/coordinator_local_secrets.py
"""
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fixtures import build, waiting  # noqa: E402
import owned_worker  # noqa: E402

BINARY = build.BIN / 'vendetta'
STUB = Path(__file__).resolve().parent / 'fixtures' / 'plugin_secrets_stub.py'
FIRST, SECOND = 'pp-fixture-access-Kd83nQ1v', 'pp-fixture-renewed-Zp40mW7x'


def main():
    root = Path(tempfile.mkdtemp(prefix='coordinator-local-secrets-'))
    coordinator = None
    code = 1
    try:
        env = {key: value for key, value in os.environ.items()
               if (not key.startswith(('TMUX', 'VENDETTA', 'PROTON_PASS')) or key == 'VENDETTA_TEST_HARNESS_HOME') and not key.lower().endswith('_proxy')}
        env.update(XDG_STATE_HOME=str(root / 'state'), XDG_RUNTIME_DIR=str(root / 'run'),
                   XDG_CONFIG_HOME=str(root / 'config'))
        (root / 'run').mkdir(mode=0o700)
        (root / 'config/vendetta').mkdir(parents=True)
        values = root / 'values.json'
        values.write_text(json.dumps({'first': FIRST, 'second': SECOND}))
        results = root / 'results'
        results.mkdir()
        (root / 'config/vendetta/coordinator.toml').write_text(
            f'[coordinator]\nlisten = "127.0.0.1:{waiting.free_port()}"\n'
            '[plugins.local-secrets]\nkey = "file"\n'
            f'[plugins.tools]\ncommand = ["python3", "-I", "{STUB}", "{values}", "{results}"]\n')

        def start(name):
            log = open(root / f'{name}.log', 'ab')
            return subprocess.Popen([str(BINARY), 'coordinator', 'run'], env=owned_worker.guarded(env), stdout=log, stderr=log,
                                    stdin=subprocess.DEVNULL)

        def stop(process):
            process.send_signal(signal.SIGTERM)
            process.wait(timeout=30)

        def result(name):
            path = results / f'{name}.json'
            waiting.wait(path.exists, f'the stand-in plugin never wrote {name}', 90)
            return json.loads(path.read_text())

        coordinator = start('first')
        first = result('first')
        assert first['saved'] == 'local://MCP/brave', first
        assert first['read_after_update'] is True, first
        assert first['second_save'] == 'secrets_exists', first
        assert first['pass_vault'] == 'secrets_unavailable', first
        assert first['undeclared_read'] == 'secrets_not_found', first
        print('PASS  the coordinator saved, updated and read its plugin\'s item with no worker linked')

        vaults = root / 'state/vendetta-coordinator/plugins/vendetta/local-secrets/vaults'
        vault = vaults / 'MCP.vault'
        assert vault.exists(), list(vaults.parent.rglob('*'))
        assert oct(vault.stat().st_mode & 0o777) == '0o600' and oct(vaults.stat().st_mode & 0o777) == '0o700'
        sealed = vault.read_bytes()
        assert sealed[:4] == b'VLS1'
        for needle in (FIRST, SECOND, 'brave', 'access_token'):
            assert needle.encode() not in sealed, f'{needle} is readable in the vault file'
        print('PASS  the vault file is sealed, 0600 in a 0700 folder')

        stop(coordinator)
        coordinator = start('second')
        second = result('second')
        assert second['read_after_restart'] is True, second
        assert second['second_save'] == 'secrets_exists', second
        print('PASS  a restarted coordinator with no worker still reads the item and refuses a second save')

        stop(coordinator)
        coordinator = None
        for path in [*root.rglob('*')]:
            if path.is_file() and path != values and path.name != 'MCP.vault':
                data = path.read_bytes()
                for needle in (FIRST, SECOND):
                    assert needle.encode() not in data, f'{path.name} holds a value'
        print('PASS  no value is in the coordinator\'s logs or state beside the sealed vault')
        code = 0
    except Exception:
        import traceback
        traceback.print_exc()
        for log in sorted(root.glob('*.log')):
            print(f'--- {log.name}\n' + log.read_text()[-3000:])
    finally:
        if coordinator and coordinator.poll() is None:
            coordinator.kill()
            coordinator.wait()
        # The stand-in plugin outlives a killed coordinator: end each process whose command line names
        # this test's own folder (its values file), and only those.
        for entry in Path('/proc').iterdir():
            if entry.name.isdigit() and int(entry.name) != os.getpid():
                try:
                    words = (entry / 'cmdline').read_bytes().split(b'\0')
                    if str(root).encode() in b' '.join(words) and str(STUB).encode() in b' '.join(words):
                        os.kill(int(entry.name), signal.SIGKILL)
                except OSError:
                    pass
        shutil.rmtree(root, ignore_errors=True)
    sys.exit(code)


if __name__ == '__main__':
    main()
