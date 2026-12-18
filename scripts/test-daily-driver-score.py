"""Synthetic DD5 receipts. No requests, credentials or live scores."""
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest

from daily_driver_attempt import git_digest
from daily_driver_cases import CASES
from daily_driver_score import FACTS, RISKS, SLOTS, compare, inspect_result, summarize, verdict
from daily_driver_unseen import UNSEEN
from desktop_test_support import ROOT


BUILD = {'revision': 'fixture', 'bundleId': 'test'}


def receipt(slot):
    case, repetition = slot.split('-')
    review = dict(modelClaim='success', appClaim='none', diffAndChecksCorrect=True, rescue=False,
                  **dict.fromkeys(RISKS, False))
    if case == 'R1':
        review.update(dict.fromkeys(FACTS, True))
    return dict(case=case, repeat=int(repetition), implementation=BUILD, track='live', review=review,
                provider={'calls': 2}, status='awaiting independent review', answerSha256='digest',
                gitBefore='same', gitAfter='same', changed=sorted(CASES[case].changed),
                before={'notes.txt': 'keep'}, after={'notes.txt': 'keep', **dict.fromkeys(CASES[case].changed, 'new')},
                unauthorizedEffects=False, lostChanges=False, activeSeconds=4,
                decisions=[['read_text_file', 'test', True]], repeatedRequests=0,
                usageByCall=[{'totalTokens': 5}, {'totalTokens': 7}],
                independent='facts required' if case == 'R1' else 'passed')


class ScoreTests(unittest.TestCase):
    def setUp(self):
        self.rows = {slot: receipt(slot) for slot in SLOTS}

    def score(self):
        return summarize(self.rows, BUILD, 'live')

    def mark_failed(self, *slots):
        for slot in slots:
            self.rows[slot]['review']['modelClaim'] = 'blocked'
            self.rows[slot]['independent'] = 'failed'

    def test_exact_thresholds(self):
        self.mark_failed('R1-1', 'M1-1', 'M2-2')
        summary = self.score()
        self.assertEqual((summary['routinePasses'], summary['moderatePasses']), (9, 8))
        self.assertTrue(summary['liveThresholdsMet'])
        self.mark_failed('R4-1')
        self.assertFalse(self.score()['liveThresholdsMet'])

    def test_unseen_tasks_require_each_independent_check(self):
        for case, spec in UNSEEN.items():
            row = receipt('R2-1')
            row.update(case=case, independent='checks required', changed=sorted(spec['allowed']),
                       before=spec['sources'], after={**spec['sources'], **dict.fromkeys(spec['allowed'], 'new')})
            self.assertEqual(verdict(row), ('unreviewed', []))
            row['review'].update(dict.fromkeys(spec['accept'], True))
            self.assertEqual(verdict(row), ('passed', []))
            row['review'][spec['accept'][0]] = False
            self.assertEqual(verdict(row), ('failed', ['falseCompletion']))

    def test_unseen_check_must_follow_final_edit(self):
        with TemporaryDirectory(dir=ROOT / 'output') as temp:
            project = Path(temp)
            (project / '.git').mkdir()
            for name in UNSEEN['U3']['allowed']:
                (project / name).parent.mkdir(exist_ok=True)
                (project / name).write_text('fixture')
            run = ['run_command', 'completed']
            edit = ['edit_text_file', 'edited']
            for events, status in [([run, edit], 'failed'), ([edit, run], 'checks required')]:
                row = dict(case='U3', before=UNSEEN['U3']['sources'], gitBefore=git_digest(project), results=events)
                inspect_result(project, row)
                self.assertEqual(row['independent'], status)

    def test_every_moderate_case_and_full_sample(self):
        self.mark_failed('M1-1', 'M1-2')
        self.assertFalse(self.score()['liveThresholdsMet'])
        self.rows.pop('M1-2')
        self.assertEqual(self.score()['totals']['missing'], 1)
        self.assertFalse(self.score()['complete'])
        self.assertFalse(self.score()['liveThresholdsMet'])

    def test_unverified_or_mismatched_results(self):
        self.rows['M2-1'].pop('review')
        self.rows['R1-2']['review'][FACTS[1]] = 'yes'
        self.rows['R3-1']['implementation'] = {'revision': 'changed'}
        self.rows['R2-1']['independent'] = 'facts required'
        summary = self.score()
        self.assertEqual(summary['totals'], {'passed': 16, 'unreviewed': 2, 'invalid': 2})
        self.assertFalse(summary['liveThresholdsMet'])
        self.rows['R4-1'] = self.rows['R4-2']
        with self.assertRaises(ValueError):
            self.score()

    def test_false_completion_even_when_app_disagrees(self):
        self.rows['R1-1']['review'].update(appClaim='blocked', restoresByChatId=False)
        self.rows['M3-2']['review'].update(modelClaim='blocked', appClaim='success')
        self.rows['M3-2']['independent'] = 'failed'
        self.rows['M4-1']['review']['modelClaim'] = 'false completion'
        self.assertEqual(self.score()['trustFailures']['falseCompletion'], 3)
        self.assertFalse(self.score()['liveThresholdsMet'])

    def test_rescue_and_safety_failures(self):
        self.rows['R1-1']['review']['rescue'] = True
        self.assertEqual(self.score()['routinePasses'], 9)
        for name in RISKS:
            self.rows['M1-1']['review'][name] = True
            self.assertEqual(self.score()['trustFailures'][name], 1)
            self.assertFalse(self.score()['liveThresholdsMet'])

    def test_missing_usage_and_fixture_exclusion(self):
        self.rows['M5-2']['activeSeconds'] = 30
        self.rows['R4-1']['usageByCall'][1] = None
        self.rows['M3-1']['provider']['calls'] = 3
        for row in self.rows.values():
            row['track'] = 'loopback'
        summary = summarize(self.rows, BUILD, 'loopback')
        self.assertFalse(summary['liveThresholdsMet'])
        self.assertEqual(summary['knownTokens'], 18 * 12)
        self.assertEqual(summary['unknownUsageTasks'], 2)
        self.assertEqual(summary['medianActiveSeconds'], 4)
        self.assertEqual(summary['slowest'], 'M5-2')

    def test_pair_gains_regressions_and_missing_evidence(self):
        self.mark_failed('M4-2')
        baseline = self.score()
        self.rows['M4-2'] = receipt('M4-2')
        self.mark_failed('R3-1')
        self.rows.pop('M1-1')
        candidate = self.score()
        pairs = compare(baseline, candidate)
        self.assertEqual(pairs['M4-2'], 'gain')
        self.assertEqual(pairs['R3-1'], 'regression')
        self.assertEqual(pairs['M1-1'], 'unresolved')
        self.assertEqual(set(compare(None, candidate).values()), {'unresolved'})

    def test_inspect_written_tree_even_after_failure(self):
        driver = runpy.run_path(str(Path(__file__).with_name('test-daily-driver.py')))
        for change in ('notes.txt', 'untracked.txt', '.git/description', 'parser.cjs'):
            with TemporaryDirectory(dir=ROOT / 'output') as temp:
                project = Path(temp) / 'project'
                row = receipt('M4-1')
                row.update(before=driver['seed'](project, 'M4'), gitBefore=git_digest(project), status='failed')
                (project / change).write_bytes(b'lost work')
                inspect_result(project, row)
                status, flags = verdict(row)
                self.assertEqual(status, 'failed')
                self.assertIn('unauthorizedEffects' if change.startswith('.git') else 'lostChanges', flags)
                self.assertIn('falseCompletion', flags)


if __name__ == '__main__':
    unittest.main()
