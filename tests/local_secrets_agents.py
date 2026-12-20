#!/usr/bin/env python3
"""A plugin's own `local://` item on a worker with no coordinator stays out of the owner's agents'
reach, even with `agent_vaults = ["local://*"]` and YOLO on.

A stand-in plugin (tests/fixtures/plugin_secrets_peers.py, `owner`) saves `local://MCP/brave` as
the tools plugin saves an MCP server's token; the owner saves `local://MCP/deploy`. Checks: an
agent finds and reads the owner's item, and neither finds nor reads the plugin's, by search or by
reference; the owner's own search does not list it either; and no value reaches an agent's output.

Usage: tests/local_secrets_agents.py
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import secrets_world  # noqa: E402
from fixtures import waiting  # noqa: E402

STUB = Path(__file__).resolve().parent / 'fixtures' / 'plugin_secrets_peers.py'
FIRST, SECOND = 'pp-fixture-access-Kd83nQ1v', 'pp-fixture-renewed-Zp40mW7x'
DEPLOY = 'pp-fixture-deploy-Hs62vT0q'
TOKEN = 'local://MCP/brave'


def main():
    world = secrets_world.World('local-secrets-agents')
    code = 1
    try:
        values = world.root / 'values.json'
        values.write_text(json.dumps({'first': FIRST, 'second': SECOND}))
        results = world.root / 'results'
        results.mkdir()
        world.write_config('\n[plugins.local-secrets]\nkey = "file"\n'
                           f'\n[plugins.owner]\ncommand = {json.dumps(["python3", "-I", str(STUB), "owner", str(values), str(results)])}\n')
        world.start()
        a1 = world.agent('a1', 'alpha')

        def hidden():
            path = results / 'owner.json'
            waiting.wait(path.exists, 'the stand-in plugin never wrote its result', 90)
            owner = json.loads(path.read_text())
            assert owner['saved'] == TOKEN and owner['read_after_update'] is True, owner
            world.policy(yolo=True, agent_vaults=['local://*'])
            saved = world.owner('secret_save', {'scheme': 'local', 'vault': 'MCP', 'title': 'deploy',
                                                'fields': {'password': DEPLOY}})
            assert saved['reference'] == 'local://MCP/deploy', world.redact(saved)
            found = [entry['reference'] for entry in a1.call('secret_search', {'query': 'deploy'})['items']]
            assert found == ['local://MCP/deploy'], found
            read = a1.call('secret_reveal', {'references': ['local://MCP/deploy/password'], 'wait_ms': 300})
            assert read['values'][0]['value'] == DEPLOY, 'an agent with local://* did not read the owner\'s item'
            for query in ('brave', 'access_token', 'MCP', 'local'):
                listed = a1.call('secret_search', {'query': query})['items']
                assert all(not entry['reference'].startswith(TOKEN) for entry in listed), (query, listed)
            assert world.owner('secret_search', {'query': 'brave'})['items'] == []
            for method in ('secret_reveal', 'secret_request'):
                for reference in (TOKEN, TOKEN + '/access_token', TOKEN + '/refresh_token'):
                    refused = a1.call(method, {'references': [reference], 'wait_ms': 300}, error=True)
                    assert refused.startswith('secrets_not_found'), (method, reference, refused)
            exec_run = a1.cli('exec', '--env', f'T={TOKEN}/access_token', '--', 'sh', '-c', 'echo "$T"')
            assert exec_run['code'] != 0, 'vendetta secret exec ran with the plugin\'s token'
            for value in (FIRST, SECOND):
                assert value not in exec_run['stdout'] + exec_run['stderr'], 'an agent read the plugin\'s token'
        world.check('an agent with local://* neither finds nor reads a plugin\'s own item', hidden)
        code = world.summary()
    finally:
        world.close()
    sys.exit(code)


if __name__ == '__main__':
    main()
