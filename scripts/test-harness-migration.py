"""EH10 Windows upgrade from the public schema 38 bridge, then cold reopen."""
import argparse
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import multiprocessing
from pathlib import Path
import sqlite3
import threading

from desktop_test_support import BUNDLE, NativeHost, ROOT


SKILL = b'---\nname: daily-report\ndescription: Write a short public daily report\n---\nReport exactly: DAILY-REPORT-PINNED-V1\n'
PROMPT = 'Every weekday at 9pm, write my daily report using skill daily-report. Only create the task now.'
ANSWER = 'Saved the weekday report.'
DRAFT = 'Unsent changes 世界'
MEMORY = 'Keep local notes separate from reports.'
TABLES = ('sessions', 'session_workspaces', 'messages', 'session_drafts', 'preferences',
          'automatic_memory_policy', 'project_skills', 'memory_preferences', 'scheduled_tasks')


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers['Content-Length']))
        self.server.calls += 1
        rule = dict(kind='weekdays', time='21:00', date=None, weekdays=list(range(5)), zone='Asia/Shanghai')
        action = dict(name='schedule_task', arguments=json.dumps(dict(rule=rule, skill='daily-report', model=None)))
        delta = {'tool_calls': [dict(index=0, id='schedule', type='function', function=action)]} \
            if self.server.calls == 1 else {'content': ANSWER}
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        for part, reason in ((delta, None), ({}, 'tool_calls' if 'tool_calls' in delta else 'stop')):
            frame = {'choices': [dict(delta=part, finish_reason=reason)]}
            self.wfile.write(('data: ' + json.dumps(frame) + '\n\n').encode())
        self.wfile.write(b'data: [DONE]\n\n')


def snapshot(directory):
    project = directory / 'project'
    hashes = {p.relative_to(project).as_posix(): sha256(p.read_bytes()).hexdigest()
              for p in project.rglob('*') if p.is_file()}
    assert hashes == {
        'local.txt': 'f76dcbd91c10829ef22e46cba94e12b9dd9ae7cdf5289c1735dd73b17992db53',
        '.agents/skills/daily-report/SKILL.md': 'e1bcc89857cb74a8a91599d7719881de3cba9432917cdc9b892cd0d0de59f69e',
    }
    uri = (directory / 'data/dolores.db').as_uri() + '?mode=ro'
    db = sqlite3.connect(uri, uri=True)
    try:
        assert not db.execute('SELECT 1 FROM scheduled_occurrences').fetchall()
        assert not db.execute('PRAGMA foreign_key_check').fetchall()
        for table in TABLES:
            rows = db.execute(f'SELECT * FROM {table} ORDER BY rowid').fetchall()
            assert rows, table
            hashes[table] = sha256(json.dumps(rows).encode()).hexdigest()
        return db.execute('PRAGMA user_version').fetchone()[0], hashes
    finally:
        db.close()


def seed(host, project, preferences):
    skill = project / '.agents/skills/daily-report/SKILL.md'
    skill.parent.mkdir(parents=True)
    skill.write_bytes(SKILL)
    (project / 'local.txt').write_bytes(b'Unrelated local edit\r\n')
    call = host.call
    call('bootstrap')
    call('configure', preferences=preferences, apiKey='', rememberConnection=True)
    call('setAutomaticMemory', enabled=False, revision=call('memories')['automaticPolicy']['revision'])
    session = call('createSession', kind='project', path=str(project))['session']['id']
    review = call('reviewSkill', session=session, name='daily-report')
    call('activateSkill', session=session, token=review['token'])
    call('saveMemory', session=session, scope='folder', title='Reports', text=MEMORY, enabled=True)
    call('start', id=1, session=session, input=PROMPT)
    done, _ = host.finish(1)
    assert not done.get('error'), done
    item, = call('scheduledTasks')['items']
    task = item['task']
    call('scheduledManage', task=task['id'], revision=task['revision'], action='pause')
    call('saveDraft', session=session, text=DRAFT)
    return session


def save(directory, legacy, preferences):
    host = NativeHost(directory, legacy)
    try:
        session = seed(host, directory / 'project', preferences)
    finally:
        host.close()
    version, hashes = snapshot(directory)
    assert version == 38
    bridges = [sha256((p / 'dolores_flutter_bridge.dll').read_bytes()).hexdigest()
               for p in (legacy, BUNDLE)]
    before = dict(session=session, preferences=preferences, hashes=hashes, schema=version, bridges=bridges)
    (directory / 'before.json').write_text(json.dumps(before, indent=2))


def verify(directory):
    before = json.loads((directory / 'before.json').read_text())
    session = before['session']
    host = NativeHost(directory)
    call = host.call
    try:
        state = call('bootstrap')
        assert state['preferences'] == before['preferences'] and not state['hasSavedKey']
        assert call('savedDraft', session=session) == DRAFT
        assert [m['content'] for m in call('messagesPage', session=session)['items']] == [PROMPT, ANSWER]
        memory = call('memories', session=session)
        assert not memory['automaticPolicy']['enabled']
        assert [m['text'] for m in memory['items']] == [MEMORY]
        skill, = call('projectSkills', session=session)['items']
        assert skill['name'] == 'daily-report' and skill['revision'] == 1
        item, = call('scheduledTasks')['items']
        assert item['task']['sourceSession'] == session and item['task']['paused']
        assert not item['occurrences'] and call('scheduledTick')['claimed'] == []
    finally:
        host.close()


def run(target, *args):
    # Only process exit releases the old bridge's profile lock.
    child = multiprocessing.get_context('spawn').Process(target=target, args=args)
    child.start()
    child.join(45)
    if child.is_alive():
        child.kill()
        child.join(5)
        raise TimeoutError(target.__name__)
    assert child.exitcode == 0, target.__name__


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--directory', type=Path, required=True)
    parser.add_argument('--legacy', type=Path, required=True, help='Directory containing the bridge built from 67449f4')
    args = parser.parse_args()
    directory = args.directory.resolve()
    if not __debug__ or ROOT / 'output' not in directory.parents:
        parser.error('Use normal Python with a fresh directory beneath output/.')
    directory.mkdir(parents=True)
    with ThreadingHTTPServer(('127.0.0.1', 0), Provider) as server:
        server.calls = 0
        threading.Thread(target=server.serve_forever, daemon=True).start()
        preferences = dict(baseUrl=f'http://127.0.0.1:{server.server_port}/v1', model='fixture')
        try:
            run(save, directory, args.legacy.resolve(), preferences)
            hashes = json.loads((directory / 'before.json').read_text())['hashes']
            assert server.calls == 2
            for stage in ('upgrade', 'reopen'):
                run(verify, directory)
                version, after = snapshot(directory)
                assert version == 64 and server.calls == 2
                assert hashes == after, [key for key in hashes if hashes[key] != after.get(key)]
                result = dict(schema=version, hashes=after, extraRequests=server.calls - 2)
                (directory / f'{stage}.json').write_text(json.dumps(result, indent=2))
        finally:
            server.shutdown()
    print('Schema 38 to 64 and cold reopen preserved all rows and files.')


if __name__ == '__main__':
    main()
