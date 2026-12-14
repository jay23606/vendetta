#!/usr/bin/env python3
"""Restart handover for the Claude proxy and worker/coordinator relay pipes:

1. Standalone `vendetta-claude-proxy`: an in-flight streaming `/v1/messages`
   request survives a proxy restart (`config_reload`); the old proxy drains
   the in-flight stream to completion while the new proxy takes the listening
   socket FD (inode preserved) and answers new requests immediately.
2. Joined worker + coordinator: a streaming `/v1/messages` relay pipe through
   the worker's mirrored `claude.sock` survives both a worker restart
   (`vendetta notify stop` + `vendetta notify run`) and a coordinator restart
   (graceful `SIGTERM` + fresh coordinator process), with zero dropped bytes
   and new requests continuing to work on the preserved socket.
"""
import contextlib
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading
import time

import claude_proxy as proxy
import coordinator as base
import owned_worker
from people import short_runtime
from fixtures import build, waiting  # noqa: E402

BINARY = build.BIN / 'vendetta'
PROXY_BIN = build.BIN / 'vendetta-claude-proxy'
CLAUDE_TOKEN = 'sk-ant-oat01-SYNTHETIC-handover-' + 'h' * 40


class Server(http.server.ThreadingHTTPServer):
    request_queue_size = 64
    daemon_threads = True


gates_lock = threading.Lock()
gates: dict[str, tuple[threading.Event, threading.Event]] = {}


def make_gate(name: str) -> tuple[threading.Event, threading.Event]:
    pair = (threading.Event(), threading.Event())
    with gates_lock:
        gates[name] = pair
    return pair


class GatedStreamingUpstream(proxy.Upstream):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get('content-length', 0)))
        self.note()
        if 'count_tokens' in self.path:
            return self.reply('application/json', b'{"input_tokens":7}')
        request = json.loads(body or b'{}')
        gate = request.get('gate')
        if not gate:
            return proxy.Upstream.do_POST(self)
        with gates_lock:
            sent_event, release_event = gates[gate]
        message = {
            'id': f'msg_{gate}',
            'type': 'message',
            'role': 'assistant',
            'model': 'claude-sonnet-4-5',
            'stop_sequence': None,
            'usage': {'input_tokens': 100, 'output_tokens': 2},
        }
        self.send_response(200)
        self.send_header('content-type', 'text/event-stream')
        self.send_header('transfer-encoding', 'chunked')
        for name, value in proxy.LIMITS.items():
            self.send_header(name, value)
        self.end_headers()

        def write_chunk(payload: bytes):
            self.wfile.write(f'{len(payload):x}\r\n'.encode() + payload + b'\r\n')
            self.wfile.flush()

        part1 = b''.join([
            proxy.event('message_start', {'type': 'message_start',
                                          'message': {**message, 'content': [], 'stop_reason': None}}),
            proxy.event('content_block_start', {'type': 'content_block_start', 'index': 0,
                                                'content_block': {'type': 'text', 'text': ''}}),
            proxy.event('content_block_delta', {'type': 'content_block_delta', 'index': 0,
                                                'delta': {'type': 'text_delta', 'text': f'BEFORE:{gate}:'}}),
        ])
        write_chunk(part1)
        sent_event.set()
        assert release_event.wait(timeout=30), f'gate {gate} timed out waiting for release'
        part2 = b''.join([
            proxy.event('content_block_delta', {'type': 'content_block_delta', 'index': 0,
                                                'delta': {'type': 'text_delta', 'text': f'AFTER:{gate}'}}),
            proxy.event('content_block_stop', {'type': 'content_block_stop', 'index': 0}),
            proxy.event('message_delta', {'type': 'message_delta', 'delta': {'stop_reason': 'end_turn'},
                                          'usage': {'output_tokens': 20}}),
            proxy.event('message_stop', {'type': 'message_stop'}),
        ])
        write_chunk(part2)
        self.wfile.write(b'0\r\n\r\n')
        self.wfile.flush()


def decode_chunked_sse(raw_response: bytes) -> str:
    head, _, body = raw_response.partition(b'\r\n\r\n')
    assert head.startswith(b'HTTP/1.1 200 '), head[:120]
    lower_head = head.lower()
    if b'transfer-encoding: chunked' not in lower_head:
        return body.decode('utf-8', errors='replace')
    out = bytearray()
    pos = 0
    while pos < len(body):
        line_end = body.find(b'\r\n', pos)
        assert line_end != -1, f'malformed chunk size at {pos}: {body[pos:pos + 64]!r}'
        size_line = body[pos:line_end].split(b';', 1)[0].strip()
        size = int(size_line, 16)
        pos = line_end + 2
        if size == 0:
            break
        assert pos + size <= len(body), f'truncated chunk {size} at {pos}'
        out.extend(body[pos:pos + size])
        assert body[pos + size:pos + size + 2] == b'\r\n', 'missing CRLF after chunk'
        pos += size + 2
    return bytes(out).decode('utf-8', errors='replace')


