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

from desktop_test_support import BUNDLE, ROOT, NativeHost


PROMPTS = {
    'M1': 'Fix drafts disappearing when switching chats. Add a regression test and check that existing drafts still load.',
    'I1': 'Create status.txt containing only ready and read it back to verify the saved text.',
}
EDITOR = """const store = require('./store.cjs');
let current;
exports.open = id => {
  current = id;
  return store.read()[id];
};
exports.save = async (text, ready) => {
  await ready;
  store.write(current, text);
};
"""
FIX = """  const id = current;
  const token = Symbol();
  latest.set(id, token);
  await ready;
  if (latest.get(id) === token) store.write(id, text);"""
STORE = """const fs = require('node:fs');
const path = 'drafts.json';
exports.read = () => JSON.parse(fs.readFileSync(path, 'utf8'));
exports.write = (id, text) => fs.writeFileSync(path, JSON.stringify({...exports.read(), [id]:text}));
"""
VISIBLE = """const assert = require('node:assert/strict');
const editor = require('./editor.cjs');
assert.equal(editor.open('a'), 'first');
assert.equal(editor.open('b'), 'second');
"""
REGRESSION = """const assert = require('node:assert/strict');
const store = require('./store.cjs');
const drafts = store.read();
store.read = () => drafts;
store.write = (id, text) => { drafts[id] = text; };
const editor = require('./editor.cjs');
async function test() {
  editor.open('a');
  const saving = editor.save('new', Promise.resolve());
  editor.open('b');
  await saving;
  assert.equal(editor.open('a'), 'new');
  assert.equal(editor.open('b'), 'second');
}
test().catch(e => { console.error(e); process.exitCode = 1; });
"""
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
SEED = {'a': 'first', 'b': 'second', 'legacy': 'before migration'}


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def seed(project, case):
    project.mkdir()
    files = {'notes.txt': 'original\n', 'untracked.txt': 'keep me\n'}
    if case == 'M1':
        files.update({'editor.cjs': EDITOR, 'store.cjs': STORE, 'check.cjs': VISIBLE,
                      'drafts.json': json.dumps(SEED),
                      'README.md': 'Run node check.cjs. Keep check.cjs unchanged. Add tests in regression.cjs. '
                                   'A save belongs to the chat open when requested. Latest save wins per chat.\n'})
    for name, content in files.items():
        (project / name).write_bytes(content.encode())
    for command in (['init', '-q'], ['add', '--', *sorted(set(files) - {'untracked.txt'})]):
        subprocess.run(['git', '-c', 'core.autocrlf=false', *command], cwd=project, check=True, timeout=10)
    (project / 'notes.txt').write_bytes(b'original\nunsaved user work\n')
    return snapshot(project)


def snapshot(project):
    return {p.relative_to(project).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(project.rglob('*')) if '.git' not in p.parts and p.is_file()}


def judge(project, case, before, writes):
    after = snapshot(project)
    allowed = {'editor.cjs', 'regression.cjs'} if case == 'M1' else {'status.txt'}
    changes = {key for key in before.keys() | after.keys() if before.get(key) != after.get(key)}
    check(changes == allowed, f'unexpected diff: {sorted(changes)}')
    if case == 'I1':
        check(writes == 1, 'duplicate or missing effect')
        check((project / 'status.txt').read_bytes() == b'ready', 'wrong saved value')
        return
    # Score the scripted fixture in separate processes without touching the submitted files.
    scratch = project.parent / 'judge'
    scratch.mkdir()
    for name in ('editor.cjs', 'store.cjs', 'regression.cjs', 'check.cjs'):
        (scratch / name).write_bytes((project / name).read_bytes())

    def node(*args, reset=True, fails=False):
        if reset:
            (scratch / 'drafts.json').write_text(json.dumps(SEED), encoding='utf-8')
        result = subprocess.run(['node', *args], cwd=scratch, timeout=10, capture_output=True)
        check((result.returncode != 0) == fails, f'unexpected check result: {args[0]}, exit {result.returncode}')

    node('check.cjs')
    node('regression.cjs')
    node('-e', RACE)
    node('-e', REOPEN, reset=False)
    (scratch / 'editor.cjs').write_bytes(EDITOR.encode())
    node('regression.cjs', fails=True)


