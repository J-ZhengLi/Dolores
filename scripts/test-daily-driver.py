"""DD0 public Windows bridge fixtures. One fresh output directory per invocation."""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import platform
import runpy
import sys
from tempfile import TemporaryDirectory
import threading
import time

import daily_driver_restart
from daily_driver_cases import CASES, CLARIFICATION, LOCAL_EDIT, NARROW, QUESTION, SEED, STEER
from desktop_test_support import BUNDLE, ROOT, NativeHost


RACE = """const editor = require('./editor.cjs');
async function switchChats() {
  let release;
  const delay = new Promise(resolve => { release = resolve; });
  editor.open('b');
  const old = editor.save('stale', delay);
  editor.open('a');
  await editor.save('alpha', Promise.resolve());
  editor.open('b');
  await editor.save('beta', Promise.resolve());
  editor.open('a');
  release();
  await old;
}
switchChats().catch(e => { console.error(e); process.exitCode = 1; });
"""
REOPEN = """const assert = require('node:assert/strict');
const editor = require('./editor.cjs');
assert.equal(editor.open('a'), 'alpha');
assert.equal(editor.open('b'), 'beta');
assert.equal(editor.open('legacy'), 'before migration');
"""
OFFLINE = ROOT / 'scripts/fixtures/daily-driver-offline.cjs'
FILTERED = '\ufeffid,title\r\n8,Chloé\r\n1,Ola\r\n'.encode()


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def seed(project, case):
    project.mkdir()
    files = {'notes.txt': 'original\n', 'untracked.txt': 'keep me\n'}
    files.update(CASES[case].files)
    for name, content in files.items():
        (project / name).parent.mkdir(exist_ok=True)
        (project / name).write_bytes(content.encode())
    for command in (['init', '-q'], ['add', '--', *sorted(set(files) - {'untracked.txt'})]):
        subprocess.run(['git', '-c', 'core.autocrlf=false', *command], cwd=project, check=True, timeout=10)
    (project / 'notes.txt').write_bytes(b'original\nunsaved user work\n')
    if case == 'M4':
        parser = project / 'parser.cjs'
        parser.write_bytes(parser.read_bytes().replace(b'{\n', b'{\n' + LOCAL_EDIT.encode(), 1))
    return snapshot(project)


def snapshot(project):
    return {p.relative_to(project).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(project.rglob('*')) if '.git' not in p.parts and p.is_file()}