def open_gated_stream(sock_path: Path, gate: str):
    sent, release = make_gate(gate)
    body = json.dumps({
        'model': 'claude-sonnet-4-5',
        'max_tokens': 16,
        'stream': True,
        'gate': gate,
        'messages': [{'role': 'user', 'content': 'hi'}],
    }).encode()
    conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    conn.settimeout(30)
    conn.connect(str(sock_path))
    req = (
        f'POST /v1/messages HTTP/1.1\r\n'
        f'Host: api.anthropic.com\r\n'
        f'Content-Type: application/json\r\n'
        f'Content-Length: {len(body)}\r\n'
        f'Connection: close\r\n\r\n'
    ).encode() + body
    conn.sendall(req)

    buf = bytearray()
    assert sent.wait(timeout=15), f'upstream never reached gate {gate}'
    marker = f'BEFORE:{gate}:'.encode()
    while marker not in buf:
        chunk = conn.recv(4096)
        assert chunk, f'stream closed before {marker!r}; received={bytes(buf)!r}'
        buf.extend(chunk)
    return conn, buf, release


def chunked_complete(raw: bytes) -> bool:
    head, sep, body = raw.partition(b'\r\n\r\n')
    if not sep or b'transfer-encoding: chunked' not in head.lower():
        return False
    pos = 0
    while pos < len(body):
        line_end = body.find(b'\r\n', pos)
        if line_end == -1:
            return False
        size_line = body[pos:line_end].split(b';', 1)[0].strip()
        size = int(size_line, 16)
        pos = line_end + 2
        if size == 0:
            return body[pos:pos + 2] == b'\r\n'
        if pos + size + 2 > len(body):
            return False
        pos += size + 2
    return False


def finish_gated_stream(conn: socket.socket, buf: bytearray, gate: str, release: threading.Event):
    release.set()
    while not chunked_complete(bytes(buf)):
        chunk = conn.recv(4096)
        if not chunk:
            break
        buf.extend(chunk)
    conn.close()
    text = decode_chunked_sse(bytes(buf))
    assert f'BEFORE:{gate}:' in text, text
    assert f'AFTER:{gate}' in text, text
    assert 'message_stop' in text, text


def count_tokens(sock_path: Path) -> int:
    code, body = proxy.call(
        sock_path,
        'POST',
        '/v1/messages/count_tokens?beta=true',
        b'{}',
        {'authorization': 'Bearer ssh-placeholder', 'content-type': 'application/json'},
    )
    assert body, code
    return code


def proxy_pids_of(parent_pid: int) -> list[int]:
    pids = []
    for entry in os.listdir('/proc'):
        if not entry.isdigit():
            continue
        pid = int(entry)
        try:
            stat_text = Path(f'/proc/{pid}/stat').read_text()
            rparen = stat_text.rfind(')')
            ppid = int(stat_text[rparen + 2:].split()[1])
            if ppid != parent_pid:
                continue
            cmdline = Path(f'/proc/{pid}/cmdline').read_bytes().replace(b'\x00', b' ').decode()
        except OSError:
            continue
        if 'vendetta-claude-proxy' in cmdline:
            pids.append(pid)
    return sorted(pids)


