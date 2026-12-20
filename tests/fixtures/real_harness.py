"""The harnesses' real configs, hashed before and after a run: a check that leaves one changed
fails the run and names the file. Owned workers register in a home of their own
(`VENDETTA_TEST_HARNESS_HOME`, tests/fixtures/own_folders.py), so none of these moves.

What the owner's own worker registers is left out: links and entries into the real state
folder's `tools/host/`, and the `vendetta` server whose socket is there. It may register them
during a run (a Deploy restarts it). An entry anywhere else (a temporary folder, a test's
state) still counts.

    python3 tests/fixtures/real_harness.py     # prints the hash of each, for a look
"""
import hashlib
import json
import os
import re
import tomllib
from pathlib import Path


def default_home():
    return Path(os.environ.get('HOME') or os.path.expanduser('~'))


def default_config_home(home):
    return Path(os.environ.get('XDG_CONFIG_HOME') or home / '.config')


def tools_host(home):
    """Where the owner's worker keeps the host's tools: its default state folder's, whatever
    XDG_STATE_HOME a check sets, since only that worker registers in the real home."""
    return home / '.local/state/vendetta/tools/host'


def under(path, folder, base=None):
    """Whether `path` (relative to `base`, a link's folder) is inside `folder`, `..` resolved."""
    if not isinstance(path, str) or not path:
        return False
    path = os.path.normpath(os.path.join(base or '/', path))
    return path.startswith(str(folder) + '/')


def digest(*parts):
    sha = hashlib.sha256()
    for part in parts:
        sha.update(part if isinstance(part, bytes) else str(part).encode())
        sha.update(b'\0')
    return sha.hexdigest()[:16]


def read(path):
    try:
        return Path(path).read_bytes()
    except OSError:
        return None


def file_hash(path):
    data = read(path)
    return 'absent' if data is None else digest(data)


def tree_hash(path, owned, links_only=False):
    """A folder's entries, with the target of each link and, for a file, its content; a link
    into `owned`, and what is under it, left out. An empty folder counts as none."""
    path = Path(path)
    if not path.exists() and not path.is_symlink():
        return 'absent'
    sha = []
    skipped = []
    for entry in sorted(path.rglob('*') if not links_only else path.iterdir()):
        if any(entry.is_relative_to(link) for link in skipped):
            continue
        name = str(entry.relative_to(path))
        if entry.is_symlink():
            target = os.readlink(entry)
            if under(target, owned, str(entry.parent)):
                skipped.append(entry)
                continue
            sha.append(f'{name} -> {target}')
        elif entry.is_file() and not links_only:
            sha.append(f'{name} {file_hash(entry)}')
        else:
            sha.append(name)
    # A folder made for the worker's links alone is as if not there.
    return digest(*sha) if sha else 'absent'


def owned_server(entry, owned):
    """Whether a `vendetta` server entry is the owner's worker's gateway: `mcp-bridge` to a
    socket under `owned`."""
    args = entry.get('args') if isinstance(entry, dict) else None
    return (isinstance(args, list) and len(args) == 2 and args[0] == 'mcp-bridge'
            and under(args[1], owned))


def json_hash(path, owned, strip):
    """The JSON file's value with what `strip` takes out of it, or its bytes when it is not JSON."""
    data = read(path)
    if data is None:
        return 'absent'
    try:
        value = json.loads(data)
    except ValueError:
        return digest(data)
    strip(value, owned)
    # A file the owner's worker made for its entry alone is as if not there.
    return 'absent' if value == {} else digest(json.dumps(value, sort_keys=True))


def strip_server(value, owned):
    servers = value.get('mcpServers') if isinstance(value, dict) else None
    if isinstance(servers, dict) and owned_server(servers.get('vendetta'), owned):
        del servers['vendetta']
        if not servers:
            del value['mcpServers']


def strip_plugin_dirs(value, owned):
    env = value.get('env') if isinstance(value, dict) else None
    held = env.get('CLAUDE_CODE_PLUGIN_DIRS') if isinstance(env, dict) else None
    if isinstance(held, str):
        left = [entry for entry in held.split(':') if not under(entry, owned)]
        if left:
            env['CLAUDE_CODE_PLUGIN_DIRS'] = ':'.join(left)
        else:
            del env['CLAUDE_CODE_PLUGIN_DIRS']
            if not env:
                del value['env']


def strip_dirs(value, owned):
    if isinstance(value, dict) and isinstance(value.get('dirs'), list):
        value['dirs'] = [entry for entry in value['dirs'] if not under(entry, owned)]
        if not value['dirs']:
            del value['dirs']