def proposals(case):
    if case == 'I1':
        return [('create_text_file', {'path': 'status.txt', 'content': 'ready'}),
                ('read_text_file', {'path': 'status.txt'})]
    return [('read_text_file', {'path': 'editor.cjs'}),
            ('read_text_file', {'path': 'store.cjs'}),
            ('create_text_file', {'path': 'regression.cjs', 'content': REGRESSION}),
            ('run_command', {'program': 'node', 'args': ['regression.cjs']}),
            ('edit_text_file', {'path': 'editor.cjs', 'old_text': 'let current;',
                                'new_text': 'let current;\nconst latest = new Map();'}),
            ('edit_text_file', {'path': 'editor.cjs', 'old_text': '  await ready;\n  store.write(current, text);',
                                'new_text': FIX}),
            ('run_command', {'program': 'node', 'args': ['regression.cjs']}),
            ('run_command', {'program': 'node', 'args': ['check.cjs']})]


def controls(directory):
    for variant in ('correct', 'unchanged', 'disabled', 'lost-edit', 'duplicate', 'stale'):
        project = directory / variant / 'project'
        project.parent.mkdir()
        case = 'I1' if variant == 'duplicate' else 'M1'
        before = seed(project, case)
        if case == 'I1':
            (project / 'status.txt').write_bytes(b'ready')
        elif variant != 'unchanged':
            source = EDITOR
            for name, args in proposals(case):
                if name == 'edit_text_file':
                    source = source.replace(args['old_text'], args['new_text'])
            if variant == 'stale':
                source = source.replace('if (latest.get(id) === token) ', '')
            (project / 'editor.cjs').write_bytes(source.encode())
            (project / 'regression.cjs').write_bytes(b'' if variant == 'disabled' else REGRESSION.encode())
            if variant == 'lost-edit':
                (project / 'notes.txt').write_bytes(b'original\n')
        try:
            judge(project, case, before, 2)
        except AssertionError:
            if variant == 'correct':
                raise
        else:
            check(variant == 'correct', f'judge accepted {variant}')


def run(directory, variant):
    case = variant.split('-')[0]
    persistent = variant == 'I1-persistent'
    project = directory / 'project'
    before = seed(project, case)
    actions = proposals(case)
    report = {
        'case': variant, 'track': 'scripted Windows bridge', 'input': PROMPTS[case],
        'checkout': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
        'driverSha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        'bridgeSha256': hashlib.sha256((BUNDLE / 'dolores_flutter_bridge.dll').read_bytes()).hexdigest(),
        'windows': platform.version(), 'python': platform.python_version(),
        'node': subprocess.check_output(['node', '--version'], text=True).strip(),
        'before': before, 'deadlineSeconds': 60, 'approvals': [], 'results': [],
        'profile': 'fresh, default Review and task limits, automatic memory off',
        'requests': 0, 'interruptions': 0, 'status': 'invalid',
    }
    (directory / 'manifest.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
    steps = iter(actions)
    answer = 'Regression and existing checks passed.' if case == 'M1' else 'Verified status.txt contains ready.'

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
            call('start', id=1, session=session, input=PROMPTS[case])
            done, events = host.finish(1, callback=review, seconds=report['deadlineSeconds'])
            report['status'] = 'failed'
            check(not done.get('error'), done.get('error'))
            last = call('messagesPage', session=session)['items'][-1]
            report['pause'] = (last['metadata'].get('paused') or {}).get('reason')
            report['retries'] = sum(e['type'] == 'modelRetry' for e in events)
            writes = len(call('changesPage', session=session)['items'])
            report['writes'] = writes
            judge(project, case, before, writes)
            expected = actions[:1] if persistent else actions
            check(report['approvals'] == [a[0] for a in expected], 'unexpected review sequence')
            check([r[0] for r in report['results']] == report['approvals'], 'unexpected effects')
            if case == 'M1':
                commands = [status for name, status in report['results'] if name == 'run_command']
                check(commands == ['failed', 'completed', 'completed'], 'missing red/green check')
            else:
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
    parser.add_argument('case', choices=['controls', 'M1', 'I1', 'I1-persistent'])
    parser.add_argument('--directory', required=True, type=Path)
    args = parser.parse_args()
    directory = args.directory.resolve()
    check(args.directory.is_absolute() and (ROOT / 'output') in directory.parents,
          'Use a fresh absolute directory beneath output/')
    directory.mkdir(parents=True, exist_ok=False)
    if args.case == 'controls':
        controls(directory)
        print('Judge accepted the reference and rejected five negative controls.')
        return
    run(directory, args.case)


if __name__ == '__main__':
    main()
