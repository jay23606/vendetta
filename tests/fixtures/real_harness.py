"""The harnesses' real configs, hashed before and after a run: a check that leaves one changed
fails the run and names the file. Owned workers register in a home of their own
(`VENDETTA_TEST_HARNESS_HOME`, tests/fixtures/own_folders.py), so none of these moves.

    python3 tests/fixtures/real_harness.py     # prints the hash of each, for a look
"""
import hashlib
import json
import os
from pathlib import Path


def home():
    return Path(os.environ.get('HOME') or os.path.expanduser('~'))


def config_home():
    return Path(os.environ.get('XDG_CONFIG_HOME') or home() / '.config')


def digest(*parts):
    sha = hashlib.sha256()
    for part in parts:
        sha.update(part if isinstance(part, bytes) else str(part).encode())
        sha.update(b'\0')
    return sha.hexdigest()[:16]


def file_hash(path):
    try:
        return digest(Path(path).read_bytes())
    except OSError:
        return 'absent'


def tree_hash(path, links_only=False):
    """A folder's entries, with the target of each link and, for a file, its content."""
    path = Path(path)
    if not path.exists() and not path.is_symlink():
        return 'absent'
    sha = []
    for entry in sorted(path.rglob('*') if not links_only else path.iterdir()):
        name = str(entry.relative_to(path))
        if entry.is_symlink():
            sha.append(f'{name} -> {os.readlink(entry)}')
        elif entry.is_file() and not links_only:
            sha.append(f'{name} {file_hash(entry)}')
        else:
            sha.append(name)
    return digest(*sha)


def claude_servers():
    try:
        return digest(json.dumps(json.loads((home() / '.claude.json').read_text()).get('mcpServers'),
                                 sort_keys=True))
    except (OSError, ValueError):
        return 'absent'


def snapshot():
    return {
        '~/.claude/settings.json': file_hash(home() / '.claude/settings.json'),
        '~/.claude.json (mcpServers)': claude_servers(),
        '~/.codex/config.toml': file_hash(home() / '.codex/config.toml'),
        # The entries and links of every skills folder an import may remove from, not their contents.
        '~/.agents/skills': tree_hash(home() / '.agents/skills', links_only=True),
        '~/.claude/skills': tree_hash(home() / '.claude/skills', links_only=True),
        '~/.codex/skills': tree_hash(home() / '.codex/skills', links_only=True),
        '~/.config/opencode/skills': tree_hash(config_home() / 'opencode/skills', links_only=True),
        '~/.omp/agent/skills': tree_hash(home() / '.omp/agent/skills', links_only=True),
        '~/.gemini/skills': tree_hash(home() / '.gemini/skills', links_only=True),
        '~/.omp/agent/config.yml': file_hash(home() / '.omp/agent/config.yml'),
        '~/.omp/agent/mcp.json': file_hash(home() / '.omp/agent/mcp.json'),
        "OpenCode's plugins/.vendetta/tools.json": file_hash(config_home() / 'opencode/plugins/.vendetta/tools.json'),
        '~/.gemini/config/plugins/vendetta': tree_hash(home() / '.gemini/config/plugins/vendetta'),
    }


def changed(before):
    """The names of the files whose hash differs from `before`."""
    now = snapshot()
    return [name for name, value in now.items() if before.get(name) != value]


if __name__ == '__main__':
    for name, value in snapshot().items():
        print(value, name)
