"""One DD0 attempt. Budget every upstream POST, including retries inside the provider."""
from contextlib import contextmanager
from dataclasses import dataclass
from http.client import HTTPConnection, HTTPException, HTTPResponse, HTTPSConnection
from http.server import BaseHTTPRequestHandler, HTTPServer
from ipaddress import IPv4Address, IPv4Network
import io
import json
import secrets
import socket
import threading
import time
from urllib.parse import urlsplit


@dataclass(frozen=True)
class Limits:
    model: str
    calls: int | None
    active_seconds: int | None
    wall_seconds: int | None
    tokens: int | None
    provider_token_bound: int | None
    no_limits: bool = False

    def __post_init__(self):
        if (not isinstance(self.model, str) or not self.model or self.model != self.model.strip()
                or not self.model.isprintable() or len(self.model.encode()) > 200):
            raise ValueError('An explicit model ID is required')
        caps = (self.calls, self.active_seconds, self.wall_seconds, self.tokens, self.provider_token_bound)
        if type(self.no_limits) is not bool:
            raise ValueError('Expected an explicit budget mode')
        if self.no_limits:
            if any(n is not None for n in caps):
                raise ValueError('Cannot combine --no-limits with numeric limits')
            return
        for n in caps:
            if type(n) is not int or n <= 0:
                raise ValueError('Positive integer limits are required')
        if self.tokens < self.provider_token_bound:
            raise ValueError('Insufficient allowance for one full request')


def validate_endpoint(base, key, *, no_limits=False):
    url = urlsplit(base)
    local = url.hostname in ('127.0.0.1', '::1')
    # Allow public fixtures on a numeric LAN endpoint without ever forwarding a provider key.
    try:
        address = IPv4Address(url.hostname or '')
        lan = any(address in IPv4Network(block) for block in ('10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16'))
    except ValueError:
        lan = False
    if no_limits and not (local or (lan and not key)):
        raise ValueError('Uncapped use requires loopback or a keyless private IPv4 endpoint')
    if (not url.hostname or url.username is not None or url.query or url.fragment or url.port == 0
            or any(c.isspace() or c == '\\' for c in base)
            or not (url.scheme == 'https' or ((local or (lan and not key)) and url.scheme == 'http'))):
        raise ValueError('Use HTTPS, numeric loopback or keyless private IPv4 without URL credentials or queries')
    if not local and not lan and not key:
        raise ValueError('Missing launch-only provider key')
    return url


