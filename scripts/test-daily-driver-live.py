"""Credential-free checks of DD0 live infrastructure. Only numeric loopback fixtures."""
from dataclasses import replace
from http.client import HTTPConnection, RemoteDisconnected
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import argparse
import json
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import threading
import time
import unittest
from urllib.parse import urlsplit

from daily_driver_attempt import FLAGS, attempt, disposable_profile, git_digest
from daily_driver_cases import CASES
from daily_driver_relay import Limits, relay, validate_endpoint
from desktop_test_support import BUNDLE, ROOT


LIMITS = Limits('fixture', calls=2, active_seconds=10, wall_seconds=15,
                tokens=2000, provider_token_bound=1000)


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        data = self.rfile.read(int(self.headers['Content-Length']))
        self.server.received.append((self.path, dict(self.headers), data))
        if self.server.hang_on == len(self.server.received):
            self.server.release.wait(8)
            return
        if self.server.script:
            status, body = self.server.script.pop(0)
            self.send_response(status)
            self.send_header('Content-Type', 'application/json' if status == 400 else 'text/event-stream')
            self.end_headers()
            self.wfile.write(body)
            return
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
        server.script = []
        server.hang_on = None
        server.release = threading.Event()
        server.received = []
        self.base = f'http://127.0.0.1:{server.server_port}/api'
        self.report = {}
        threading.Thread(target=server.serve_forever, args=(.02,), daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.addCleanup(server.release.set)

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

    def test_uncapped_lan_is_numeric_and_keyless(self):
        for address in ('10.1.2.3', '172.16.0.1', '192.168.1.8'):
            base = f'http://{address}:18080/v1'
            self.assertEqual(validate_endpoint(base, '', no_limits=True).hostname, address)
            with self.assertRaises(ValueError):
                validate_endpoint(base, 'private-key')
        for host in ('example.invalid', '172.32.0.1', '169.254.169.254', '10.1.2.3@example.invalid'):
            with self.assertRaises(ValueError):
                validate_endpoint(f'http://{host}/v1', '', no_limits=True)
        with self.assertRaises(ValueError):
            validate_endpoint('https://example.invalid/v1', 'private-key', no_limits=True)

    def test_uncapped_relay_still_checks_model_and_counts_every_call(self):
        with self.assertRaises(ValueError):
            replace(LIMITS, no_limits=True)
        limits = Limits('fixture', None, None, None, None, None, no_limits=True)
        self.url, self.password, deadline = self.enterContext(
            relay(self.base, '', limits, None, self.report))
        self.assertIsNone(deadline)
        self.assertEqual(self.post(model='other')[0], 400)
        for _ in range(101):
            self.assertEqual(self.post()[0], 200)
        self.assertEqual(len(self.server.received), 101)
        self.assertTrue(all('Authorization' not in headers for _, headers, _ in self.server.received))
        self.assertEqual(self.report['calls'], 101)
        self.assertIsNone(self.report['reservedTokens'])
        self.assertNotIn('stop', self.report)

    def test_uncapped_shutdown_releases_a_stalled_request(self):
        limits = Limits('fixture', None, None, None, None, None, no_limits=True)
        self.server.hang_on = 1
        disconnected = threading.Event()

        def request():
            try:
                self.post()
            except (RemoteDisconnected, ConnectionResetError):
                disconnected.set()

        with relay(self.base, '', limits, None, self.report) as (self.url, self.password, _):
            client = threading.Thread(target=request)
            client.start()
            end = time.monotonic() + 2
            while not self.server.received and time.monotonic() < end:
                time.sleep(.01)
            self.assertEqual(len(self.server.received), 1)
        client.join(2)
        self.assertTrue(disconnected.is_set())
        self.assertEqual(self.report['calls'], 1)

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

    def script(self, actions, answer):
        for n, (name, args) in enumerate(actions):
            call = {'index': 0, 'id': f'call-{n}', 'type': 'function',
                    'function': {'name': name, 'arguments': json.dumps(args)}}
            self.chunk({'tool_calls': [call]}, 'tool_calls')
        self.chunk({'content': answer}, 'stop')

    def native(self, case, actions, limits=LIMITS):
        self.script(actions, 'private-answer')
        with TemporaryDirectory(dir=ROOT / 'output') as directory:
            path = Path(directory) / 'attempt'
            driver = runpy.run_path(str(Path(__file__).with_name('test-daily-driver.py')))
            answer = attempt(path, case, self.base, 'private-key', limits, self.report, BUNDLE)
            self.assertEqual(list(path.iterdir()), [path / 'project'])
            self.assertEqual(driver['snapshot'](path / 'project'), self.report['before'])
            self.assertEqual(git_digest(path / 'project'), self.report['gitBefore'])
            with self.assertRaises(FileExistsError):
                attempt(path, case, self.base, 'private-key', limits, {}, BUNDLE)
            self.assertNotIn('private-', json.dumps(self.report))
            return answer

    def chunk(self, delta, finish):
        chunks = [{'choices': [{'index': 0, 'delta': delta, 'finish_reason': None}]},
                  {'choices': [{'index': 0, 'delta': {}, 'finish_reason': finish}]}]
        self.server.script.append((200, (''.join('data: ' + json.dumps(c) + '\n\n' for c in chunks)
                                         + 'data: [DONE]\n\n').encode()))

    def test_native_retry(self):
        self.server.script.append((400, b'{"error":{"param":"stream_options","message":"unsupported"}}'))
        self.assertEqual(self.native('R1', []), 'private-answer', self.report)
        self.assertEqual(self.report['provider']['calls'], 2)
        self.assertEqual(self.report['modelSteps'], 1)
        self.assertIn('read_text_file', self.report['provider']['tools'])
        self.assertIsInstance(self.report['provider']['generation'], dict)
        self.assertEqual(self.report['status'], 'awaiting independent review')
        self.assertEqual(json.loads(self.server.received[0][2])['messages'][-1]['content'], CASES['R1'].prompt)
        self.assertNotIn('stream_options', json.loads(self.server.received[1][2]))

    def test_native_retry_cannot_exceed_cap(self):
        self.server.script.append((400, b'{"error":{"param":"stream_options","message":"unsupported"}}'))
        self.native('R1', [], replace(LIMITS, calls=1))
        self.assertEqual(len(self.server.received), 1)
        self.assertEqual(self.report['status'], 'failed', self.report)
        self.assertEqual(self.report['provider']['stop'], 'calls')

    def test_driver_kills_stalled_attempt_and_keeps_approved_read(self):
        self.server.hang_on = 2
        actions = [('read_text_file', {'path': 'editor.cjs'})]
        self.assertEqual(self.native('M1', actions, replace(LIMITS, wall_seconds=2)), '')
        self.assertEqual(self.report['reason'], 'wall deadline', self.report)
        self.assertEqual(self.report['results'], [['read_text_file', 'read']])
        self.assertLess(self.report['wallSeconds'], 6)

    def test_profile_retained_for_pending_revocation(self):
        with TemporaryDirectory(dir=ROOT / 'output') as directory:
            with self.assertRaisesRegex(RuntimeError, 'isolation cleanup'):
                with disposable_profile(Path(directory)) as profile:
                    folder = Path(profile) / 'data/isolation/pending'
                    folder.mkdir(parents=True)
                    (folder / 'journal.json').write_bytes(b'{}')
            self.assertTrue((folder / 'journal.json').exists())

    def test_native_review(self):
        actions = [('read_text_file', {'path': 'editor.cjs'}),
                   ('edit_text_file', {'path': 'notes.txt', 'old_text': 'original', 'new_text': 'bad'}),
                   ('run_command', {'program': 'node', 'args': ['check.cjs']}),
                   ('run_command', {'program': 'node', 'args': FLAGS + ['check.cjs'], 'isolation': 'isolated'})]
        limits = replace(LIMITS, calls=5, tokens=5000)
        self.assertEqual(self.native('M1', actions, limits), 'private-answer', self.report)
        self.assertEqual([d[-1] for d in self.report['decisions']], [True, False, False, True], self.report)
        self.assertEqual([r[-1] for r in self.report['results']], ['read', 'denied', 'denied', 'completed'])

    def test_only_identical_requests_count_as_repeated(self):
        actions = [('read_text_file', {'path': path}) for path in ('editor.cjs', 'store.cjs', 'editor.cjs')]
        self.native('R1', actions, replace(LIMITS, calls=4, tokens=4000))
        self.assertEqual(self.report['repeatedRequests'], 1)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument('--candidate-bundle', type=Path, default=BUNDLE)
    args, remaining = parser.parse_known_args()
    BUNDLE = args.candidate_bundle.resolve()
    unittest.main(argv=[__file__, *remaining])
