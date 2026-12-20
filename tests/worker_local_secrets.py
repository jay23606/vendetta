#!/usr/bin/env python3
"""Plugin secrets on a worker with no coordinator: `[plugins.local-secrets]` in config.toml serves
`local://VAULT/ITEM`, and a supervised plugin saves, updates and reads its own item through
`plugin_secret_*` on the worker's control socket (tests/fixtures/plugin_secrets_peers.py).

Checks: the `owner` plugin saves, updates and reads its item and a second save of the title is
refused; a `peer` plugin is refused its update, reads nothing of the item, cannot save over its
title, keeps an item of its own, and still cannot update the owner's after that; the vault file is
sealed; and no value is in the worker's log or state beside the sealed vault.

Usage: tests/worker_local_secrets.py
"""
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import owned_worker  # noqa: E402
from fixtures import build, waiting  # noqa: E402

BINARY = build.BIN / 'vendetta'
STUB = Path(__file__).resolve().parent / 'fixtures' / 'plugin_secrets_peers.py'
FIRST, SECOND = 'pp-fixture-access-Kd83nQ1v', 'pp-fixture-renewed-Zp40mW7x'


def main():
    root = Path(tempfile.mkdtemp(prefix='wls-'))
    code = 1
    try:
        env = {key: value for key, value in os.environ.items()
               if (not key.startswith(('TMUX', 'VENDETTA', 'PROTON_PASS')) or key in ('VENDETTA_TEST_HARNESS_HOME', 'VENDETTA_OWN_FOLDERS')) and key != 'DBUS_SESSION_BUS_ADDRESS'
               and not key.lower().endswith('_proxy')}
        for folder in ('state', 'run', 'config'):
            (root / folder).mkdir(mode=0o700)
        env.update(XDG_STATE_HOME=str(root / 'state'), XDG_RUNTIME_DIR=str(root / 'run'),
                   XDG_CONFIG_HOME=str(root / 'config'))
        values = root / 'values.json'
        values.write_text(json.dumps({'first': FIRST, 'second': SECOND}))
        results = root / 'results'
        results.mkdir()
        config = root / 'config.toml'
        plugins = ''.join(f'\n[plugins.{name}]\ncommand = ["python3", "-I", "{STUB}", "{name}", "{values}", "{results}"]\n'
                          for name in ('owner', 'peer'))
        config.write_text('[plugins.local-secrets]\nkey = "file"\n' + plugins)
        log = root / 'worker.log'
        try:
            with owned_worker.worker(BINARY, root / 'tmux.sock', config, env, log):
                def result(name):
                    path = results / f'{name}.json'
                    waiting.wait(path.exists, f'the {name} plugin never wrote its result', 90)
                    return json.loads(path.read_text())

                owner = result('owner')
                assert owner == {'saved': 'local://MCP/brave', 'update': None, 'read_after_update': True,
                                 'second_save': 'secrets_exists'}, owner
                print('PASS  a plugin on a worker with no coordinator saved, updated and read its item')
                peer = result('peer')
                assert peer['update'] == 'secrets_not_found', peer
                assert peer['read'] == 'secrets_not_found', peer
                assert peer['save_same_title'] == 'secrets_exists', peer
                assert peer['own_save'] == 'local://MCP/mine' and peer['own_read'] is True, peer
                assert peer['peer_reads_owner_after_own'] == 'secrets_not_found', peer
                print('PASS  another plugin never sees the item: no update, no read, no save over it')
        except Exception:
            print(log.read_text(errors='replace')[-3000:] if log.exists() else 'no worker log')
            raise
        vault = next((root / 'state').rglob('MCP.vault'), None)
        assert vault is not None, list((root / 'state').rglob('*'))
        assert oct(vault.stat().st_mode & 0o777) == '0o600' and oct(vault.parent.stat().st_mode & 0o777) == '0o700'
        sealed = vault.read_bytes()
        assert sealed[:4] == b'VLS1'
        for needle in (FIRST, SECOND, 'brave', 'access_token'):
            assert needle.encode() not in sealed, f'{needle} is readable in the vault file'
        for path in root.rglob('*'):
            if path.is_file() and path != values and path != vault and not path.is_socket():
                data = path.read_bytes()
                for needle in (FIRST, SECOND):
                    assert needle.encode() not in data, f'{path.name} holds a value'
        print('PASS  the vault is sealed, and no value is in the worker\'s log or state beside it')
        code = 0
    except Exception:
        import traceback
        traceback.print_exc()
    finally:
        shutil.rmtree(root, ignore_errors=True)
    sys.exit(code)


if __name__ == '__main__':
    main()
