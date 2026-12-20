#!/usr/bin/env python3
"""The real-harness guard (tests/fixtures/real_harness.py) lets the owner's worker register
and unregister the host's tools during a run (links and entries into its default state
folder's `tools/host/`, the `vendetta` gateway there), and still names every file a check
changes any other way: a link or entry into /tmp or a test's state folder, a path that only
starts with the tools folder, another server, an edit of the owner's.

Everything is in a temporary home handed to the guard; the real one is never read or written.
Usage: tests/real_harness_guard.py
"""
import json
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent / 'fixtures'))
import real_harness  # noqa: E402

SETTINGS = '{\n  "model": "opus",\n  "env": {\n    "A": "1"\n  }\n}\n'
CODEX = 'model = "gpt"\n\n[mcp_servers.docs]\nurl = "https://example.com/mcp"\n'
OMP_CONFIG = '# the owner\'s\ntheme: dark\nskills:\n  customDirectories:\n    - /home/me/skills\n'
OMP_MCP = '{\n  "mcpServers": {\n    "brave": {"url": "https://example.com"}\n  }\n}\n'
CLAUDE_STATE = {'numStartups': 3, 'mcpServers': {'fs': {'command': 'fs'}}}


def seed(home, config):
    (home / '.claude/skills/mine').mkdir(parents=True)
    (home / '.claude/settings.json').write_text(SETTINGS)
    (home / '.claude.json').write_text(json.dumps(CLAUDE_STATE))
    (home / '.codex/skills').mkdir(parents=True)
    (home / '.codex/skills/own').symlink_to(home / 'src/own')
    (home / '.codex/config.toml').write_text(CODEX)
    (home / '.omp/agent').mkdir(parents=True)
    (home / '.omp/agent/config.yml').write_text(OMP_CONFIG)
    (home / '.omp/agent/mcp.json').write_text(OMP_MCP)
    (config / 'opencode/skills').mkdir(parents=True)
    (home / '.gemini/config/plugins/vendetta').mkdir(parents=True)
    (home / '.gemini/config/plugins/vendetta/plugin.json').write_text('{}')


def edit(path, change):
    path.write_text(change(path.read_text()))


def bridge(socket):
    return {'type': 'stdio', 'command': '/home/me/.local/bin/vendetta', 'args': ['mcp-bridge', str(socket)]}


def register(home, config, tools, skill='agent-browser'):
    """What the worker's tools plugin and harnesses write, in their formats, for folder `tools`."""
    shared = tools / 'vendetta-tools/shared'
    socket = tools / 'mcp/df5132aa044e.sock'
    for folder in (home / '.codex/skills', config / 'opencode/skills', home / '.gemini/skills',
                   home / '.agents/skills', home / '.claude/skills'):
        folder.mkdir(parents=True, exist_ok=True)
        (folder / skill).symlink_to(shared / 'skills' / skill)
    edit(home / '.codex/config.toml', lambda text: text + (
        f'\n[mcp_servers.vendetta]\ncommand = "/home/me/.local/bin/vendetta"\n'
        f'args = ["mcp-bridge", "{socket}"]\n'))
    edit(home / '.omp/agent/mcp.json', lambda text: json.dumps(
        {'mcpServers': {**json.loads(text)['mcpServers'], 'vendetta': bridge(socket)}}, indent=2))
    edit(home / '.omp/agent/config.yml', lambda text: text + f'    - {shared}/skills\n')
    edit(home / '.claude/settings.json', lambda text: text.replace(
        '"A": "1"', f'"A": "1",\n    "CLAUDE_CODE_PLUGIN_DIRS": "{shared}"'))
    (config / 'opencode/plugins/.vendetta').mkdir(parents=True, exist_ok=True)
    (config / 'opencode/plugins/.vendetta/tools.json').write_text(json.dumps({'dirs': [str(shared)]}))
    (home / '.gemini/config/plugins/vendetta/skills').symlink_to(shared / 'skills')


def unregister(home, config, skill='agent-browser'):
    for folder in (home / '.codex/skills', config / 'opencode/skills', home / '.gemini/skills',
                   home / '.agents/skills', home / '.claude/skills'):
        (folder / skill).unlink()
    (home / '.codex/config.toml').write_text(CODEX)
    (home / '.omp/agent/mcp.json').write_text(OMP_MCP)
    (home / '.omp/agent/config.yml').write_text(OMP_CONFIG)
    (home / '.claude/settings.json').write_text(SETTINGS)
    (config / 'opencode/plugins/.vendetta/tools.json').unlink()
    (home / '.gemini/config/plugins/vendetta/skills').unlink()


def fresh(root, name):
    home = root / name / 'home'
    config = home / '.config'
    home.mkdir(parents=True)
    seed(home, config)
    return home, config


def check(label, got, want):
    if got != want:
        print(f'FAIL {label}: changed {got}, expected {want}', file=sys.stderr)
        return 1
    return 0


