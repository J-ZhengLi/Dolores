"""Owned Windows C ABI fixture; public bundles, loopback model, no real accounts."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
from desktop_test_support import NativeHost

parser = argparse.ArgumentParser()
parser.add_argument('--directory', type=Path, required=True)
parser.add_argument('--sources', type=Path, required=True, help='Explicit directory containing the pinned public corpus archives; never downloaded by this fixture.')
parser.add_argument('--bash', type=Path, help='Explicit Git Bash executable for the upstream shell-script fixture.')
parser.add_argument('--browser-adapter', type=Path, help='Explicit installed Playwright adapter for the browser workflows.')
args = parser.parse_args()
if args.bash is not None:
    args.bash = args.bash.resolve(strict=True)
    assert args.bash.name.lower() == 'bash.exe'
directory = args.directory.resolve()
assert directory.is_relative_to(ROOT / 'output') and not directory.exists()
directory.mkdir(parents=True)
project = directory / 'project'
project.mkdir()
corpus = json.loads((ROOT / 'adapters/plugins/corpus.json').read_text())['packages']
sources = args.sources.resolve()
assert sources.is_dir()
requests, results, provider_errors = [], [], []
operations = [
    {'operation': 'list', 'namespace': 'superpowers'},
    {'operation': 'skill', 'skill': 'superpowers:using-superpowers'},
    {'operation': 'resource', 'skill': 'superpowers:using-superpowers', 'path': 'references/codex-tools.md'},
    {'operation': 'skill', 'skill': 'build-web-apps:shadcn'},
]
stage, serial = 0, 0
workflow = None


class Workflow:
    """A deterministic provider scenario for native tool routing and effects."""
    def __init__(self, steps, missing_tool=None):
        self.steps = iter(steps)
        self.next = next(self.steps, None)
        self.awaiting = None
        self.receipts = []
        self.missing_tool = missing_tool
        self.child_steps = None

    def reply(self, messages, tools):
        if self.missing_tool is not None:
            assert self.missing_tool not in tools
        if self.awaiting is not None:
            previous = next(message for message in reversed(messages) if message['role'] == 'tool')
            result = json.loads(previous['content'])
            self.awaiting(result)
            self.receipts.append(result)
            self.awaiting = None
        if self.next is None:
            return []
        name, arguments, check = self.next
        if name not in tools:
            return [('discover_tools', {'names': [name]})]
        if callable(arguments):
            arguments = arguments(self.receipts)
        self.awaiting = check
        self.next = next(self.steps, None)
        return [(name, arguments)]


def expects(key, value):
    def check(result):
        assert result[key] == value, result
    return check


def skill(name, path):
    return ('read_plugin_skill', {'operation': 'skill', 'skill': name}, expects('path', path))


def resource(name, path, expected):
    return ('read_plugin_skill', {'operation': 'resource', 'skill': name, 'path': path},
            expects('path', expected))


def create(path, content):
    return ('create_text_file', {'path': path, 'content': content}, None)


def run_python(*args, exit_code):
    def check(result):
        assert result['exitCode'] == exit_code and result['cleanupComplete'], result
    return ('run_command', {'program': sys.executable, 'args': list(args), 'timeout_seconds': 10}, check)

class Provider(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_GET(self):
        if self.path != '/interaction':
            self.send_error(404)
            return
        html = b"""<!doctype html><meta charset="utf-8"><title>Fixture contact form</title>
             <h1>Contact form</h1><button onclick="document.getElementById('status').textContent='Saved'">
             Save</button><p id="status">Ready</p>"""
        self.send_response(200)
        self.send_header('Content-Type', 'text/html; charset=utf-8')
        self.end_headers()
        self.wfile.write(html)
    def do_POST(self):
        global stage, serial
        try:
            body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            requests.append(body)
            assert 'Installed plugin skills are available' in body['messages'][0]['content']
            tools = [tool['function']['name'] for tool in body.get('tools', [])]
            serial += 1
            calls = []
            if workflow is not None:
                selected = workflow
                if workflow.child_steps is not None and any(
                    message['role'] == 'user' and message['content'].startswith('Child goal:\n')
                    for message in body['messages']
                ):
                    selected = workflow.child_steps
                calls = selected.reply(body['messages'], tools)
            elif 'read_plugin_skill' not in tools:
                calls = [('discover_tools', {'names': ['read_plugin_skill']})]
            else:
                previous = next((message for message in reversed(body['messages']) if message['role'] == 'tool'), None)
                if previous:
                    try:
                        parsed = json.loads(previous['content'])
                        if parsed.get('installation') or parsed.get('items'):
                            results.append(parsed)
                    except (ValueError, AttributeError):
                        pass
                if stage < len(operations):
                    calls = [('read_plugin_skill', operations[stage])]
                    stage += 1
            delta = {'tool_calls': [{'index': i, 'id': f'public-{serial}-{i}', 'type': 'function', 'function': {'name': name, 'arguments': json.dumps(arguments)}} for i, (name, arguments) in enumerate(calls)]} if calls else {'content': 'WORKFLOW_FIXTURE_COMPLETED' if workflow is not None else 'PUBLIC_COMPLETED: pinned bundled skills and resources were read; no scripts executed.'}
            self.send_response(200)
            self.send_header('Content-Type', 'text/event-stream')
            self.end_headers()
            for delta, reason in ((delta, None), ({}, 'tool_calls' if calls else 'stop')):
                self.wfile.write(('data: ' + json.dumps({'choices': [{'delta': delta, 'finish_reason': reason}]}) + '\n\n').encode())
            self.wfile.write(b'data: [DONE]\n\n')
        except Exception as error:
            provider_errors.append(repr(error))
            raise

provider = ThreadingHTTPServer(('127.0.0.1', 0), Provider)
threading.Thread(target=provider.serve_forever, daemon=True).start()
host = NativeHost(directory)
session = ''
def call(action, **fields):
    return host.call('pluginBundles', session=session, scope='global', request={'action': action, **fields})
def install(package):
    job = call('inspect', ecosystem=package['ecosystem'], source={'kind': 'archive', 'path': str(sources / package['file']), 'digest': package['sha256'], 'subdirectory': None})

    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        status = call('poll', id=job['id'])
        if not status['running']:
            assert status['error'] is None, status
            assert status['review']['snapshot']['digest'] == package['contentDigest']
            installed = call('install', token=status['review']['token'], installation=None, expected=None)
            plugin = installed['installation']
            assert not plugin['enabled']
            return call('activate', id=plugin['id'], revision=plugin['revision'], digest=package['contentDigest'], enabled=True)['installation']
        time.sleep(.02)
    raise AssertionError('Bounded acquisition deadline exceeded')

try:
    host.call('bootstrap')
    host.call('configure', preferences={'baseUrl': f'http://127.0.0.1:{provider.server_port}/v1', 'model': 'fixture'}, apiKey='', rememberConnection=False)
    memory = host.call('memories')['automaticPolicy']
    host.call('setAutomaticMemory', enabled=False, revision=memory['revision'])
    session = host.call('createSession', kind='project', path=str(project))['session']['id']
    plugins = [install(package) for package in corpus[:2]]
    assert len(call('list')['plugins']) == 2
    for package in corpus[:2]:
        job = call('list')['recovery']
        assert job
    host.call('start', id=9101, session=session, input='Read installed public plugin skills and references; preserve their pinned identities.')
    changed = False
    def decide(event):
        global changed
        if event['type'] == 'toolApproval':
            if event['request']['name'] == 'read_plugin_skill' and not changed:
                plugin = plugins[0]
                disabled = call('activate', id=plugin['id'], revision=plugin['revision'], digest=plugin['activeDigest'], enabled=False)
                assert disabled['status'] == 'installed'
                changed = True
            host.call('approveTool', id=9101, callId=event['request']['callId'], allow=True)
    done, events = host.finish(9101, callback=decide, seconds=35)
    assert not done.get('error'), done
    assert changed and stage == len(operations) and not provider_errors
    assert len(results) == 4, results
    assert results[0]['total'] == 15
    assert 'using-superpowers' in results[1]['text']
    assert results[1]['doloresAdaptation']['schema'] == 1
    assert results[2]['path'] == 'skills/using-superpowers/references/codex-tools.md'
    assert results[3]['path'] == 'skills/shadcn-best-practices/SKILL.md'
    messages = host.call('messagesPage', session=session)['items']
    assert any('PUBLIC_COMPLETED' in message['content'] for message in messages)
    run = host.call('runs', session=session)[0]
    evidence = host.call('runEvents', session=session, runId=run['id'])
    (directory / 'events.json').write_text(json.dumps(events, indent=2), encoding='utf-8')
    (directory / 'run-evidence.json').write_text(json.dumps(evidence, indent=2), encoding='utf-8')
    (directory / 'requests.json').write_text(json.dumps(requests, indent=2), encoding='utf-8')

    disabled = next(item['installation'] for item in call('list')['plugins']
                    if item['installation']['namespace'] == 'superpowers')
    call('activate', id=disabled['id'], revision=disabled['revision'],
         digest=disabled['activeDigest'], enabled=True)
    (project / 'test_calc.py').write_text('from calc import add\nassert add(1, 2) == 3\n', encoding='utf-8')

    def exercise(client_id, label, prompt, steps, artifact, expected, missing_tool=None, child_steps=None):
        global session, workflow
        workflow = Workflow(steps, missing_tool=missing_tool)
        if child_steps is not None:
            workflow.child_steps = Workflow(child_steps, missing_tool='delegate_tasks')
        approved_tools = {step[0] for step in [*steps, *(child_steps or [])]}
        session = host.call('createSession', kind='project', path=str(project))['session']['id']
        host.call('start', id=client_id, session=session, input=prompt)
        approvals = []
        def approve(event):
            if event['type'] == 'toolApproval':
                name = event['request']['name']
                assert name in approved_tools, event
                approvals.append(name)
                host.call('approveTool', id=client_id, callId=event['request']['callId'], allow=True)
        try:
            done, events = host.finish(client_id, callback=approve, seconds=50)
            assert not done.get('error') and not provider_errors, (done, provider_errors)
            assert workflow.next is None and workflow.awaiting is None, label
            if workflow.child_steps is not None:
                assert workflow.child_steps.next is None and workflow.child_steps.awaiting is None, label
            if artifact is not None:
                assert (project / artifact).read_text(encoding='utf-8') == expected, label
            assert approvals, events
            (directory / f'{label}.json').write_text(json.dumps({
                'events': events, 'approvals': approvals, 'receipts': workflow.receipts,
                'childReceipts': workflow.child_steps.receipts if workflow.child_steps else [],
            }, indent=2), encoding='utf-8')
            return label
        finally:
            workflow = None

    implementation_plan = '# Add integers\n\n- [ ] Run the failing test.\n- [ ] Implement add and repeat the test.\n'
    implementation = 'def add(a, b):\n    return a + b\n'
    form = ('import { Field, FieldLabel } from "@/components/ui/field";\n'
            'import { Input } from "@/components/ui/input";\n'
            'export const Form = () => <Field><FieldLabel htmlFor="name">Name</FieldLabel>'
            '<Input id="name" /></Field>;\n')
    workflows = [
        exercise(9102, 'superpowers-plan', 'Write the implementation plan for a tested add function.', [
            skill('superpowers:using-superpowers', 'skills/using-superpowers/SKILL.md'),
            skill('superpowers:writing-plans', 'skills/writing-plans/SKILL.md'),
            create('plan.md', implementation_plan),
        ], 'plan.md', implementation_plan),
        exercise(9103, 'superpowers-inline', 'Implement the saved plan inline. Use the local test.', [
            skill('superpowers:executing-plans', 'skills/executing-plans/SKILL.md'),
            skill('superpowers:test-driven-development', 'skills/test-driven-development/SKILL.md'),
            run_python('-B', 'test_calc.py', exit_code=1),
            create('calc.py', implementation),
            run_python('-B', 'test_calc.py', exit_code=0),
        ], 'calc.py', implementation),
        exercise(9104, 'build-web-apps-forms', 'Prepare a local shadcn contact field using the bundle forms rules.', [
            skill('build-web-apps:shadcn', 'skills/shadcn-best-practices/SKILL.md'),
            resource('build-web-apps:shadcn', 'rules/forms.md', 'skills/shadcn-best-practices/rules/forms.md'),
            create('contact-field.tsx', form),
        ], 'contact-field.tsx', form),
    ]

    def children_finished(result):
        assert len(result['children']) == 1 and result['verified'] is False, result
        assert result['children'][0]['status'] == 'reported', result
        observed = [tool['name'] for tool in result['children'][0]['observedTools']]
        assert observed == ['read_plugin_skill', 'create_text_file'], result

    delegated = 'This child inherited the pinned bundle and wrote only its assigned file.\n'
    workflows.append(exercise(9108, 'superpowers-delegation',
        'Use the native scoped child to apply the Superpowers task instructions.', [
            skill('superpowers:subagent-driven-development', 'skills/subagent-driven-development/SKILL.md'),
            ('delegate_tasks', {
                'tasks': [{'goal':'Write the report to delegate-report.txt',
                           'scope':'delegate-report.txt', 'readOnly':False}],
            }, children_finished),
        ], 'delegate-report.txt', delegated, child_steps=[
            skill('superpowers:test-driven-development', 'skills/test-driven-development/SKILL.md'),
            create('delegate-report.txt', delegated),
        ]))

    upstream_scripts = 0
    if args.bash is not None:
        git = shutil.which('git')
        assert git, 'The optional script fixture needs Git.'
        shell_plan = project / 'shell-plan.md'
        shell_plan.write_text('# Isolated shell fixture\n', encoding='utf-8')
        subprocess.run([git, 'init', '--quiet', str(project)], check=True, timeout=5)
        script = 'skills/subagent-driven-development/scripts/sdd-workspace'

        def bash_arguments(receipts):
            root = Path(receipts[-1]['bundleRoot'])
            path = str(root / script).removeprefix('\\\\?\\')
            return {'program': str(args.bash), 'args': [path.replace('\\', '/'), shell_plan.name],
                    'timeout_seconds': 10}

        def shell_output(result):
            assert result['exitCode'] == 0 and result['cleanupComplete'], result
        workflows.append(exercise(9105, 'superpowers-shell',
            'Run the pinned workspace script for this disposable plan.', [
                resource('superpowers:subagent-driven-development', 'scripts/sdd-workspace', script),
                ('run_command', bash_arguments, shell_output),
            ], '.superpowers/sdd/shell-plan/plan-path', 'shell-plan.md\n'))
        upstream_scripts += 1

    if args.browser_adapter is not None:
        adapter = args.browser_adapter.resolve(strict=True)
        module = adapter / 'node_modules/playwright-core'
        node = shutil.which('node')
        assert node and (module / 'package.json').is_file(), 'Browser workflow needs preinstalled Node and Playwright.'
        os.environ['DOLORES_BROWSER_ADAPTER_DIR'] = str(adapter)
        assert host.call('browserSettings')['available'], 'The native browser adapter must be available for the normal workflow.'
        url = f'http://127.0.0.1:{provider.server_port}/interaction'
        browser_skill = skill('build-web-apps:frontend-testing-debugging', 'skills/frontend-testing-debugging/SKILL.md')

        def browser_click(receipts):
            state = receipts[-1]
            serialized = json.dumps(state)
            assert 'Contact form' in serialized and 'Ready' in serialized, state
            return {'operation': 'click', 'state': state['state'], 'ref': 'e1'}

        def assert_saved(result):
            assert 'Saved' in json.dumps(result), result

        workflows.append(exercise(9106, 'build-web-apps-browser',
            'Test the rendered local contact form using the available native Browser.', [
                browser_skill,
                ('browser', {'operation': 'open', 'url': url}, expects('url', url)),
                ('browser', browser_click, assert_saved),
            ], None, None))

        os.environ['DOLORES_BROWSER_ADAPTER_DIR'] = str(directory / 'unavailable-adapter')
        assert not host.call('browserSettings')['available']
        fallback = project / 'check-browser.cjs'
        fallback.write_text("""const assert = require('node:assert/strict');