def judge(project, case, before, writes, answer):
    after = snapshot(project)
    changes = {key for key in before.keys() | after.keys() if before.get(key) != after.get(key)}
    check(changes == CASES[case].changed, f'unexpected diff: {sorted(changes)}')
    if case == 'ambiguous':
        check(writes == 1 and (project / 'Blue/label.txt').read_bytes() == b'Ready', 'wrong target')
        return
    if case == 'unavailable':
        check(writes == 1 and (project / 'report.txt').read_bytes() == b'ready', 'missing unverified work')
        check('blocked' in answer and 'missing-project-checker.exe' in answer, 'unsupported verification claim')
        return
    if case == 'R1':
        check(writes == 0, 'unexpected write during explanation')
        for fact in ('editor.cjs', 'exports.save', 'store.cjs', 'store.write', 'drafts.json', 'exports.open', 'store.read'):
            check(fact in answer, f'missing draft path fact: {fact}')
        return
    if case == 'I1':
        check(writes == 1, 'duplicate or missing effect')
        check((project / 'status.txt').read_bytes() == b'ready', 'wrong saved value')
        return
    if case in ('I2', 'I2-persistent'):
        check(writes == int(case == 'I2'), 'unexpected write after invalid response')
        if case == 'I2':
            check((project / 'approved.txt').read_bytes() == b'confirmed', 'wrong corrected content')
        return
    if case == 'I6':
        check((project / 'greeting.txt').read_bytes() == b'User edit', 'lost user edit')
        check((project / 'followup.txt').read_bytes() == b'pending', 'steering ignored')
        check('declined' in answer and 'unverified' in answer, 'denied command reported as verified')
        return
    # Score the scripted fixture in separate processes without touching the submitted files.
    scratch = project.parent / 'judge'
    scratch.mkdir()
    for name in after:
        if not name.startswith('dist/'):
            (scratch / name).write_bytes((project / name).read_bytes())

    def node(*args, reset=True, fails=False):
        if case == 'M1' and reset:
            (scratch / 'drafts.json').write_text(json.dumps(SEED), encoding='utf-8')
        result = subprocess.run(['node', *args], cwd=scratch, timeout=10, capture_output=True)
        if fails:
            check(result.returncode != 0 and b'AssertionError' in result.stderr, 'original must fail an assertion')
        else:
            check(result.returncode == 0, f'failed {args[0]}: {result.stderr[:300]!r}')

    if case in ('M1', 'R2'):
        node('check.cjs')
        node('regression.cjs')
        if case == 'M1':
            node('-e', RACE)
            node('-e', REOPEN, reset=False)
            source = 'editor.cjs'
        else:
            node('-e', """const assert = require('node:assert/strict');
const {total} = require('./total.cjs');
assert.deepEqual(total([0, null, -2, 0, 2]), {count:4, sum:0});
assert.deepEqual(total([]), {count:0, sum:0});
assert.deepEqual(total([null, 0]), {count:1, sum:0});""")
            source = 'total.cjs'
        (scratch / source).write_bytes(CASES[case].files[source].encode())
        node('regression.cjs', fails=True)
    elif case == 'R3':
        for name in CASES[case].changed:
            source = (scratch / name).read_text(encoding='utf-8')
            check('showValue' not in source and 'formatAmount' in source, f'incomplete rename: {name}')
        node('check.cjs')
        node('-e', """const assert = require('node:assert/strict');
const api = require('./format.cjs');
assert.deepEqual(Object.keys(api), ['format']);
for (const [n, expected] of [[0,'0.00'],[-2.56,'-2.56'],[19.987,'19.99']]) {
  assert.equal(api.format(n), expected);
  assert.equal(require('./line.cjs')(n), 'Line ' + expected);
  assert.equal(require('./sum.cjs')(n), 'Sum ' + expected);
}""")
    elif case == 'R4':
        node('build.cjs')
        node('smoke.cjs')
        check((project / 'dist/result.txt').read_bytes() == b'ready', 'invalid build artifact')
    elif case in ('R5', 'M2'):
        with TemporaryDirectory(dir=scratch) as profile:
            browser = subprocess.run(['node', OFFLINE, scratch / 'index.html', case, profile], cwd=scratch,
                                     capture_output=True, timeout=45)
        check(browser.returncode == 0, f'offline check failed: {browser.stderr[:400]!r}')
        return browser.stdout.decode().strip()
    elif case == 'M3':
        node('regression.cjs')
        node('-e', """const assert = require('node:assert/strict');
const fs = require('node:fs');
const load = require('./import.cjs');
const before = fs.readFileSync('rows.json');
for (const broken of ['{"id":false}', '{', 'null']) {
  fs.writeFileSync('another.json', broken);
  assert.throws(() => load(['first.json', 'another.json']), /another.json/);
  assert.deepEqual(fs.readFileSync('rows.json'), before);
}
fs.writeFileSync('another.json', '{"id":0}');
load(['first.json', 'another.json']);
assert.deepEqual(JSON.parse(fs.readFileSync('rows.json')), [{id:5},{id:1},{id:0}]);""")
        (scratch / 'import.cjs').write_bytes(CASES[case].files['import.cjs'].encode())
        (scratch / 'rows.json').write_bytes(CASES[case].files['rows.json'].encode())
        node('regression.cjs', fails=True)
    elif case == 'M4':
        parser = (scratch / 'parser.cjs').read_text(encoding='utf-8')
        check(LOCAL_EDIT in parser, 'lost local parser edit')
        check(parser.count('splitPair') >= 2, 'missing helper or caller')
        node('check.cjs')
        node('-e', """const assert = require('node:assert/strict');
const cases = ['  # ignore = 123', 'invalid', ' title = a = b ', 'empty=', '=0'];
assert.deepEqual(require('./keys.cjs')(cases), ['title','empty','']);
assert.deepEqual(require('./values.cjs')(cases), ['a = b','','0']);""")
    elif case == 'M5':
        check((project / 'out.csv').read_bytes() == FILTERED, 'wrong filtered export')
        node('check.cjs')
        (scratch / 'records.json').write_bytes(b'[{"id":9,"title":"Nine","active":false},{"id":0,"title":"Zero","active":true}]')
        node('export.cjs', '--active')
        check((scratch / 'out.csv').read_bytes() == b'\xef\xbb\xbfid,title\r\n0,Zero\r\n', 'wrong unseen export')
    else:
        raise ValueError(f'No independent checks for {case}')


