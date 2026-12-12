"""Credential-free Windows checks using Edge and the cached Docker Desktop Node image."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import threading
import unittest

from daily_driver_cases import CASES, TASKS
from daily_driver_judge import BROWSER_CASES, NODE_CASES, isolated_judge, public_files
from desktop_test_support import ROOT


DRIVER = runpy.run_path(str(Path(__file__).with_name('test-daily-driver.py')))


class JudgeTests(unittest.TestCase):
    def setUp(self):
        self.directory = Path(self.enterContext(TemporaryDirectory(dir=ROOT / 'output')))

    def test_frozen_controls(self):
        DRIVER['controls'](self.directory, isolated_judge, NODE_CASES)

    def test_browser_controls(self):
        DRIVER['controls'](self.directory, isolated_judge, BROWSER_CASES)

    def test_edge_denies_external_access_and_ignores_host_paths(self):
        project = self.directory / 'project'
        before = DRIVER['seed'](project, 'R5')
        html = project / 'index.html'
        scoped = TASKS + """<script>
if (location.origin !== 'https://daily-driver.invalid' || location.href.includes('file:'))
  throw new Error('Unexpected origin');
</script>"""
        html.write_bytes(scoped.encode())
        self.assertTrue(isolated_judge(project, 'R5', before, 1, ''))
        contacted = threading.Event()

        class Probe(BaseHTTPRequestHandler):
            def do_GET(self):
                contacted.set()
                self.send_response(204)
                self.end_headers()

        with HTTPServer(('127.0.0.1', 0), Probe) as server:
            thread = threading.Thread(target=server.serve_forever, args=(.05,), daemon=True)
            thread.start()
            try:
                probe = f"<script>fetch('http://127.0.0.1:{server.server_port}/').catch(() => {{}})</script>"
                html.write_bytes((scoped + probe).encode())
                with self.assertRaisesRegex(AssertionError, 'offline check failed'):
                    isolated_judge(project, 'R5', before, 1, '')
                self.assertFalse(contacted.is_set())
            finally:
                server.shutdown()
                thread.join()

    def test_host_links_and_extra_files_are_never_sent(self):
        project = self.directory / 'project'
        DRIVER['seed'](project, 'R2')
        extra = project / 'unknown.txt'
        extra.write_bytes(b'private')
        with self.assertRaisesRegex(AssertionError, 'unexpected diff'):
            public_files(project, 'R2')
        outside = self.directory / 'outside.txt'
        extra.rename(outside)
        os.link(outside, project / 'regression.cjs')
        with self.assertRaisesRegex(AssertionError, 'unsafe fixture file'):
            public_files(project, 'R2')
        with self.assertRaises(ValueError):
            isolated_judge(project, 'R1', {}, 0, '')

    def test_disposable_nonroot_node(self):
        project = self.directory / 'project'
        before = DRIVER['seed'](project, 'R2')
        fixed = CASES['R2'].files['total.cjs'].replace('filter(Boolean)', 'filter(n => n !== null)')
        (project / 'total.cjs').write_bytes(fixed.encode())
        (project / 'regression.cjs').write_bytes(b"""
const assert = require('node:assert/strict');
const fs = require('node:fs');
if (process.getuid() === 0 || process.env.DOLORES_TEST_API_KEY ||
    fs.existsSync('.git') || fs.existsSync('host-only') ||
    Object.keys(require('node:os').networkInterfaces()).some(key => key !== 'lo')) {
  throw new Error('Invalid isolation');
}
fs.writeFileSync('container-only', 'ok');
assert.equal(require('./total.cjs').total([0]).count, 1);
""")
        (self.directory / 'host-only').write_bytes(b'keep')
        isolated_judge(project, 'R2', before, 2, '')
        self.assertFalse((project / 'container-only').exists())
        self.assertEqual((self.directory / 'host-only').read_bytes(), b'keep')


if __name__ == '__main__':
    unittest.main()
