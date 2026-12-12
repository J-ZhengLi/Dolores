"""Credential-free checks of DD0 live infrastructure. Only numeric loopback fixtures."""
from dataclasses import replace
from http.client import HTTPConnection, RemoteDisconnected
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import threading
import time
import unittest
from urllib.parse import urlsplit

from daily_driver_relay import Limits, relay


LIMITS = Limits('fixture', calls=2, active_seconds=10, wall_seconds=15,
                tokens=2000, provider_token_bound=1000)


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        data = self.rfile.read(int(self.headers['Content-Length']))
        self.server.received.append((self.path, dict(self.headers), data))
        if self.server.status is None:
            return
        self.send_response(self.server.status)
        self.send_header('Content-Type', 'text/event-stream')
        self.send_header('Location', '/redirect')
        self.end_headers()
        self.wfile.write(b'data: [DONE]\n\n')


class RelayTest(unittest.TestCase):
    def setUp(self):
        server = self.server = ThreadingHTTPServer(('127.0.0.1', 0), Fixture)
        server.status = 200
        server.received = []
        self.base = f'http://127.0.0.1:{server.server_port}/api'
        self.report = {}
        threading.Thread(target=server.serve_forever, args=(.02,), daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

    def start(self, limits=LIMITS, seconds=10):
        self.url, self.password, _ = self.enterContext(
            relay(self.base, 'private-key', limits, time.monotonic() + seconds, self.report))

    def post(self, model='fixture', password=None, path='/v1/chat/completions'):
        client = HTTPConnection('127.0.0.1', urlsplit(self.url).port, timeout=3)
        self.addCleanup(client.close)
        raw = json.dumps({'model': model, 'messages': ['private-text']})
        client.request('POST', path, raw, {'Authorization': 'Bearer ' + (password or self.password),
                                           'Cookie': 'private-cookie'})
        with client.getresponse() as response:
            self.assertIsNone(response.getheader('Location'))
            return response.status, response.read()

    def test_invalid_limits_and_endpoints(self):
        for name, value in [('model', ''), ('calls', 0), ('active_seconds', float('inf')),
                            ('wall_seconds', -1), ('tokens', 999), ('provider_token_bound', True)]:
            with self.assertRaises(ValueError):
                replace(LIMITS, **{name: value})
        for base in ('http://example.invalid', 'https://user@example.invalid', self.base + '?key=x'):
            with self.assertRaises(ValueError):
                with relay(base, 'key', LIMITS, time.monotonic() + 1, {}):
                    self.fail()

    def test_forward_only_intended_body_and_count_retry_without_usage(self):
        self.start()
        self.assertEqual(self.post(password='other')[0], 403)
        self.assertEqual(self.post(path='/v1/models')[0], 403)
        self.assertEqual(self.post(model='other')[0], 400)
        self.assertFalse(self.server.received)
        self.server.status = 400
        self.assertEqual(self.post()[0], 400)
        self.server.status = 200
        self.assertEqual(self.post(), (200, b'data: [DONE]\n\n'))
        self.assertEqual(self.post()[0], 429)
        self.assertEqual(len(self.server.received), 2)
        path, headers, body = self.server.received[0]
        self.assertEqual(path, '/api/chat/completions')
        self.assertEqual(headers['Authorization'], 'Bearer private-key')
        self.assertNotIn('Cookie', headers)
        self.assertEqual(json.loads(body), {'model': 'fixture', 'messages': ['private-text']})
        self.assertEqual(self.report, dict(calls=2, responses=[400, 200], reservedTokens=2000, stop='calls'))

    def test_no_redirect_or_token_refund(self):
        self.start(replace(LIMITS, tokens=1999))
        self.server.status = 307
        self.assertEqual(self.post()[0], 307)
        self.assertEqual(self.post()[0], 429)
        self.assertEqual(len(self.server.received), 1)
        self.assertEqual(self.report['stop'], 'tokens')

    def test_disconnect_uses_the_last_call(self):
        self.start(replace(LIMITS, calls=1))
        self.server.status = None
        with self.assertRaises(RemoteDisconnected):
            self.post()
        self.assertEqual(self.post()[0], 429)
        self.assertEqual(len(self.server.received), 1)
        self.assertTrue(self.report['transportError'])
        self.assertEqual(self.report['reservedTokens'], 1000)

    def test_expired_deadline(self):
        self.start(seconds=.1)
        time.sleep(.15)
        self.assertEqual(self.post()[0], 429)
        self.assertFalse(self.server.received)
        self.assertEqual(self.report['stop'], 'deadline')


if __name__ == '__main__':
    unittest.main()
