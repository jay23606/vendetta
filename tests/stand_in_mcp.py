#!/usr/bin/env python3
"""A stand-in MCP server for the sharing tests, never a real one.

stdio: `stand_in_mcp.py stdio TOOLS_FILE [LOG]` serves the tools named in
TOOLS_FILE (a JSON list), says `notifications/tools/list_changed` when the
file changes, and answers a call with its name and the `STAND_MARK` it was
started with, which shows whose environment ran it.

http: `stand_in_mcp.py http PORT_FILE TOKEN` serves streamable HTTP on a
loopback port (written to PORT_FILE), answering only requests that carry
`Authorization: Bearer TOKEN` (any request when TOKEN is `-`), with a session id and SSE replies.

oauth: `stand_in_mcp.py oauth PORT_FILE STATE_DIR [EXPIRES_IN [CLIENT_ID]]` serves the
same on `/mcp` to whoever carries an access token it granted, with OAuth
metadata, client registration, an authorize endpoint that sends the browser
back with a code (PKCE S256), and a token endpoint for that code and for the
last refresh token it gave, rotating it each time; tokens last EXPIRES_IN
seconds (3600); with CLIENT_ID it takes no registration and knows that client alone. STATE_DIR gets `grants` (one line per grant: its type),
`issued` (every token, to look for where none belongs) and, while `revoked` is
there, every token is refused.
"""
import base64
import hashlib
import secrets
import urllib.parse
import http.server
import json
import os
import sys
import threading
import time


def tools(names):
    return [{'name': name, 'description': f'stand-in {name}',
             'inputSchema': {'type': 'object', 'properties': {}}} for name in names]


def answer(message, names, mark):
    method, ident = message.get('method'), message.get('id')
    if ident is None:
        return None
    if method == 'initialize':
        result = {'protocolVersion': message['params'].get('protocolVersion', '2025-06-18'),
                  'capabilities': {'tools': {'listChanged': True}},
                  'serverInfo': {'name': 'stand-in', 'version': '1'}}
    elif method == 'tools/list':
        result = {'tools': tools(names)}
    elif method == 'tools/call':
        name = message['params']['name']
        result = {'content': [{'type': 'text', 'text': f'STAND-RESULT-{name}-{mark}'}]}
    elif method == 'ping':
        result = {}
    else:
        return {'jsonrpc': '2.0', 'id': ident, 'error': {'code': -32601, 'message': 'unknown'}}
    return {'jsonrpc': '2.0', 'id': ident, 'result': result}


def stdio(tools_file, log):
    lock = threading.Lock()

    def send(message):
        with lock:
            sys.stdout.write(json.dumps(message) + '\n')
            sys.stdout.flush()

    def note(line):
        if log:
            with open(log, 'a') as handle:
                handle.write(line + '\n')

    def watch():
        seen = os.stat(tools_file).st_mtime_ns
        while True:
            time.sleep(.2)
            now = os.stat(tools_file).st_mtime_ns
            if now != seen:
                seen = now
                send({'jsonrpc': '2.0', 'method': 'notifications/tools/list_changed'})

    mark = os.environ.get('STAND_MARK', '')
    note(f'start {os.getpid()} uid={os.getuid()}')
    threading.Thread(target=watch, daemon=True).start()
    for line in sys.stdin:
        message = json.loads(line)
        note(f'<- {message.get("method")}')
        reply = answer(message, json.load(open(tools_file)), mark)
        if reply is not None:
            send(reply)


