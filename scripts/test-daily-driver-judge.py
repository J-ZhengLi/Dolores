"""Credential-free Windows checks using the cached Docker Desktop Node image."""
import os
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest

from daily_driver_cases import CASES
from daily_driver_judge import NODE_CASES, isolated_judge, public_files
from desktop_test_support import ROOT


DRIVER = runpy.run_path(str(Path(__file__).with_name('test-daily-driver.py')))


class JudgeTests(unittest.TestCase):
    def setUp(self):
        self.directory = Path(self.enterContext(TemporaryDirectory(dir=ROOT / 'output')))

    def test_frozen_controls(self):
        DRIVER['controls'](self.directory, isolated_judge, NODE_CASES)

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
            isolated_judge(project, 'R5', {}, 0, '')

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
