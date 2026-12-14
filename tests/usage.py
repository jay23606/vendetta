#!/usr/bin/env python3
"""The usage plugin end to end under an owned Vendetta worker.

An owned worker on an owned tmux server supervises the real `vendetta-usage`
plugin with `[plugins.usage]`. Isolated `XDG_STATE_HOME` holds an
`omp-limits.json` with one live and one expired window; `CLAUDE_CONFIG_DIR`
holds a synthetic `.claude.json` containing canary secrets (`emailAddress` and
an OAuth token) alongside cached 5-hour/weekly utilization. Checks:
- `ui_contributions` publishes the `usage` nav entry (`Usage`, letter badge)
- `ui_open` / `ui_page` returns the Usage page with Claude & omp meters and
  omits expired windows
- No canary email, token, or secret ever reaches `ui_page` or the worker log
- `ui_call` on `refresh` acknowledges and picks up updated `omp-limits.json`
"""
import contextlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import owned_worker  # noqa: E402
from fixtures import build  # noqa: E402
from fixtures.waiting import wait  # noqa: E402

BINARY = build.BIN / 'vendetta'
PLUGIN = build.BIN / 'vendetta-usage'
CANARY_EMAIL = 'canary-usage-secret@example.invalid'
CANARY_TOKEN = 'sk-ant-CANARY-USAGE-TOKEN-999'


def write_omp_limits(stateroot: Path, now_ms: int, five_hour_used: float, claude_reset_5h_ms: int):
    state_dir = stateroot / 'vendetta'
    state_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    path = state_dir / 'omp-limits.json'
    path.write_text(json.dumps({
        'anthropic': {
            'plan': 'max',
            'as_of_ms': now_ms - 5_000,
            'limits': [
                {
                    'window_minutes': 300,
                    'used_percent': 41.0,
                    'resets_at_ms': claude_reset_5h_ms,
                },
            ],
        },
        'zai': {
            'plan': 'pro',
            'as_of_ms': now_ms - 10_000,
            'limits': [
                {
                    'window_minutes': 300,
                    'used_percent': five_hour_used,
                    'resets_at_ms': now_ms + 3_600_000,
                },
                {
                    'window_minutes': 10080,
                    'used_percent': 99.0,
                    'resets_at_ms': now_ms - 60_000,
                },
            ],
        },
    }))
    path.chmod(0o600)


def write_claude_cache(claude_dir: Path, now_ms: int, reset_5h_ms: int):
    claude_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    reset_5h = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(reset_5h_ms / 1000))
    reset_7d = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime((now_ms + 259_200_000) / 1000))
    path = claude_dir / '.claude.json'
    path.write_text(json.dumps({
        'oauthAccount': {
            'accountUuid': 'acct-test-usage-1',
            'emailAddress': CANARY_EMAIL,
            'oauthToken': CANARY_TOKEN,
            'organizationType': 'claude_max',
            'organizationRateLimitTier': 'default_claude_max_20x',
        },
        'cachedUsageUtilization': {
            'accountUuid': 'acct-test-usage-1',
            'fetchedAtMs': now_ms - 15_000,
            'utilization': {
                'five_hour': {'utilization': 39.0, 'resets_at': reset_5h},
                'seven_day': {'utilization': 61.0, 'resets_at': reset_7d},
            },
        },
    }))
    path.chmod(0o600)


def page(control):
    try:
        return control.call('ui_page', {'plugin': 'usage', 'page': 'usage'})
    except AssertionError:
        return None