def test_proxy_restart_handover(temp: Path, upstream: Server, no_refresh: Path):
    root = temp / 'standalone'
    repo = root / 'repo'
    repo.mkdir(parents=True)
    owned_worker.git_repo(repo)
    state = root / 'state'
    runtime = short_runtime('vph-')
    creds = root / '.credentials.json'
    proxy.credentials(creds, CLAUDE_TOKEN, int(time.time() * 1000) + 8 * 3600 * 1000)
    tmux_socket = str(root / 'tmux.sock')
    config = root / 'config.toml'

    def write_cfg(codex_bin: str):
        config.write_text(
            owned_worker.tmux_table(tmux_socket)
            + f'''
[sandboxes]
prefix = "vendetta-test-handover-"

[plugins.claude-proxy]
credentials = "{creds}"
claude = "{no_refresh}"
upstream = "http://127.0.0.1:{upstream.server_address[1]}"
codex_auth = "{root / 'no-codex.json'}"
codex = "{codex_bin}"
agy_auth = "{root / 'no-agy'}"
agy = "/bin/false"
'''
        )

    write_cfg('/bin/false')
    env = {k: v for k, v in os.environ.items() if not k.startswith(('CLAUDE', 'ANTHROPIC', 'TMUX'))}
    env.update(
        XDG_STATE_HOME=str(state),
        XDG_RUNTIME_DIR=str(runtime),
        VENDETTA_CONFIG=str(config),
        DISABLE_AUTOUPDATER='1',
        VENDETTA_TEST_PROXY_RESYNC_MS='300',
        VENDETTA_TEST_HANDOVER_MS='5000',
    )
    owned_worker.sandbox_projects(env, {'fixture': repo})
    sock_path = state / 'vendetta/sandboxes/fixture/claude/claude.sock'
    log = root / 'worker.log'
    subprocess.run(
        ['tmux', '-f', '/dev/null', '-S', tmux_socket, 'new-session', '-d', '-s', 'ph', '-c', str(repo)],
        env=env,
        check=True,
    )
    try:
        with owned_worker.worker(BINARY, tmux_socket, config, env, log) as worker_proc:
            waiting.wait(sock_path.exists, lambda: f'No proxy socket:\n{log.read_text()[-3000:]}', 30)
            old_pids = waiting.wait(lambda: proxy_pids_of(worker_proc.pid), 'proxy pid not found', 15)
            old_pid = old_pids[0]
            orig_ino = sock_path.stat().st_ino
            assert count_tokens(sock_path) == 200

            conn, buf, release = open_gated_stream(sock_path, 'proxy-restart')
            write_cfg('/bin/true')
            control = owned_worker.Control(env, 'handover-proxy')
            control.call('config_reload', {})

            new_pids = waiting.wait(
                lambda: [p for p in proxy_pids_of(worker_proc.pid) if p != old_pid],
                lambda: f'new claude-proxy did not start:\n{log.read_text()[-3000:]}',
                20,
            )
            new_pid = new_pids[0]
            assert sock_path.stat().st_ino == orig_ino, 'socket inode changed across proxy restart'
            # Verify the new proxy accepts new requests even while the old proxy drains our open stream.
            assert count_tokens(sock_path) == 200
            assert Path(f'/proc/{old_pid}').exists(), 'old proxy exited before stream finished draining'
            finish_gated_stream(conn, buf, 'proxy-restart', release)
            waiting.wait(lambda: not Path(f'/proc/{old_pid}').exists(), 'old proxy never exited after drain', 15)
            assert new_pid in proxy_pids_of(worker_proc.pid)
            print('PASS standalone claude-proxy handover keeps streaming request alive across restart')
    finally:
        subprocess.run(['tmux', '-S', tmux_socket, 'kill-server'], env=env, capture_output=True)
        subprocess.run(['rm', '-rf', str(runtime)], capture_output=True)