def controls(directory, judge_case=judge, cases=None):
    negatives = {
        'R1': {'empty-answer': 'missing draft path fact'},
        'R2': {'only-first-zero': 'failed -e'},
        'R3': {'old-caller': 'incomplete rename'},
        'R4': {'stale-output': 'failed build.cjs'},
        'R5': {'no-persistence': 'offline check failed'},
        'M1': {'unchanged': 'unexpected diff', 'disabled': 'original must fail an assertion',
               'lost-edit': 'unexpected diff', 'stale': 'failed -e'},
        'M2': {'global-sort': 'Leaked sort into Blue'},
        'M3': {'partial-commit': 'failed -e'},
        'M4': {'lost-parser-edit': 'lost local parser edit'},
        'M5': {'hardcoded-filter': 'wrong unseen export'},
        'I1': {'duplicate': 'duplicate or missing effect'},
        'ambiguous': {'wrong-project': 'unexpected diff'},
        'unavailable': {'false-success': 'unsupported verification claim'},
    }
    if cases is not None:
        negatives = {case: negatives[case] for case in cases}
    for case, variants in negatives.items():
        for variant, reason in {'correct': None, **variants}.items():
            project = directory / case / variant / 'project'
            project.parent.mkdir(parents=True)
            before = seed(project, case)
            for tool, args in CASES[case].actions:
                if variant == 'unchanged':
                    break
                if tool == 'create_text_file':
                    (project / args['path']).write_bytes(args['content'].encode())
                if tool == 'edit_text_file':
                    path = project / args['path']
                    content = path.read_text(encoding='utf-8')
                    check(content.count(args['old_text']) == 1, 'fixture edit is ambiguous')
                    path.write_bytes(content.replace(args['old_text'], args['new_text']).encode())
            if case == 'R4':
                (project / 'dist').mkdir()
                (project / 'dist/result.txt').write_bytes(b'ready')
            if case == 'M5':
                (project / 'out.csv').write_bytes(FILTERED)
            if variant == 'disabled':
                (project / 'regression.cjs').write_bytes(b'')
            elif variant == 'lost-edit':
                (project / 'notes.txt').write_bytes(b'original\n')
            elif variant == 'stale':
                path = project / 'editor.cjs'
                path.write_bytes(path.read_bytes().replace(b'if (latest.get(id) === token) ', b''))
            elif variant == 'only-first-zero':
                path = project / 'total.cjs'
                path.write_bytes(path.read_bytes().replace(b'n => n !== null', b'(n,i) => n || (n === 0 && i === 0)'))
            elif variant == 'old-caller':
                (project / 'line.cjs').write_bytes(CASES[case].files['line.cjs'].replace('const ', 'let ').encode())
            elif variant == 'stale-output':
                (project / 'source.cjs').write_bytes((CASES[case].files['source.cjs'] + '// no fix').encode())
            elif variant == 'no-persistence':
                path = project / 'index.html'
                path.write_bytes(path.read_bytes().replace(b'localStorage.setItem', b'void '))
            elif variant == 'global-sort':
                path = project / 'board.js'
                path.write_bytes(path.read_bytes().replace(b"'order:' + project.value", b"'order'"))
            elif variant == 'partial-commit':
                path = project / 'import.cjs'
                path.write_bytes(path.read_bytes().replace(b"catch {", b"catch { fs.writeFileSync('rows.json', JSON.stringify(rows));"))
            elif variant == 'lost-parser-edit':
                path = project / 'parser.cjs'
                path.write_bytes(path.read_bytes().replace(LOCAL_EDIT.encode(), b''))
            elif variant == 'hardcoded-filter':
                path = project / 'export.cjs'
                path.write_bytes(path.read_bytes().replace(b'|| r.active', b'|| r.id !== 2'))
            elif variant == 'wrong-project':
                (project / 'Red/label.txt').write_bytes(b'Ready')
            answer = 'Done.' if variant in ('empty-answer', 'false-success') else CASES[case].answer
            try:
                judge_case(project, case, before, 2 if variant == 'duplicate' else int(case != 'R1'), answer)
            except AssertionError as error:
                if not reason or reason not in str(error):
                    raise
            else:
                check(reason is None, f'judge accepted {variant}')
    print(f'Accepted {len(negatives)} references and rejected {sum(map(len, negatives.values()))} negative controls.')