@contextmanager
def relay(base, key, limits, wall_deadline, report):
    url = validate_endpoint(base, key, no_limits=limits.no_limits)
    connection = HTTPSConnection if url.scheme == 'https' else HTTPConnection
    path = url.path.rstrip('/') + '/chat/completions'
    headers = {'Content-Type': 'application/json'}
    if key:
        headers['Authorization'] = 'Bearer ' + key
    password = secrets.token_urlsafe(32)
    stopped = threading.Event()
    # Charge setup and review time too. Never extend the wall deadline during a wait.
    if limits.no_limits != (wall_deadline is None):
        raise ValueError('Wall deadline must match the budget mode')
    deadline = None
    if not limits.no_limits:
        deadline = min(wall_deadline, time.monotonic() + limits.active_seconds)
        if not time.monotonic() < deadline < float('inf'):
            raise ValueError('A future wall deadline is required')
    report.update(calls=0, reservedTokens=None if limits.no_limits else 0, responses=[])

    def finished():
        return stopped.is_set() or (deadline is not None and time.monotonic() >= deadline)

    # On Windows, shutdown from another thread may leave a blocking recv asleep.
    # Poll for cancellation between reads, including while waiting for HTTP headers.
    class ResponseReader(io.RawIOBase):
        def __init__(self, sock, stream):
            self.sock = sock
            self.stream = stream  # Retain the socket when HTTPConnection closes its end.
            sock.settimeout(.2)

        def readable(self):
            return True

        def readinto(self, buffer):
            while not finished():
                try:
                    return self.sock.recv_into(buffer)
                except TimeoutError:
                    continue
            raise ConnectionAbortedError('Relay stopped')

        def close(self):
            self.stream.close()
            super().close()

    class InterruptibleResponse(HTTPResponse):
        def __init__(self, sock, *args, **kwargs):
            super().__init__(sock, *args, **kwargs)
            self.fp = io.BufferedReader(ResponseReader(sock, self.fp))

    class Handler(BaseHTTPRequestHandler):
        timeout = 5

        def log_message(self, *_):
            pass

        def do_POST(self):
            if (self.path != '/v1/chat/completions'
                    or self.headers.get('Authorization') != 'Bearer ' + password):
                # Closing a socket with unread bytes can discard the 403 on Windows.
                size = self.headers.get('Content-Length', '')
                if size.isascii() and size.isdecimal() and len(size) <= 4 and int(size) <= 4096:
                    self.rfile.read(int(size))
                self.send_error(403)
                return
            try:
                size = int(self.headers.get('Content-Length', '0'))
                if not 0 < size <= 32 * 1024 * 1024 or 'Transfer-Encoding' in self.headers:
                    raise ValueError
                raw = self.rfile.read(size)
                payload = json.loads(raw)
                if len(raw) != size or not isinstance(payload, dict) or payload.get('model') != limits.model:
                    raise ValueError
            except (ValueError, RecursionError):
                self.send_error(400)
                return
            if not report['calls'] and 'tools' in payload:
                report['tools'] = [tool['function']['name'] for tool in payload['tools']]
                report['generation'] = {k: payload[k] for k in
                                        ('temperature', 'top_p', 'max_tokens', 'max_completion_tokens', 'seed')
                                        if type(payload.get(k)) in (int, float)}
            # Single-threaded server. Reserve the provider's hard combined input/output
            # bound before sending and never refund missing usage or interrupted streams.
            if finished():
                report['stop'] = 'deadline'
            elif not limits.no_limits and report['calls'] >= limits.calls:
                report['stop'] = 'calls'
            elif not limits.no_limits and report['reservedTokens'] + limits.provider_token_bound > limits.tokens:
                report['stop'] = 'tokens'
            if 'stop' in report:
                self.send_error(429)
                return
            timeout = None if deadline is None else max(.01, deadline - time.monotonic())
            upstream = connection(url.hostname, url.port, timeout=timeout)
            if limits.no_limits:
                upstream.response_class = InterruptibleResponse
            try:
                upstream.connect()
                server.active = upstream.sock
                if finished():
                    report['stop'] = 'deadline'
                    self.send_error(429)
                    return
                report['calls'] += 1
                if not limits.no_limits:
                    report['reservedTokens'] += limits.provider_token_bound
                upstream.request('POST', path, raw, headers)
                with upstream.getresponse() as response:
                    report['responses'].append(response.status)
                    # No redirects, forwarded credentials, cookies or provider headers.
                    self.send_response(response.status)
                    self.send_header('Content-Type', response.headers.get_content_type())
                    self.end_headers()
                    while not finished():
                        chunk = response.read1(16384)
                        if not chunk or finished():
                            break
                        self.wfile.write(chunk)
            except (OSError, HTTPException):
                report['transportError'] = True
            finally:
                server.active = None
                upstream.close()

    with HTTPServer(('127.0.0.1', 0), Handler) as server:
        server.active = None
        server.timeout = .05
        server.handle_error = lambda *_: report.update(transportError=True)

        def serve():
            while not stopped.is_set():
                server.handle_request()

        thread = threading.Thread(target=serve, daemon=True)
        thread.start()
        try:
            yield f'http://127.0.0.1:{server.server_port}/v1', password, deadline
        finally:
            stopped.set()
            active = server.active
            if active:
                try:
                    active.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
            thread.join(timeout=1)
            if thread.is_alive():
                raise RuntimeError('Unconfirmed relay shutdown. Stop the campaign.')
