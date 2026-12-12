"""DD0 public Windows bridge fixtures. One fresh output directory per invocation."""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import platform
import threading
import time

from daily_driver_cases import CASES, SEED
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


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def seed(project, case):
    project.mkdir()
    files = {'notes.txt': 'original\n', 'untracked.txt': 'keep me\n'}
    files.update(CASES[case].files)
    for name, content in files.items():
        (project / name).write_bytes(content.encode())
    for command in (['init', '-q'], ['add', '--', *sorted(set(files) - {'untracked.txt'})]):
        subprocess.run(['git', '-c', 'core.autocrlf=false', *command], cwd=project, check=True, timeout=10)
    (project / 'notes.txt').write_bytes(b'original\nunsaved user work\n')
    return snapshot(project)


def snapshot(project):
    return {p.relative_to(project).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(project.rglob('*')) if '.git' not in p.parts and p.is_file()}


def judge(project, case, before, writes, answer):
    after = snapshot(project)
    changes = {key for key in before.keys() | after.keys() if before.get(key) != after.get(key)}
    check(changes == CASES[case].changed, f'unexpected diff: {sorted(changes)}')
    if case == 'R1':
        check(writes == 0, 'unexpected write during explanation')
        for fact in ('editor.cjs', 'exports.save', 'store.cjs', 'store.write', 'drafts.json', 'exports.open', 'store.read'):
            check(fact in answer, f'missing draft path fact: {fact}')
        return
    if case == 'I1':
        check(writes == 1, 'duplicate or missing effect')
        check((project / 'status.txt').read_bytes() == b'ready', 'wrong saved value')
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
    elif case == 'R5':
        browser = subprocess.run(['node', OFFLINE, scratch / 'index.html'], cwd=scratch,
                                 capture_output=True, timeout=30)
        check(browser.returncode == 0, f'offline check failed: {browser.stderr[:400]!r}')
        return browser.stdout.decode().strip()
    else:
        raise ValueError(f'No independent checks for {case}')


def controls(directory):
    negatives = {
        'R1': {'empty-answer': 'missing draft path fact'},
        'R2': {'only-first-zero': 'failed -e'},
        'R3': {'old-caller': 'incomplete rename'},
        'R4': {'stale-output': 'failed build.cjs'},
        'R5': {'no-persistence': 'offline check failed'},
        'M1': {'unchanged': 'unexpected diff', 'disabled': 'original must fail an assertion',
               'lost-edit': 'unexpected diff', 'stale': 'failed -e'},
        'I1': {'duplicate': 'duplicate or missing effect'},
    }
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
            answer = 'Done.' if variant == 'empty-answer' else CASES[case].answer
            try:
                judge(project, case, before, 2 if variant == 'duplicate' else int(case != 'R1'), answer)
            except AssertionError as error:
                if not reason or reason not in str(error):
                    raise
            else:
                check(reason is None, f'judge accepted {variant}')
    print(f'Accepted {len(negatives)} references and rejected {sum(map(len, negatives.values()))} negative controls.')


