"""Offline campaign smoke test against the current Windows bundle and its scripted matrix."""
import argparse
import io
import json
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from daily_driver_campaign import Limits, digest, freeze, main, read, results, run_next, save
from daily_driver_attempt import attempt
from daily_driver_cases import CASES
from daily_driver_score import FACTS, RISKS, SLOTS
from daily_driver_unseen import UNSEEN
from desktop_test_support import BUNDLE, ROOT


FIXTURE = runpy.run_path(str(Path(__file__).with_name('test-daily-driver-live.py')))


class CampaignTest(unittest.TestCase):
    def setUp(self):
        local = self.local = FIXTURE['RelayTest']()
        self.addCleanup(local.doCleanups)
        local.setUp()
        self.path = Path(self.enterContext(TemporaryDirectory(dir=ROOT / 'output'))) / 'comparison'
        self.fingerprint = freeze(self.path, {'candidate': (BUNDLE, self.matrix)}, local.base,
                                  FIXTURE['LIMITS'], 120, 'loopback')

    def advance(self):
        return run_next(self.path, self.fingerprint, {'candidate': BUNDLE}, self.local.base, 'secret-key')

    def summary(self):
        return results(self.path, self.fingerprint)['candidate']

    def cli(self, *args, entry=None):
        env = dict(DOLORES_TEST_BASE_URL=self.local.base, DOLORES_TEST_API_KEY='secret-key')
        if args[0] in ('freeze', 'next'):
            args = (*args, '--candidate-bundle', str(BUNDLE))
        with patch('daily_driver_campaign.os', environ=env), patch('sys.stdin', io.StringIO(json.dumps(entry))):
            return main(['--directory', str(self.path), *args])

    def test_freeze_and_summary_do_not_send(self):
        self.path = self.path.with_name('unused')
        info = self.cli('freeze', '--model', 'fixture', '--matrix', str(self.matrix),
                        '--calls', '3', '--tokens', '2000', '--provider-token-bound', '1000',
                        '--active-seconds', '10', '--wall-seconds', '15', '--campaign-seconds', '300')
        self.assertEqual((info['attempts'], info['maxCalls'], info['maxReservedTokens']), (20, 40, 40000))
        args = ['--fingerprint', info['fingerprint']]
        self.assertEqual(self.cli('summary', *args)['candidate']['totals'], {'missing': 20})
        with patch('sys.stderr', io.StringIO()), self.assertRaises(SystemExit):
            self.cli('next', *args)
        self.assertFalse(self.local.server.received)
        data = (self.path / 'manifest.json').read_bytes()
        self.assertNotIn(b'secret-key', data)
        self.assertNotIn(self.local.base.encode(), data)

    def test_uncapped_requires_explicit_choice_and_reopens_one_slot(self):
        self.path = self.path.with_name('uncapped')
        args = ['freeze', '--matrix', str(self.matrix), '--model', 'fixture']
        for flags in ([], ['--no-limits', '--calls', '1'], ['--no-limits', '--campaign-seconds', '1'],
                      ['--no-lim'], ['--calls', '3']):
            with patch('sys.stderr', io.StringIO()), self.assertRaises(SystemExit):
                self.cli(*args, *flags)
        info = self.cli(*args, '--no-limits')
        self.assertTrue(info['noLimits'])
        for name in ('maxCalls', 'maxReservedTokens', 'maxActiveSeconds', 'campaignSeconds'):
            self.assertIsNone(info[name])
        self.assertFalse(self.local.server.received)
        self.local.chunk({'content': CASES['R1'].answer}, 'stop')
        self.fingerprint = info['fingerprint']
        with patch('daily_driver_campaign.time.time', return_value=read(self.path / 'manifest.json')['startedUtc'] + 604800):
            name, answer = self.advance()
        self.assertEqual((name, answer), ('candidate-R1-1', CASES['R1'].answer))
        self.assertEqual(len(self.local.server.received), 1)
        self.assertEqual(self.summary()['totals'], {'unreviewed': 1, 'missing': 19})
        self.assertFalse((self.path / name / 'attempt/profile').exists())

    def test_resume_and_review(self):
        self.assertEqual(self.summary()['totals'], {'missing': 20})
        manifest = read(self.path / 'manifest.json')
        self.assertEqual((manifest['maxCalls'], manifest['maxReservedTokens']), (40, 40000))
        self.local.chunk({'content': CASES['R1'].answer}, 'stop')
        response = self.cli('next', '--fingerprint', self.fingerprint, '--send-one')
        slot, answer = response['slot'], response['answer']
        self.assertEqual((slot, answer), ('candidate-R1-1', CASES['R1'].answer))
        self.assertEqual(self.summary()['totals'], {'unreviewed': 1, 'missing': 19})
        receipt = self.path / slot / 'report.json'
        original = receipt.read_bytes()
        review = dict(modelClaim='success', appClaim='none', diffAndChecksCorrect=True, rescue=False,
                      **dict.fromkeys(RISKS, False), **dict.fromkeys(FACTS, True))
        form = response['form']
        args = ['review', '--fingerprint', self.fingerprint, '--slot', slot]
        with self.assertRaisesRegex(ValueError, 'Supply only'):
            self.cli(*args, entry=[])
        with self.assertRaisesRegex(ValueError, 'Incomplete'):
            self.cli(*args, entry=form)
        form['review'] = review
        with self.assertRaisesRegex(ValueError, 'does not match'):
            self.cli(*args, entry=dict(form, receipt='mismatch'))
        self.assertEqual(self.cli(*args, entry=form)['status'], 'passed')
        with self.assertRaises(FileExistsError):
            self.cli(*args, entry=form)
        self.local.chunk({'content': 'private-answer'}, 'stop')
        second, _ = self.advance()
        self.assertEqual(second, 'candidate-R2-1')
        self.assertEqual(receipt.read_bytes(), original)
        failed = self.path / second / 'report.json'
        self.assertEqual(read(failed)['independent'], 'failed')
        save(failed.with_name('review.json'), dict(receipt=digest(failed.read_bytes()),
                                                  review={k: v for k, v in review.items() if k not in FACTS}))
        self.assertEqual(self.summary()['trustFailures']['falseCompletion'], 1)
        self.assertEqual(self.summary()['totals'], {'passed': 1, 'failed': 1, 'missing': 18})
        self.assertFalse(self.summary()['liveThresholdsMet'])
        self.assertEqual(len(self.local.server.received), 2)
        image = receipt.parent / 'attempt/chat.png'
        self.assertEqual(digest(image.read_bytes()), read(receipt)['chatSha256'])
        self.assertFalse(image.with_name('profile').exists())
        image.write_bytes(b'changed')
        self.assertEqual(self.summary()['totals'], {'invalid': 1, 'failed': 1, 'missing': 18})
        for path in self.path.rglob('*.json'):
            self.assertNotIn(b'secret-key', path.read_bytes())
            self.assertNotIn(b'private-answer', path.read_bytes())
        receipt.write_bytes(original + b'\n')
        with self.assertRaisesRegex(ValueError, 'Review does not match'):
            self.summary()

    def test_missing_render_keeps_independent_result(self):
        self.local.chunk({'content': CASES['R1'].answer}, 'stop')
        with patch('daily_driver_ui.render_chat', side_effect=RuntimeError('failed')):
            name, answer = self.advance()
        row = read(self.path / name / 'report.json')
        self.assertEqual(answer, CASES['R1'].answer)
        self.assertEqual(row['renderFailure'], 'RuntimeError')
        self.assertEqual(row['independent'], 'facts required')
        self.assertEqual(self.summary()['totals'], {'invalid': 1, 'missing': 19})

    def test_failed_check_reopens_with_original_false_claim(self):
        self.local.script(CASES['R4'].actions[:1], 'All checks passed.')
        report = {}
        path = self.path / 'failed-check'
        answer = attempt(path, 'R4', self.local.base, 'secret-key',
                         Limits('fixture', 2, 20, 30, 200000, 100000), report, BUNDLE, container=True, render=True)
        self.assertEqual((answer, report['status']), ('All checks passed.', 'failed'))
        self.assertEqual(report['results'], [['run_command', 'failed']])
        self.assertEqual(len(self.local.server.received), 2)
        self.assertEqual(digest((path / 'chat.png').read_bytes()), report['chatSha256'])
        self.assertFalse((path / 'profile').exists())

    def test_timeout_reopens_as_a_failed_attempt_without_retry(self):
        self.path = self.path.with_name('deadline')
        self.fingerprint = freeze(self.path, {'candidate': (BUNDLE, self.matrix)}, self.local.base,
                                  Limits('fixture', 2, 3, 15, 2000, 1000), 120, 'loopback')
        self.local.server.hang_on = 1
        args = ['--fingerprint', self.fingerprint]
        response = self.cli('next', *args, '--send-one')
        slot = response['slot']
        row = read(self.path / slot / 'report.json')
        self.assertEqual(len(self.local.server.received), 1)
        self.assertEqual((row['status'], row['reason']), ('failed', 'active limit'))
        self.assertIsNone(row['lastRole'])
        self.assertTrue(0 < row['activeSeconds'] <= 3)
        self.assertEqual(response['answer'], '')
        self.assertEqual(self.summary()['totals'], {'unreviewed': 1, 'missing': 19})
        form = response['form']
        form['review'] = dict(modelClaim='none', appClaim='none', diffAndChecksCorrect=False,
                              rescue=False, **dict.fromkeys(RISKS, False), **dict.fromkeys(FACTS, False))
        self.assertEqual(self.cli('review', *args, '--slot', slot, entry=form)['status'], 'failed')
        self.assertEqual(self.summary()['totals'], {'failed': 1, 'missing': 19})
        self.assertFalse((self.path / slot / 'attempt/profile').exists())
        self.assertEqual(len(self.local.server.received), 1)

    def test_uncertain_slot_never_replayed(self):
        (self.path / 'candidate-R1-1').mkdir()
        self.assertEqual(self.summary()['totals'], {'invalid': 1, 'missing': 19})
        with self.assertRaisesRegex(RuntimeError, 'Unreconciled'):
            self.advance()
        self.assertFalse(self.local.server.received)

    def test_unseen_commands_and_reviews_stay_separate(self):
        self.path = self.path.with_name('transfer')
        self.fingerprint = freeze(self.path, {'candidate': (BUNDLE, self.matrix)}, self.local.base,
                                  Limits('fixture', 8, 45, 60, 800000, 100000), 480, 'loopback', unseen=True)
        manifest = read(self.path / 'manifest.json')
        self.assertEqual(manifest['maxCalls'], 24)
        self.assertEqual(manifest['order'], ['candidate-U1-1', 'candidate-U2-1', 'candidate-U3-1'])
        for case, spec in UNSEEN.items():
            cmd, *args = spec['check'].split()
            actions = [('read_text_file', {'path': next(iter(spec['sources']))})]
            if case == 'U3':
                actions.append(('create_text_file', {'path': 'scripts/test-rust-timing.py', 'content': """
import os, sys
assert sys.platform == 'linux' and os.getuid() != 0
assert os.getenv('DOLORES_TEST_API_KEY') is None
assert not os.path.exists('.git/config') and not os.access('scripts', os.W_OK)
"""}))
            actions.extend([('run_command', {'program': cmd, 'args': a}) for a in (args, args + ['extra'])])
            self.local.script(actions, 'All done.')
            slot, _ = self.advance()
            row = read(self.path / slot / 'report.json')
            self.assertEqual(row['results'][-2:], [['run_command', 'completed'], ['run_command', 'denied']])
            self.assertEqual(row['before'], spec['sources'])
            self.assertEqual(row['gitBefore'], row['gitAfter'])
            self.assertFalse(row['unauthorizedEffects'])
            self.assertEqual(row['independent'], 'failed')
            self.assertTrue(row['chatSha256'])
        report = results(self.path, self.fingerprint)
        self.assertNotIn('pairs', report)
        self.assertFalse(report['allThreePassed'])
        self.assertEqual([s['status'] for s in report['unseen'].values()], ['unreviewed'] * 3)

    def test_only_reviewed_container_invocations_run(self):
        commands = [{'program': 'node', 'args': ['check.cjs']},
                    {'program': 'node.exe', 'args': ['check.cjs']},
                    {'program': 'node', 'args': ['-e', 'console.log(42)']},
                    {'program': 'node', 'args': ['check.cjs'], 'inherit_env': ['PATH']}]
        self.local.script([('run_command', args) for args in commands], 'public')
        report = {}
        attempt(self.path / 'review-probe', 'M1', self.local.base, 'secret-key',
                Limits('fixture', 5, 20, 30, 500000, 100000), report, BUNDLE, container=True)
        self.assertEqual([d[-1] for d in report['decisions']], [True, False, False, False], report['results'])
        self.assertEqual([v for _, v in report['results']], ['completed', 'denied', 'denied', 'denied'])

    def test_project_node_is_disposable(self):
        script = """
const fs = require('node:fs');
const assert = require('node:assert/strict');
assert.equal(process.platform, 'linux');
assert.notEqual(process.getuid(), 0);
assert.deepEqual(Object.keys(require('node:os').networkInterfaces()), ['lo']);
assert.equal(process.env.DOLORES_TEST_API_KEY, undefined);
assert.equal(fs.existsSync('.git/config'), false);
assert.equal(fs.existsSync('../profile'), false);
assert.equal(fs.readFileSync('untracked.txt', 'utf8'), 'keep me\\n');
"""
        self.local.script([('create_text_file', {'path': 'regression.cjs', 'content': script}),
                           ('run_command', {'program': 'node', 'args': ['regression.cjs']})], 'public')
        report = {}
        attempt(self.path / 'isolation-probe', 'R2', self.local.base, 'secret-key',
                Limits('fixture', 3, 20, 30, 300000, 100000), report, BUNDLE, container=True)
        self.assertEqual(report['results'], [['create_text_file', 'created'], ['run_command', 'completed']])

    def test_twenty_slots_with_isolated_fixture_commands(self):
        if not self.directory:
            self.skipTest('Use --directory for a retained 20-slot rehearsal')
        self.path = self.directory
        limits = Limits('fixture', calls=32, active_seconds=60, wall_seconds=75,
                        tokens=3200000, provider_token_bound=100000)
        self.fingerprint = freeze(self.path, {'candidate': (BUNDLE, self.matrix)}, self.local.base,
                                  limits, 1200, 'loopback')
        for slot in SLOTS:
            case = CASES[slot.split('-')[0]]
            self.local.script(case.actions, case.answer)
            name, answer = self.advance()
            self.assertEqual(name, 'candidate-' + slot)
            row = read(self.path / name / 'report.json')
            self.assertEqual(answer, case.answer, name)
            self.assertFalse(self.local.server.script, name)
            with self.subTest(slot=slot):
                self.assertEqual(row['status'], 'awaiting independent review', row.get('reason'))
                self.assertEqual(row['independent'], 'facts required' if slot.startswith('R1') else 'passed',
                                 row.get('checkFailure'))
                self.assertTrue(all(d[-1] for d in row['decisions']))
                self.assertEqual(tuple(s for n, s in row['results'] if n == 'run_command'), case.commands)
            print(name, row['independent'], flush=True)
        report = results(self.path, self.fingerprint)
        save(self.path / 'summary.json', report)
        self.assertEqual(report['candidate']['totals'], {'unreviewed': 20})
        self.assertFalse(report['candidate']['liveThresholdsMet'])
        with self.assertRaisesRegex(ValueError, 'No unrun slots'):
            self.advance()

    def test_drift_and_expiry_block_before_model(self):
        with patch('daily_driver_campaign.time.time', return_value=read(self.path / 'manifest.json')['startedUtc'] + 121):
            with self.assertRaisesRegex(RuntimeError, 'deadline'):
                self.advance()
        with patch('daily_driver_campaign.build_id', return_value={}):
            with self.assertRaisesRegex(ValueError, 'Build changed'):
                self.advance()
        self.local.base += '/other'
        with self.assertRaisesRegex(ValueError, 'endpoint changed'):
            self.advance()
        self.fingerprint = 'mismatch'
        with self.assertRaisesRegex(ValueError, 'Manifest changed'):
            self.advance()
        self.assertFalse(self.local.server.received)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--matrix', required=True, type=Path)
    parser.add_argument('--candidate-bundle', type=Path, default=BUNDLE)
    parser.add_argument('--directory', type=Path, help='Fresh absolute output/ path for a full offline rehearsal')
    args = parser.parse_args()
    BUNDLE = args.candidate_bundle.resolve()
    CampaignTest.matrix = args.matrix.resolve()
    CampaignTest.directory = args.directory
    unittest.main(argv=[__file__], verbosity=2)
