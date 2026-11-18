"""Owned Windows C ABI fixture; public bundles, loopback model, no real accounts."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import sqlite3
import sys
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
from desktop_test_support import NativeHost

parser = argparse.ArgumentParser()
parser.add_argument('--directory', type=Path, required=True)
parser.add_argument('--sources', type=Path, required=True, help='Explicit directory containing the pinned public corpus archives; never downloaded by this fixture.')
args = parser.parse_args()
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

class Provider(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_POST(self):
        global stage, serial
        try:
            body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            requests.append(body)
            assert 'Installed plugin skills are available' in body['messages'][0]['content']
            tools = [tool['function']['name'] for tool in body.get('tools', [])]
            serial += 1
            calls = []
            if 'read_plugin_skill' not in tools:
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
            delta = {'tool_calls': [{'index': i, 'id': f'public-{serial}-{i}', 'type': 'function', 'function': {'name': name, 'arguments': json.dumps(arguments)}} for i, (name, arguments) in enumerate(calls)]} if calls else {'content': 'PUBLIC_COMPLETED: pinned bundled skills and resources were read; no scripts executed.'}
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
    deadline = time.monotonic() + 3
    with sqlite3.connect(directory / 'data/dolores.db') as db:
        while time.monotonic() < deadline:
            pins = db.execute('SELECT COUNT(*) FROM plugin_bundle_pins').fetchone()[0]
            if pins == 0: break
            time.sleep(.03)
    assert pins == 0
    receipt = {'native': True, 'liveModel': False, 'providerCalls': len(requests), 'installedBundles': 2, 'runPinnedAcrossDisable': changed, 'skillResourceReads': 4, 'scriptsExecuted': 0, 'remainingRunPins': pins}
    (directory / 'receipt.json').write_text(json.dumps(receipt, indent=2), encoding='utf-8')
    print(json.dumps(receipt))
finally:
    host.close()
    provider.shutdown()
    provider.server_close()