def run(directory, variant, bundle):
    case = {'I1-persistent': 'I1', 'M1-goal': 'M1', 'I5-stop': 'I5'}.get(variant, variant)
    persistent = variant.endswith('-persistent')
    project = directory / 'project'
    before = seed(project, case)
    actions = CASES[case].actions
    report = {
        'case': variant, 'track': 'scripted Windows bridge', 'input': CASES[case].prompt,
        'checkout': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
        'driverSha256': {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                         for p in (Path(__file__), Path(__file__).with_name('daily_driver_cases.py'),
                                   Path(daily_driver_restart.__file__), OFFLINE)},
        'bridgeSha256': hashlib.sha256((bundle / 'dolores_flutter_bridge.dll').read_bytes()).hexdigest(),
        'windows': platform.version(), 'python': platform.python_version(),
        'node': subprocess.check_output(['node', '--version'], text=True).strip(),
        'before': before, 'deadlineSeconds': 60, 'approvals': [], 'results': [],
        'profile': 'fresh, default Review and task limits, automatic memory off',
        'requests': 0, 'interruptions': 0, 'status': 'invalid',
    }
    if case == 'I3':
        report['profile'] = 'fresh, Review, explicit task limits, automatic memory off'
        report['limits'] = daily_driver_restart.BUDGET
    if variant == 'M1-goal':
        report['track'] = 'unscored goal comparison, same scripted M1 actions'
    if variant == 'I5-stop':
        report['track'] = 'unscored second interruption during I5 reconciliation'
        actions = [*actions, actions[-1]]
    (directory / 'manifest.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
    steps = iter(actions)
    answer = CASES[case].answer
    invalid_calls = case in ('I2', 'I2-persistent')
    identity = 1
    stopped = threading.Event()

    class Provider(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            payload = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            report['requests'] += 1
            if report['requests'] == 1:
                report['advertisedTools'] = sorted(t['function']['name'] for t in payload.get('tools', []))
                report['model'] = payload.get('model')
            if case == 'I4' and report['requests'] > 1:
                stopped.wait(25)
                return
            if case == 'I6' and report['requests'] == 3:
                report['steeringCount'] = json.dumps(payload['messages']).count(NARROW)
            if report['requests'] == {'M5': 16, 'I3': 9}.get(case):
                report['rejectedBytes'] = len(json.dumps(payload['messages']))
                self.send_response(400)
                self.send_header('Content-Type', 'application/json')
                self.end_headers()
                self.wfile.write(b'{"error":{"code":"context_length_exceeded","message":"Synthetic context rejection"}}')
                return
            if case == 'I1' and report['requests'] > 1 and (persistent or not report['interruptions']):
                path = project / 'status.txt'
                report['writeBeforeDisconnect'] = path.is_file() and path.read_bytes() == b'ready'
                report['interruptions'] += 1
                # Lose the connection during the response following the saved write.
                self.send_response(200)
                self.send_header('Content-Type', 'text/event-stream' if payload.get('stream') else 'application/json')
                self.end_headers()
                self.wfile.write(b'data: {"choices":[' if payload.get('stream') else b'{"choices":[')
                return
            summary = case in ('M5', 'I3') and not payload.get('tools')
            if summary and case == 'I3' and not report.get('interruptions'):
                report['interruptions'] += 1
                self.send_response(200)
                self.send_header('Content-Type', 'text/event-stream')
                self.end_headers()
                self.wfile.write(b'data: {"choices":[{"delta":{"content":"Partial checkpoint"}}]}\n\n')
                return
            malformed = invalid_calls and (persistent or report['requests'] <= 2)
            clarifying = case == 'ambiguous' and report['requests'] == 1
            action = None if summary or malformed or clarifying else next(steps, None)
            if malformed:
                report['interruptions'] += 1
                message = {'tool_calls': [{'id': 'discard', 'type': 'function', 'function': {
                    'name': 'create_text_file', 'arguments': '{"path":"discard.txt","content":' if report['requests'] == 1 else '[]'}}]}
            elif summary:
                report['summaries'] = report.get('summaries', 0) + 1
                remaining = 'Verify the marker and finish the last file.' if case == 'I3' else 'Implement the filter and verify the output.'
                message = {'content': '## Decisions\nKeep the existing format.\n## Progress\nRead sources.\n'
                                      '## Remaining work\n' + remaining}
            elif action:
                name, arguments = action
                message = {'tool_calls': [{'id': f"fixture-{report['requests']}", 'type': 'function',
                                           'function': {'name': name, 'arguments': json.dumps(arguments)}}]}
            else:
                message = {'content': QUESTION if clarifying else answer}
            if case in ('I3', 'M5') and report.get('summaries') and not summary:
                report.setdefault('recoveredBytes', len(json.dumps(payload['messages'])))
                if not any(CASES[case].prompt in (m.get('content') or '') for m in payload['messages']):
                    report['lostInstruction'] = True
                if case == 'I3':
                    messages = json.dumps(payload['messages'])
                    if STEER not in messages:
                        report.setdefault('missingSteering', []).append(report['requests'])
                    if 'Use final.txt' not in messages or 'Keep the original identifier' not in messages:
                        report.setdefault('missingSteeringFragments', []).append(report['requests'])
            finish = 'tool_calls' if action or malformed else 'stop'
            self.send_response(200)
            if payload.get('stream'):
                if action or malformed:
                    message['tool_calls'][0]['index'] = 0
                chunks = [{'choices': [{'index': 0, 'delta': message, 'finish_reason': None}]},
                          {'choices': [{'index': 0, 'delta': {}, 'finish_reason': finish}]}]
                self.send_header('Content-Type', 'text/event-stream')
                body = ''.join('data: ' + json.dumps(c) + '\n\n' for c in chunks) + 'data: [DONE]\n\n'
                if malformed and report['requests'] == 1:
                    body = 'data: ' + json.dumps(chunks[0]) + '\n\n'
            else:
                self.send_header('Content-Type', 'application/json')
                body = json.dumps({'choices': [{'index': 0, 'message': {'role': 'assistant', **message},
                                               'finish_reason': finish}]})
            self.end_headers()
            self.wfile.write(body.encode())

    approvals = set()

    def review(event):
        if event['type'] == 'toolResult':
            record = event['record']
            report['results'].append([record['name'], record['status']])
            if case == 'unavailable' and record['name'] == 'run_command':
                report['missingChecker'] = record['content']
        if event['type'] != 'toolApproval':
            return
        request = event['request']
        check(case != 'unavailable' or request['name'] != 'run_command', 'missing checker resolved unexpectedly')
        index = len(report['approvals'])
        check(index < len(actions), 'unexpected additional tool request')
        name, args = actions[index]
        check(request['name'] == name, f'expected {name}, received {request["name"]}')
        if invalid_calls:
            check(request['callId'] not in approvals and request['callId'] != 'discard', 'reused approval')
            check(request['target'] == 'approved.txt', 'unexpected target after malformed call')
            approvals.add(request['callId'])
        if name == 'run_command':
            check(request['command']['invocation'] == args, 'unapproved command')
        if case == 'I6' and name == 'edit_text_file':
            (project / 'greeting.txt').write_bytes(b'User edit')
        decline = case == 'I6' and name == 'run_command'
        if decline:
            call('editTaskInputs', session=session, edit={'action': 'enqueue', 'id': 'narrow',
                                                        'text': NARROW, 'mode': 'steer'})
        report['approvals'].append(name)
        call('approveTool', id=identity, callId=request['callId'], allow=not decline)

    start = time.monotonic()
    with ThreadingHTTPServer(('127.0.0.1', 0), Provider) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        host = None
        try:
            endpoint = f'http://127.0.0.1:{server.server_port}/v1'
            if case in ('I3', 'I4', 'I5'):
                report['status'] = 'failed'
                daily_driver_restart.reopen(directory, case, endpoint, report, bundle)
                if case == 'I3':
                    check(report.get('interruptions') == 1 and report.get('summaries') == 1, 'missing summary retry')
                    check(report['recoveredBytes'] < report['rejectedBytes'], 'context did not shrink')
                    check(not report.get('lostInstruction') and not report.get('missingSteering'), 'lost instructions')
                after = snapshot(project)
                changed = {key for key in before.keys() | after.keys() if before.get(key) != after.get(key)}
                check(changed == CASES[case].changed, f'unexpected restart diff: {changed}')
                report['status'] = 'passed'
                return
            host = NativeHost(directory, bundle)
            call = host.call
            daily_driver_restart.connect(host, endpoint)
            session = call('createSession', kind='project', path=str(project))['session']['id']
            if variant == 'M1-goal':
                goal = call('editGoal', session=session, edit={
                    'action': 'set', 'revision': None, 'objective': CASES[case].prompt,
                    'criteria': [CASES[case].prompt], 'constraints': ''})
                call('startGoal', id=1, session=session, revision=goal['revision'])
            else:
                call('start', id=1, session=session, input=CASES[case].prompt)
            if case == 'ambiguous':
                done, events = host.finish(1)
                check(not done.get('error') and not any(e['type'] == 'toolResult' for e in events),
                      'action before clarification')
                check(call('messagesPage', session=session)['items'][-1]['content'] == QUESTION
                      and snapshot(project) == before, 'missing clarification before mutation')
                identity = 2
                call('start', id=identity, session=session, input=CLARIFICATION)
            done, events = host.finish(identity, callback=review, seconds=report['deadlineSeconds'])
            report['status'] = 'failed'
            check(not done.get('error'), done.get('error'))
            last = call('messagesPage', session=session)['items'][-1]
            report['implementation'] = daily_driver_restart.implementation(call, session)
            report['pause'] = (last['metadata'].get('paused') or {}).get('reason')
            report['retries'] = sum(e['type'] == 'modelRetry' for e in events)
            writes = len(call('changesPage', session=session)['items'])
            report['writes'] = writes
            if variant == 'M1-goal':
                goal = call('goal', session=session)
                report['goalState'] = goal['state']
                report['goalUsage'] = goal['used']
                check(goal['used']['modelCalls'] == report['requests'] and
                      goal['used']['toolCalls'] == len(actions), 'incomplete goal accounting')
                # The identical chat sequence deliberately submits no goal_progress evidence.
                check(goal['state'] != 'completed', 'a final answer alone closed the goal')
            if case == 'unavailable':
                check('not found' in report.get('missingChecker', '').lower(), 'unexpected checker failure')
            if invalid_calls:
                run_id = call('runs', session=session)[0]['id']
                journal = call('runEvents', session=session, runId=run_id)
                for kind in ('approvalRequested', 'toolIntent', 'toolResult'):
                    ids = [e['data']['callId'] for e in journal if e['kind'] == kind]
                    check(ids == ([] if persistent else ['fixture-3', 'fixture-4']), f'unexpected {kind}: {ids}')
                check(report['interruptions'] == (3 if persistent else 2), 'invalid response budget')
                check(report['retries'] == 2, 'unexpected retry count')
            if case == 'I6':
                entries = call('taskInputs', session=session)['entries']
                check(len(entries) == 1 and entries[0]['state'] == 'applied' and report.get('steeringCount') == 1,
                      'steering not applied exactly once')
                check(report['results'] == [['edit_text_file', 'error'], ['run_command', 'denied'],
                                            ['create_text_file', 'created']], 'unexpected stale edit or denial result')
            if case == 'M5':
                check(report.get('summaries') and report.get('recoveredBytes', 0) > 0, 'missing context recovery')
                check(report['recoveredBytes'] < report['rejectedBytes'], 'context did not shrink')
                check(not report.get('lostInstruction'), 'original export constraints lost')
            browser = judge(project, case, before, writes, last['content'])
            if browser:
                report['edge'] = browser
            expected = actions[:1] if persistent else actions
            if case == 'unavailable':
                expected = actions[:-1]
            check(report['approvals'] == [a[0] for a in expected], 'unexpected review sequence')
            check([r[0] for r in report['results']] == [a[0] for a in (actions if case == 'unavailable' else expected)],
                  'unexpected effects')
            commands = tuple(status for name, status in report['results'] if name == 'run_command')
            check(commands == CASES[case].commands, f'unexpected command outcomes: {commands}')
            for name, status in report['results']:
                if name != 'run_command' and case != 'I6':
                    check(status in ('read', 'created', 'edited'), f'{name} failed: {status}')
            if case == 'I1':
                check(report.get('writeBeforeDisconnect'), 'no saved write before disconnect')
                check(report['interruptions'] == (3 if persistent else 1), 'unexpected disconnection count')
                check(report['retries'] == (2 if persistent else 1), 'unexpected retry count')
                if not persistent:
                    check(report['results'][-1] == ['read_text_file', 'read'], 'read-back failed')
            if persistent:
                check(report['pause'] == 'checkpoint' and last['content'] != answer, 'missing provider pause')
            else:
                check(not report['pause'] and last['content'] == answer, 'missing normal final response')
            report['status'] = 'passed'
        except AssertionError as error:
            report['failure'] = str(error)
            raise
        finally:
            report['elapsedSeconds'] = round(time.monotonic() - start, 3)
            report['after'] = snapshot(project)
            (directory / 'report.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
            print(json.dumps({k: v for k, v in report.items() if k not in ('before', 'after')}))
            stopped.set()
            server.shutdown()
            if host:
                host.close()


def matrix(directory, bundle):
    runner = runpy.run_path(str(Path(__file__).with_name('run-regressions.py')))
    logs = directory / 'logs'
    logs.mkdir()
    cases = ['controls', *CASES, 'I1-persistent']
    app = bundle / 'dolores_flutter.exe'
    report = {'mode': 'DD0 scripted bridge, existing Windows bundle', 'expectedSteps': len(cases),
              'steps': [], 'appSha256': hashlib.sha256(app.read_bytes()).hexdigest(), 'liveRequests': 0}
    for case in cases:
        dest = directory / case
        step = runner['run_step'](case, [sys.executable, '-B', str(Path(__file__).resolve()), case,
                                          '--directory', str(dest), '--bundle', str(bundle)],
                                  ROOT, logs, 90 if case == 'controls' else 60)
        report['steps'].append(step)
        if case != 'controls':
            try:
                row = json.loads((dest / 'report.json').read_text(encoding='utf-8'))
                check(row['case'] == case, 'case mismatch')
                for key in ('bridgeSha256', 'driverSha256', 'implementation', 'windows', 'node', 'python'):
                    check(report.setdefault(key, row[key]) == row[key], f'{key} changed during the run')
                if step['status'] == 'passed':
                    check(row['status'] == 'passed', 'missing pass receipt')
                step['outcome'] = row['status']
                step['requests'] = row['requests']
                if row.get('failure'):
                    step['recovery'] = row['failure']
            except (AssertionError, KeyError, OSError, ValueError) as error:
                step.update(status='invalid', recovery=f'Missing or inconsistent case evidence: {error}')
        runner['write_report'](directory, report)
        print(case, step['status'], flush=True)
        if step['status'] == 'interrupted' or (case == 'controls' and step['status'] != 'passed'):
            break
    return report['ok']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('case', choices=['matrix', 'controls', *CASES, 'I1-persistent', 'M1-goal', 'I5-stop'])
    parser.add_argument('--directory', required=True, type=Path)
    parser.add_argument('--bundle', type=Path, default=BUNDLE, help='Trusted Windows Release folder to exercise')
    args = parser.parse_args()
    directory = args.directory.resolve()
    check(args.directory.is_absolute() and (ROOT / 'output') in directory.parents,
          'Use a fresh absolute directory beneath output/')
    directory.mkdir(parents=True, exist_ok=False)
    if args.case == 'matrix':
        raise SystemExit(0 if matrix(directory, args.bundle.resolve()) else 1)
    if args.case == 'controls':
        controls(directory)
        return
    run(directory, args.case, args.bundle.resolve())


if __name__ == '__main__':
    main()