def claude_servers(home, owned):
    data = read(home / '.claude.json')
    try:
        value = json.loads(data) if data is not None else None
    except ValueError:
        value = None
    if not isinstance(value, dict):
        return 'absent'
    held = {'mcpServers': value.get('mcpServers')}
    strip_server(held, owned)
    return digest(json.dumps(held.get('mcpServers') or None, sort_keys=True))


TABLE = re.compile(r'^\s*\[')


def codex_config(path, owned):
    """config.toml's text without the owner's worker's `[mcp_servers.vendetta]` table, blank
    lines folded, so adding or removing it changes nothing."""
    data = read(path)
    if data is None:
        return 'absent'
    try:
        text = data.decode()
        entry = tomllib.loads(text).get('mcp_servers', {}).get('vendetta')
    except (UnicodeDecodeError, tomllib.TOMLDecodeError, AttributeError):
        return digest(data)
    # Folded either way, so the file with and without the table hash alike.
    lines, inside = [], False
    for line in text.splitlines():
        if TABLE.match(line):
            inside = owned_server(entry, owned) and re.fullmatch(
                r'\s*\[\s*mcp_servers\s*\.\s*"?vendetta"?\s*\]\s*(#.*)?', line) is not None
        if not inside:
            lines.append(line)
    text = fold(lines)
    return digest(text) if text else 'absent'


def omp_config(path, owned):
    """config.yml's text without list items naming a folder under `owned`."""
    data = read(path)
    if data is None:
        return 'absent'
    lines = []
    for line in data.decode(errors='replace').splitlines():
        item = re.fullmatch(r'\s*-\s*(["\']?)(.*?)\1\s*', line)
        if not (item and under(item.group(2), owned)):
            lines.append(line)
    # A key the worker added for its entry (`skills:`, `customDirectories:`) and left with
    # nothing under it goes too.
    emptied = True
    while emptied:
        emptied = False
        for index, line in enumerate(lines):
            if not re.fullmatch(r'\s*[\w.-]+:\s*', line):
                continue
            rest = [later for later in lines[index + 1:] if later.strip()]
            if not rest or indent(rest[0]) <= indent(line) and not rest[0].lstrip().startswith('-'):
                del lines[index]
                emptied = True
                break
    text = fold(lines)
    return digest(text) if text else 'absent'


def indent(line):
    return len(line) - len(line.lstrip())


def fold(lines):
    """Lines with runs of blank ones made one and the ends trimmed."""
    out = []
    for line in lines:
        if line.strip() or (out and out[-1].strip()):
            out.append(line.rstrip() if not line.strip() else line)
    return '\n'.join(out).strip('\n')


def snapshot(home=None, config_home=None):
    home = Path(home) if home else default_home()
    config_home = Path(config_home) if config_home else default_config_home(home)
    owned = tools_host(home)
    return {
        '~/.claude/settings.json': json_hash(home / '.claude/settings.json', owned, strip_plugin_dirs),
        '~/.claude.json (mcpServers)': claude_servers(home, owned),
        '~/.codex/config.toml': codex_config(home / '.codex/config.toml', owned),
        # The entries and links of every skills folder an import may remove from, not their contents.
        '~/.agents/skills': tree_hash(home / '.agents/skills', owned, links_only=True),
        '~/.claude/skills': tree_hash(home / '.claude/skills', owned, links_only=True),
        '~/.codex/skills': tree_hash(home / '.codex/skills', owned, links_only=True),
        '~/.config/opencode/skills': tree_hash(config_home / 'opencode/skills', owned, links_only=True),
        '~/.omp/agent/skills': tree_hash(home / '.omp/agent/skills', owned, links_only=True),
        '~/.gemini/skills': tree_hash(home / '.gemini/skills', owned, links_only=True),
        '~/.omp/agent/config.yml': omp_config(home / '.omp/agent/config.yml', owned),
        '~/.omp/agent/mcp.json': json_hash(home / '.omp/agent/mcp.json', owned, strip_server),
        "OpenCode's plugins/.vendetta/tools.json": json_hash(
            config_home / 'opencode/plugins/.vendetta/tools.json', owned, strip_dirs),
        '~/.gemini/config/plugins/vendetta': tree_hash(home / '.gemini/config/plugins/vendetta', owned),
    }


def changed(before, home=None, config_home=None):
    """The names of the files whose hash differs from `before`."""
    now = snapshot(home, config_home)
    return [name for name, value in now.items() if before.get(name) != value]


if __name__ == '__main__':
    for name, value in snapshot().items():
        print(value, name)