def main():
    failures = 0
    with tempfile.TemporaryDirectory(prefix='vt-harness-guard-', dir='/tmp') as temporary:
        root = Path(temporary)

        # The owner's worker registers, again, and unregisters: nothing is named.
        home, config = fresh(root, 'owned')
        owned = home / '.local/state/vendetta/tools/host'
        before = real_harness.snapshot(home, config)
        register(home, config, owned)
        failures += check('the worker registering', real_harness.changed(before, home, config), [])
        unregister(home, config)
        failures += check('the worker unregistering', real_harness.changed(before, home, config), [])

        # Into a home with none of the files: creating them for its entries alone is nothing.
        bare = root / 'bare/home'
        bare.mkdir(parents=True)
        empty = real_harness.snapshot(bare, bare / '.config')
        (bare / '.codex').mkdir()
        (bare / '.codex/config.toml').write_text(
            f'[mcp_servers.vendetta]\ncommand = "vendetta"\n'
            f'args = ["mcp-bridge", "{bare}/.local/state/vendetta/tools/host/mcp/a.sock"]\n')
        (bare / '.omp/agent').mkdir(parents=True)
        (bare / '.omp/agent/config.yml').write_text(
            f'skills:\n  customDirectories:\n    - "{bare}/.local/state/vendetta/tools/host/vendetta-tools/shared/skills"\n')
        (bare / '.omp/agent/mcp.json').write_text(json.dumps(
            {'mcpServers': {'vendetta': bridge(bare / '.local/state/vendetta/tools/host/mcp/a.sock')}}))
        failures += check('the worker creating the files', real_harness.changed(empty, bare, bare / '.config'), [])

        # Anything else is named, file by file.
        others = {
            'a test state folder': lambda home: home / '.local/state/vendetta-test/vendetta/tools/host',
            '/tmp': lambda home: Path('/tmp/vt-guard-elsewhere/tools/host'),
            'a sibling of tools/host': lambda home: home / '.local/state/vendetta/tools/host-other',
            'a path out of tools/host': lambda home: home / '.local/state/vendetta/tools/host/../../../../../tmp/x',
        }
        every = sorted(name for name in real_harness.snapshot(home, config)
                       if name not in ("~/.claude.json (mcpServers)", '~/.omp/agent/skills'))
        for label, where in others.items():
            home, config = fresh(root, label.replace('/', '_').replace(' ', '-'))
            before = real_harness.snapshot(home, config)
            register(home, config, where(home))
            failures += check(f'registering into {label}', sorted(real_harness.changed(before, home, config)), every)

        cases = {
            'a link of the owner\'s changed': ('~/.codex/skills', lambda home, config: (
                (home / '.codex/skills/own').unlink(), (home / '.codex/skills/own').symlink_to('/tmp/own'))),
            'a skill folder added': ('~/.claude/skills', lambda home, config: (home / '.claude/skills/new').mkdir()),
            'another server into tools/host': ('~/.omp/agent/mcp.json', lambda home, config: edit(
                home / '.omp/agent/mcp.json', lambda text: json.dumps({'mcpServers': {
                    **json.loads(text)['mcpServers'],
                    'other': bridge(home / '.local/state/vendetta/tools/host/mcp/b.sock')}}))),
            'the vendetta entry with another argument': ('~/.codex/config.toml', lambda home, config: edit(
                home / '.codex/config.toml', lambda text: text.replace('.sock"]', '.sock", "--debug"]'))),
            'an owner\'s setting': ('~/.claude/settings.json', lambda home, config: edit(
                home / '.claude/settings.json', lambda text: text.replace('opus', 'sonnet'))),
            'an owner\'s TOML value': ('~/.codex/config.toml', lambda home, config: edit(
                home / '.codex/config.toml', lambda text: text.replace('gpt', 'gpt-5'))),
            'an owner\'s YAML comment': ('~/.omp/agent/config.yml', lambda home, config: edit(
                home / '.omp/agent/config.yml', lambda text: text.replace("owner's", 'test'))),
            'an owner\'s skills folder taken out': ('~/.omp/agent/config.yml', lambda home, config: edit(
                home / '.omp/agent/config.yml', lambda text: text.replace('    - /home/me/skills\n', ''))),
            'a server in .claude.json': ('~/.claude.json (mcpServers)', lambda home, config: (
                home / '.claude.json').write_text(json.dumps(
                    {**CLAUDE_STATE, 'mcpServers': {'fs': {'command': 'fs'}, 'vendetta': bridge('/tmp/a.sock')}}))),
            'a gemini plugin file': ('~/.gemini/config/plugins/vendetta', lambda home, config: (
                home / '.gemini/config/plugins/vendetta/plugin.json').write_text('{"x": 1}')),
        }
        for label, (name, change) in cases.items():
            home, config = fresh(root, label.replace("'", '').replace(' ', '-'))
            register(home, config, home / '.local/state/vendetta/tools/host')
            before = real_harness.snapshot(home, config)
            change(home, config)
            failures += check(label, real_harness.changed(before, home, config), [name])

    print('real_harness_guard: ' + ('FAIL' if failures else 'ok'))
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