def serve_http(port_file, token):
    names = ['web_tool']

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'

        def log_message(self, *_):
            pass

        def do_POST(self):
            body = self.rfile.read(int(self.headers.get('content-length', 0)))
            if token != '-' and self.headers.get('authorization') != f'Bearer {token}':
                self.send_response(401)
                self.send_header('content-length', '0')
                self.end_headers()
                return
            message = json.loads(body)
            if message.get('method') == 'tools/call':
                # What each call was sent as: the caller header, or a dash.
                with open(port_file + '.callers', 'a') as seen:
                    seen.write(f"{self.headers.get('x-vendetta-caller') or '-'}\n")
            reply = answer(message, names, 'http')
            if reply is None:
                self.send_response(202)
                self.send_header('content-length', '0')
                self.end_headers()
                return
            data = f'event: message\ndata: {json.dumps(reply)}\n\n'.encode()
            self.send_response(200)
            self.send_header('content-type', 'text/event-stream')
            self.send_header('mcp-session-id', 'stand-in-session')
            self.send_header('content-length', str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    with open(port_file + '.tmp', 'w') as handle:
        handle.write(str(server.server_address[1]))
    os.replace(port_file + '.tmp', port_file)
    server.serve_forever()


def serve_oauth(port_file, state_dir, expires_in='3600', given=''):
    names = ['shop_tool']
    lock = threading.Lock()
    tokens = {'access': set(), 'refresh': None}
    codes = {}
    # With `given`, the server takes no registration: only the client `given` names exists.
    clients = {given} if given else set()

    def revoked():
        return os.path.exists(os.path.join(state_dir, 'revoked'))

    def issue(kind):
        """A grant: new tokens, noted in `grants` (kind) and `issued` (the secrets, to look for in state)."""
        access = 'OAUTH-ACCESS-' + secrets.token_hex(12)
        tokens['access'].add(access)
        tokens['refresh'] = 'OAUTH-REFRESH-' + secrets.token_hex(12)
        with open(os.path.join(state_dir, 'grants'), 'a') as handle:
            handle.write(kind + '\n')
        with open(os.path.join(state_dir, 'issued'), 'a') as handle:
            handle.write(access + '\n' + tokens['refresh'] + '\n')
        return json.dumps({'access_token': access, 'refresh_token': tokens['refresh'], 'token_type': 'Bearer',
                           'expires_in': int(expires_in), 'scope': 'shop'}).encode()

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'

        def log_message(self, *_):
            pass

        def reply(self, status, body=b'', kind='application/json', extra=()):
            self.send_response(status)
            self.send_header('content-type', kind)
            for name, value in extra:
                self.send_header(name, value)
            self.send_header('content-length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def origin(self):
            return f'http://127.0.0.1:{self.server.server_address[1]}'

        def do_GET(self):
            path, _, query = self.path.partition('?')
            if path == '/.well-known/oauth-authorization-server':
                self.reply(200, json.dumps({
                    'issuer': self.origin(), 'token_endpoint': self.origin() + '/token',
                    'authorization_endpoint': self.origin() + '/authorize',
                    **({} if given else {'registration_endpoint': self.origin() + '/register'}),
                    'code_challenge_methods_supported': ['S256'],
                    'token_endpoint_auth_methods_supported': ['none']}).encode())
            elif path == '/authorize':
                form = dict(urllib.parse.parse_qsl(query))
                if form.get('client_id') not in clients or form.get('code_challenge_method') != 'S256' \
                        or form.get('resource') != self.origin() + '/mcp':
                    self.reply(400)
                    return
                code = 'CODE-' + secrets.token_hex(8)
                with lock:
                    codes[code] = (form['client_id'], form['code_challenge'], form['redirect_uri'])
                back = form['redirect_uri'] + '?' + urllib.parse.urlencode({'code': code, 'state': form['state']})
                self.reply(302, extra=[('location', back)])
            else:
                self.reply(404)

        def do_POST(self):
            body = self.rfile.read(int(self.headers.get('content-length', 0)))
            if self.path == '/register' and not given:
                with lock:
                    clients.add('stand-in-client')
                self.reply(201, json.dumps({'client_id': 'stand-in-client'}).encode())
                return
            if self.path == '/token':
                form = dict(urllib.parse.parse_qsl(body.decode()))
                with lock:
                    good = (not revoked() and form.get('client_id') in clients
                            and form.get('resource') == self.origin() + '/mcp')
                    kind = form.get('grant_type')
                    if good and kind == 'refresh_token':
                        good = form.get('refresh_token') == tokens['refresh']
                    elif good and kind == 'authorization_code':
                        asked = codes.pop(form.get('code'), None)
                        digest = hashlib.sha256(form.get('code_verifier', '').encode()).digest()
                        good = asked is not None and asked[2] == form.get('redirect_uri') and \
                            asked[1] == base64.urlsafe_b64encode(digest).rstrip(b'=').decode()
                    else:
                        good = False
                    if not good:
                        self.reply(400, json.dumps({'error': 'invalid_grant'}).encode())
                        return
                    self.reply(200, issue(kind))
                return
            header = self.headers.get('authorization') or ''
            with lock:
                allowed = not revoked() and header.startswith('Bearer ') and header[7:] in tokens['access']
            if not allowed:
                self.reply(401, extra=[('www-authenticate', f'Bearer resource_metadata="{self.origin()}'
                                        '/.well-known/oauth-protected-resource"')])
                return
            reply = answer(json.loads(body), names, 'oauth')
            if reply is None:
                self.reply(202)
                return
            self.reply(200, f'event: message\ndata: {json.dumps(reply)}\n\n'.encode(), 'text/event-stream',
                       [('mcp-session-id', 'oauth-session')])

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    with open(port_file + '.tmp', 'w') as handle:
        handle.write(str(server.server_address[1]))
    os.replace(port_file + '.tmp', port_file)
    server.serve_forever()


if __name__ == '__main__':
    if sys.argv[1] == 'stdio':
        stdio(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else None)
    elif sys.argv[1] == 'oauth':
        serve_oauth(*sys.argv[2:6])
    else:
        serve_http(sys.argv[2], sys.argv[3])