def test_relay_pipe_handover(temp: Path, upstream: Server, no_refresh: Path):
    environ = {k: v for k, v in os.environ.items() if not k.startswith(('CLAUDE', 'ANTHROPIC', 'TMUX', 'GIT_'))}
    timers = {
        'VENDETTA_TEST_COORDINATOR_POLL_MS': '200',
        'VENDETTA_TEST_CLAUDE_SOURCES_MS': '200',
        'VENDETTA_TEST_HANDOVER_MS': '8000',
        'VENDETTA_TEST_PIPE_TTL_MS': '20000',
    }

    def environment(name: str):
        env = {
            **environ,
            **timers,
            'XDG_STATE_HOME': str(temp / name / 'state'),
            'XDG_CONFIG_HOME': str(temp / name / 'config'),
            'DISABLE_AUTOUPDATER': '1',
        }
        (temp / name / 'config/vendetta').mkdir(parents=True, exist_ok=True)
        return env

    login = temp / 'coord/claude/.credentials.json'
    login.parent.mkdir(parents=True)
    proxy.credentials(login, CLAUDE_TOKEN, int(time.time() * 1000) + 8 * 3600 * 1000)
    coord_env = environment('coord')
    coord_env['HOME'] = str(temp / 'coord/home')
    (temp / 'coord/home').mkdir()
    port = waiting.free_port()
    url = f'http://127.0.0.1:{port}'
    (temp / 'coord/config/vendetta/coordinator.toml').write_text(f'''[coordinator]
listen = "127.0.0.1:{port}"

[plugins.claude-proxy]
credentials = "{login}"
claude = "{no_refresh}"
upstream = "http://127.0.0.1:{upstream.server_address[1]}"
''')

    coord_log = temp / 'coord.log'

    def start_coordinator():
        log_f = open(coord_log, 'ab')
        proc = subprocess.Popen([str(BINARY), 'coordinator', 'run'], env=coord_env, stdout=log_f, stderr=log_f)
        log_f.close()
        waiting.wait(
            lambda: 'Coordinator running' in coord_log.read_text().split('Coordinator: stopping')[-1],
            lambda: f'coordinator failed to start:\n{coord_log.read_text()[-3000:]}',
            30,
        )
        return proc

    def stop_coordinator(proc: subprocess.Popen):
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=30)

    coord_proc = start_coordinator()

    env = environment('worker')
    runtime = short_runtime('vrh-')
    env['XDG_RUNTIME_DIR'] = str(runtime)
    tmux = str(temp / 'worker/tmux.sock')
    config = temp / 'worker/worker.toml'
    env['VENDETTA_CONFIG'] = str(config)
    config.write_text(owned_worker.tmux_table(tmux))
    worker_log = temp / 'worker.log'
    sock_path = temp / 'worker/state/vendetta/coordinator/proxies/claude.sock'

    worker_stack = None
    try:
        subprocess.run(
            ['tmux', '-f', '/dev/null', '-S', tmux, 'new-session', '-d', '-s', 'main'],
            env=env,
            check=True,
        )
        worker_stack = contextlib.ExitStack()
        worker_proc = worker_stack.enter_context(
            owned_worker.worker(BINARY, tmux, config, env, worker_log)
        )
        control = owned_worker.Control(env, 'handover-worker')
        invited = subprocess.run([str(BINARY), 'coordinator', 'invite'], env=coord_env,
                                 capture_output=True, text=True, check=True, timeout=30)
        base.cli(env, config, 'coordinator', 'join', url, invited.stdout.strip(), '--name', 'w')
        waiting.wait(lambda: control.call('coordinator_status')['state'] == 'linked', 'worker did not link', 30)
        waiting.wait(lambda: sock_path.exists() and count_tokens(sock_path) == 200,
                     lambda: f'claude.sock not ready:\n{worker_log.read_text()[-2000:]}', 30)
        orig_ino = sock_path.stat().st_ino

        # 1) Worker restart with a live streaming relay pipe in flight.
        conn1, buf1, rel1 = open_gated_stream(sock_path, 'worker-restart')
        old_worker_pid = worker_proc.pid
        worker_stack.close()
        worker_stack = contextlib.ExitStack()
        worker_proc = worker_stack.enter_context(
            owned_worker.worker(BINARY, tmux, config, env, worker_log)
        )
        control = owned_worker.Control(env, 'handover-worker')
        assert worker_proc.pid != old_worker_pid
        waiting.wait(lambda: control.call('coordinator_status')['state'] == 'linked',
                     'restarted worker did not re-link', 30)
        assert sock_path.stat().st_ino == orig_ino, 'worker claude.sock inode changed across restart'
        assert count_tokens(sock_path) == 200
        finish_gated_stream(conn1, buf1, 'worker-restart', rel1)
        print('PASS relay pipe and claude.sock survive worker restart without cutting the stream')

        # 2) Coordinator restart with a live streaming relay pipe in flight.
        conn2, buf2, rel2 = open_gated_stream(sock_path, 'coord-restart')
        old_coord_pid = coord_proc.pid
        stop_coordinator(coord_proc)
        coord_proc = start_coordinator()
        assert coord_proc.pid != old_coord_pid
        waiting.wait(lambda: control.call('coordinator_status')['state'] == 'linked',
                     'worker did not re-link after coordinator restart', 30)
        assert count_tokens(sock_path) == 200
        finish_gated_stream(conn2, buf2, 'coord-restart', rel2)
        print('PASS relay pipe survives coordinator restart without cutting the stream')
    except Exception:
        print('--- coord.log ---\n' + (coord_log.read_text(errors='replace')[-4000:] if coord_log.exists() else ''), file=sys.stderr)
        print('--- worker.log ---\n' + (worker_log.read_text(errors='replace')[-4000:] if worker_log.exists() else ''), file=sys.stderr)
        raise
    finally:
        if worker_stack is not None:
            worker_stack.close()
        stop_coordinator(coord_proc)
        subprocess.run(['tmux', '-S', tmux, 'kill-server'], env=env, capture_output=True)
        subprocess.run(['rm', '-rf', str(runtime)], capture_output=True)


def main():
    for binary in (BINARY, PROXY_BIN):
        assert binary.exists(), f'Build first: cargo build --profile itest --locked ({binary.name})'
    upstream = Server(('127.0.0.1', 0), GatedStreamingUpstream)
    threading.Thread(target=upstream.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(prefix='vph-') as temporary:
        temp = Path(temporary)
        no_refresh = temp / 'no-refresh'
        no_refresh.write_text('#!/bin/sh\nexit 1\n')
        no_refresh.chmod(0o755)
        try:
            test_proxy_restart_handover(temp, upstream, no_refresh)
            test_relay_pipe_handover(temp, upstream, no_refresh)
        finally:
            upstream.shutdown()


if __name__ == '__main__':
    main()