def main():
    for binary in (BINARY, PLUGIN):
        assert binary.exists(), f'Build first: {build.BUILD} ({binary.name})'

    root = Path(tempfile.mkdtemp(prefix='vt-usage-'))
    tmux_socket = str(root / 'tmux.sock')
    stateroot = root / 'state'
    stateroot.mkdir(mode=0o700)
    runtime = root / 'run'
    runtime.mkdir(mode=0o700)
    claude_dir = root / 'claude-config'
    now_ms = int(time.time() * 1000)
    reset_5h_ms = ((now_ms + 7_200_000) // 1000) * 1000
    write_omp_limits(stateroot, now_ms, 37.5, reset_5h_ms)
    write_claude_cache(claude_dir, now_ms, reset_5h_ms)

    config = root / 'config.toml'
    config.write_text(owned_worker.tmux_table(tmux_socket) + '\n[plugins.usage]\n')

    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(('CLAUDE', 'ANTHROPIC', 'TMUX', 'GIT_'))
    }
    env.update(
        XDG_STATE_HOME=str(stateroot),
        XDG_RUNTIME_DIR=str(runtime),
        VENDETTA_CONFIG=str(config),
        CLAUDE_CONFIG_DIR=str(claude_dir),
    )

    log = root / 'worker.log'
    subprocess.run(
        ['tmux', '-f', '/dev/null', '-S', tmux_socket, 'new-session', '-d', '-s', 'usage-test',
         '-x', '120', '-y', '40', '-c', str(root)],
        env=env,
        check=True,
    )
    try:
        with contextlib.ExitStack() as stack:
            stack.enter_context(owned_worker.worker(BINARY, tmux_socket, config, env, log))
            control = owned_worker.Control(env, 'usage-test')
            stack.callback(control.close)

            nav = wait(
                lambda: next(
                    (c for c in control.call('ui_contributions', {}).get('contributions', [])
                     if c.get('plugin') == 'usage' and c.get('id') == 'usage'),
                    None,
                ),
                lambda: f'No usage nav contribution: {control.call("ui_contributions", {})}\n{log.read_text()[-2000:]}',
                timeout=30,
            )
            assert nav.get('slot') == 'nav', nav
            assert nav.get('label') == 'Usage', nav
            print('PASS usage plugin published nav contribution')

            shown = wait(
                lambda: (p := page(control)) and 'card:omp:zai' in p.get('nodes', {}) and p,
                lambda: f'Usage page did not populate card:omp:zai: {page(control)}\n{log.read_text()[-2000:]}',
                timeout=30,
            )
            serialized = json.dumps(shown)
            assert CANARY_EMAIL not in serialized, 'canary email leaked onto Usage page'
            assert CANARY_TOKEN not in serialized, 'canary token leaked onto Usage page'

            nodes = shown['nodes']
            assert 'card:claude:own:owner:1' in nodes, nodes.keys()
            assert 'card:omp:anthropic' not in nodes, f'omp anthropic must merge into Claude login card: {nodes.keys()}'
            owner_card = nodes['card:claude:own:owner:1']
            assert owner_card['title'] == 'Claude · Owner · Max 20x', owner_card
            owner_texts = ' '.join(
                json.dumps(nodes[k])
                for k in owner_card['children']
            )
            assert 'Claude Code, omp' in owner_texts, owner_texts
            assert '41%' in owner_texts, owner_texts
            assert '39%' not in owner_texts, f'stale 5-hour reading should be replaced by fresher omp reading: {owner_texts}'

            omp_texts = ' '.join(
                json.dumps(nodes[k])
                for k in nodes
                if k == 'card:omp:zai' or k.startswith('m:omp:')
            )
            assert '38%' in omp_texts, omp_texts
            assert '99%' not in omp_texts, f'expired omp window stayed visible: {omp_texts}'
            print('PASS Usage page merges omp + Claude Code per login and drops expired windows')

            write_omp_limits(stateroot, int(time.time() * 1000), 52.0, reset_5h_ms)
            reply = control.call('ui_call', {'plugin': 'usage', 'page': 'usage', 'node': 'refresh'})
            assert reply.get('notice') == 'Refreshing', reply

            refreshed = wait(
                lambda: (p := page(control))
                and '52%' in json.dumps(p.get('nodes', {}).get('m:omp:0:0', {}))
                and p,
                lambda: f'Refresh did not update omp meter: {page(control)}',
                timeout=20,
            )
            assert CANARY_EMAIL not in json.dumps(refreshed)
            assert CANARY_TOKEN not in json.dumps(refreshed)
            assert CANARY_EMAIL not in log.read_text(), 'canary email leaked to worker log'
            assert CANARY_TOKEN not in log.read_text(), 'canary token leaked to worker log'
            print('PASS refresh updates quotas cleanly and keeps secrets out of UI and logs')
    finally:
        subprocess.run(['tmux', '-S', tmux_socket, 'kill-server'], capture_output=True)
    print('PASS usage')


if __name__ == '__main__':
    main()