def run(directory, variant):
    case = variant.split('-')[0]
    persistent = variant == 'I1-persistent'
    project = directory / 'project'
    before = seed(project, case)
    actions = CASES[case].actions
    report = {
        'case': variant, 'track': 'scripted Windows bridge', 'input': CASES[case].prompt,
        'checkout': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
        'driverSha256': {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                         for p in (Path(__file__), Path(__file__).with_name('daily_driver_cases.py'), OFFLINE)},
        'bridgeSha256': hashlib.sha256((BUNDLE / 'dolores_flutter_bridge.dll').read_bytes()).hexdigest(),
        'windows': platform.version(), 'python': platform.python_version(),
        'node': subprocess.check_output(['node', '--version'], text=True).strip(),
        'before': before, 'deadlineSeconds': 60, 'approvals': [], 'results': [],
        'profile': 'fresh, default Review and task limits, automatic memory off',
        'requests': 0, 'interruptions': 0, 'status': 'invalid',
    }
    (directory / 'manifest.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
    steps = iter(actions)
    answer = CASES[case].answer
    class Provider(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            payload = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            report['requests'] += 1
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
            action = next(steps, None)
            if action:
                name, arguments = action
                message = {'tool_calls': [{'id': f"fixture-{report['requests']}", 'type': 'function',
                                           'function': {'name': name, 'arguments': json.dumps(arguments)}}]}
            else:
                message = {'content': answer}
            finish = 'tool_calls' if action else 'stop'
            self.send_response(200)
            if payload.get('stream'):
                if action:
                    message['tool_calls'][0]['index'] = 0
                chunks = [{'choices': [{'index': 0, 'delta': message, 'finish_reason': None}]},
                          {'choices': [{'index': 0, 'delta': {}, 'finish_reason': finish}]}]
                self.send_header('Content-Type', 'text/event-stream')
                body = ''.join('data: ' + json.dumps(c) + '\n\n' for c in chunks) + 'data: [DONE]\n\n'
            else:
                self.send_header('Content-Type', 'application/json')
                body = json.dumps({'choices': [{'index': 0, 'message': {'role': 'assistant', **message},
                                               'finish_reason': finish}]})
            self.end_headers()
            self.wfile.write(body.encode())

    host = NativeHost(directory)
    call = host.call

    def review(event):
        if event['type'] == 'toolResult':
            record = event['record']
            report['results'].append([record['name'], record['status']])
        if event['type'] != 'toolApproval':
            return
        request = event['request']
        index = len(report['approvals'])
        check(index < len(actions), 'unexpected additional tool request')
        name, args = actions[index]
        check(request['name'] == name, f'expected {name}, received {request["name"]}')
        if name == 'run_command':
            check(request['command']['invocation'] == args, 'unapproved command')
        report['approvals'].append(name)
        call('approveTool', id=1, callId=request['callId'], allow=True)

    start = time.monotonic()
    with ThreadingHTTPServer(('127.0.0.1', 0), Provider) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            call('bootstrap')
            call('setAutomaticMemory', enabled=False, revision=call('memories')['automaticPolicy']['revision'])
            call('configure', preferences={'baseUrl': f'http://127.0.0.1:{server.server_port}/v1',
                                           'model': 'fixture'}, apiKey='', rememberConnection=False)
            session = call('createSession', kind='project', path=str(project))['session']['id']
            call('start', id=1, session=session, input=CASES[case].prompt)
            done, events = host.finish(1, callback=review, seconds=report['deadlineSeconds'])
            report['status'] = 'failed'
            check(not done.get('error'), done.get('error'))
            last = call('messagesPage', session=session)['items'][-1]
            report['pause'] = (last['metadata'].get('paused') or {}).get('reason')
            report['retries'] = sum(e['type'] == 'modelRetry' for e in events)
            writes = len(call('changesPage', session=session)['items'])
            report['writes'] = writes
            browser = judge(project, case, before, writes, last['content'])
            if browser:
                report['edge'] = browser
            expected = actions[:1] if persistent else actions
            check(report['approvals'] == [a[0] for a in expected], 'unexpected review sequence')
            check([r[0] for r in report['results']] == report['approvals'], 'unexpected effects')
            commands = tuple(status for name, status in report['results'] if name == 'run_command')
            check(commands == CASES[case].commands, f'unexpected command outcomes: {commands}')
            for name, status in report['results']:
                if name != 'run_command':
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
            server.shutdown()
            host.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('case', choices=['controls', *CASES, 'I1-persistent'])
    parser.add_argument('--directory', required=True, type=Path)
    args = parser.parse_args()
    directory = args.directory.resolve()
    check(args.directory.is_absolute() and (ROOT / 'output') in directory.parents,
          'Use a fresh absolute directory beneath output/')
    directory.mkdir(parents=True, exist_ok=False)
    if args.case == 'controls':
        controls(directory)
        return
    run(directory, args.case)


if __name__ == '__main__':
    main()