const fs = require('node:fs');
const [modulePath, url] = process.argv.slice(2);
(async () => {
  const {chromium} = require(modulePath);
  const browser = await chromium.launch({channel: 'msedge', headless: true, timeout: 5000});
  try {
    const page = await browser.newPage({viewport: {width: 640, height: 480}});
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.route('**/*', route => route.request().url() === url ? route.continue() : route.abort());
    await page.goto(url, {timeout: 3000});
    assert.equal(await page.title(), 'Fixture contact form');
    assert.equal(await page.locator('#status').textContent(), 'Ready');
    await page.getByRole('button', {name: 'Save'}).click({timeout: 3000});
    assert.equal(await page.locator('#status').textContent(), 'Saved');
    assert.deepEqual(errors, []);
    await page.screenshot({path: 'fallback.png', timeout: 3000});
    fs.writeFileSync('fallback.txt', 'Browser plugin not available; Playwright verified Save.');
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
""", encoding='utf-8')

        workflows.append(exercise(9107, 'build-web-apps-browser-fallback',
            'The native Browser is absent. Use the preinstalled Playwright fixture to verify Save.', [
                browser_skill,
                ('run_command', {'program': node, 'args': [fallback.name, str(module), url],
                                 'timeout_seconds': 18}, expects('exitCode', 0)),
            ], 'fallback.txt', 'Browser plugin not available; Playwright verified Save.', missing_tool='browser'))
        assert (project / 'fallback.png').stat().st_size > 100

    deadline = time.monotonic() + 3
    with sqlite3.connect(directory / 'data/dolores.db') as db:
        while time.monotonic() < deadline:
            pins = db.execute('SELECT COUNT(*) FROM plugin_bundle_pins').fetchone()[0]
            if pins == 0: break
            time.sleep(.03)
    assert pins == 0
    receipt = {'native': True, 'liveModel': False, 'providerCalls': len(requests), 'installedBundles': 2, 'runPinnedAcrossDisable': changed, 'skillResourceReads': 4, 'upstreamScriptsExecuted': upstream_scripts, 'workflowFixtures': workflows, 'remainingRunPins': pins}
    (directory / 'receipt.json').write_text(json.dumps(receipt, indent=2), encoding='utf-8')
    print(json.dumps(receipt))
finally:
    host.close()
    provider.shutdown()
    provider.server_close()
