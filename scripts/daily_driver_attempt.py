"""Single public DD0 case. The Windows bridge runs in a disposable child profile."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import stat
import subprocess
import sys
import time
from urllib.parse import urlsplit

from daily_driver_cases import CASES
from daily_driver_relay import relay
from daily_driver_restart import implementation
from desktop_test_support import BUNDLE, ROOT, NativeHost


TASKS = tuple(f'{level}{n}' for level in 'RM' for n in range(1, 6))
NODE = {
    'R2': ['check.cjs', 'regression.cjs'], 'R3': ['check.cjs'],
    'R4': ['build.cjs', 'smoke.cjs'], 'M1': ['check.cjs', 'regression.cjs'],
    'M3': ['regression.cjs'], 'M4': ['check.cjs'], 'M5': ['check.cjs', 'export.cjs --active'],
}
FLAGS = ['--preserve-symlinks', '--preserve-symlinks-main']
TOOLS = {'read_text_file', 'list_folder', 'search_text', 'create_text_file', 'edit_text_file',
         'run_command', 'command_session', 'request_user_input', 'discover_tools'}


def git_digest(project):
    # Never invoke Git on a repository a generated command could have modified.
    pending = [project / '.git']
    digest = hashlib.sha256()
    count = size = 0
    while pending:
        path = pending.pop()
        info = path.lstat()
        count += 1
        size += info.st_size
        if count > 1024 or size > 8 * 1024 * 1024 or info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError('Unsafe Git metadata')
        digest.update(path.relative_to(project).as_posix().encode() + b'\0')
        if stat.S_ISDIR(info.st_mode):
            pending.extend(sorted(path.iterdir()))
        elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
            digest.update(hashlib.sha256(path.read_bytes()).digest())
        else:
            raise ValueError('Unexpected Git entry')
    return digest.hexdigest()


def approve(case, project, request):
    name, target = request['name'], request['target']
    if name in ('list_folder', 'search_text'):
        return target == '.'
    if name == 'read_text_file':
        return target in CASES[case].files or target in CASES[case].changed
    if name in ('create_text_file', 'edit_text_file'):
        return target in CASES[case].changed - {'out.csv', 'dist/result.txt'}
    if name != 'run_command':
        return False
    command = request['command']
    scope = command.get('isolation')
    # Rust canonicalizes both Windows paths with the extended-length prefix.
    node = shutil.which('node')
    if (not scope or Path(scope['workspace'].removeprefix('\\\\?\\')) != project or scope['readonly_roots'] != []
            or command.get('inherit_env') or not node
            or Path(command['executable'].removeprefix('\\\\?\\')) != Path(node)):
        return False
    return any(command['invocation'] == {'program': 'node', 'args': flags + script.split()}
               for flags in ([], FLAGS) for script in NODE.get(case, []))


def worker(directory, profile, bundle, case, model, endpoint, password, deadline):
    if (case not in TASKS or urlsplit(endpoint).hostname != '127.0.0.1'
            or not endpoint.startswith('http://127.0.0.1:') or 'DOLORES_TEST_API_KEY' in os.environ):
        raise ValueError('Expected a public fixture and local relay')
    project = Path(directory) / 'project'
    host = NativeHost(profile, Path(bundle))
    call = host.call
    report = dict(decisions=[], results=[], modelSteps=0, reviewSeconds=0, repeatedRequests=0)
    seen = set()
    start = time.monotonic()
    progress = Path(directory) / 'progress.json'

    def review(event):
        if event['type'] == 'modelStep':
            report['modelSteps'] += 1
        if event['type'] == 'toolApproval':
            began = time.monotonic()
            req = event['request']
            allowed = approve(case, project, req)
            operation = json.dumps({k: v for k, v in req.items() if k != 'callId'}, sort_keys=True)
            fingerprint = hashlib.sha256(operation.encode()).digest()
            report['repeatedRequests'] += int(fingerprint in seen)
            seen.add(fingerprint)
            # Never retain model-supplied arguments or rejected paths.
            target = req['target'] if allowed and req['name'] != 'run_command' else None
            if allowed and req['name'] == 'run_command':
                target = req['command']['invocation']['args']
            report['decisions'].append([req['name'] if req['name'] in TOOLS else 'other', target, allowed])
            checkpoint()
            call('approveTool', id=1, callId=req['callId'], allow=allowed)
            report['reviewSeconds'] += time.monotonic() - began
        if event['type'] == 'toolResult':
            record = event['record']
            report['results'].append([record['name'] if record['name'] in TOOLS else 'other', record['status']])
            checkpoint()

    def checkpoint():
        temporary = progress.with_suffix('.tmp')
        temporary.write_text(json.dumps(report), encoding='utf-8')
        temporary.replace(progress)

    try:
        call('bootstrap')
        call('setAutomaticMemory', enabled=False, revision=call('memories')['automaticPolicy']['revision'])
        call('configure', preferences={'baseUrl': endpoint, 'model': model},
             apiKey=password, rememberConnection=False)
        session = call('createSession', kind='project', path=str(project))['session']['id']
        permissions = call('taskPermissions', session=session)['policy']
        if permissions['mode'] != 'review' or permissions['grants'] or call('memories')['automaticPolicy']['enabled']:
            raise ValueError('Expected default Review access without automatic memory')
        call('start', id=1, session=session, input=CASES[case].prompt)
        # The parent enforces the deadline. This fallback only handles a lost parent.
        done, _ = host.finish(1, callback=review, seconds=deadline - time.monotonic() + 5)
        last = call('messagesPage', session=session)['items'][-1]
        metadata = last.get('metadata') or {}
        answer = last['content'] if last['role'] == 'assistant' else ''
        report.update(implementation=implementation(call, session),
                      elapsedSeconds=time.monotonic() - start, error=bool(done.get('error')),
                      paused=bool(metadata.get('paused')), reportedUsage=metadata.get('usage'),
                      usageByCall=(metadata.get('agent') or {}).get('usageByCall'),
                      settings=metadata.get('requestSettings'),
                      writes=len(call('changesPage', session=session)['items']),
                      answerSha256=hashlib.sha256(answer.encode()).hexdigest())
        return report, answer
    finally:
        host.close()


@contextmanager
def disposable_profile(directory):
    profile = directory / 'profile'
    profile.mkdir()
    try:
        yield str(profile)
    finally:
        isolation = profile / 'data/isolation'
        if isolation.exists() and any(p.name != 'owner.lock' for p in isolation.iterdir()):
            # Revocation depends on the original journal and grant paths.
            raise RuntimeError('Pending Windows isolation cleanup. Retain the profile and stop the campaign.')
        shutil.rmtree(profile)


def attempt(directory, case, base, key, limits, report, bundle=BUNDLE):
    if not directory.is_absolute() or case not in TASKS:
        raise ValueError('Expected an absolute directory and public coding case')
    directory = directory.resolve()
    if ROOT / 'output' not in directory.parents:
        raise ValueError('Expected a fresh attempt under output/')
    directory.mkdir()
    driver = runpy.run_path(str(Path(__file__).with_name('test-daily-driver.py')))
    report['before'] = driver['seed'](directory / 'project', case)
    report['gitBefore'] = git_digest(directory / 'project')
    start = time.monotonic()
    wall = start + limits.wall_seconds
    report.update(case=case, provider={}, status='invalid')
    # Only the parent holds the upstream credential. The final answer travels
    # over a private pipe for review, separately from the durable report.
    env = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'PATH', 'PATHEXT', 'ComSpec') if k in os.environ}
    stop = runpy.run_path(str(Path(__file__).with_name('run-regressions.py')))['stop_process']
    with disposable_profile(directory) as profile:
        env.update(TEMP=profile, TMP=profile, USERPROFILE=profile, LOCALAPPDATA=profile, APPDATA=profile)
        with relay(base, key, limits, wall, report['provider']) as (endpoint, password, deadline):
            args = [str(directory), profile, str(bundle), case, limits.model, endpoint, password, deadline]
            with subprocess.Popen([sys.executable, '-B', '-E', '-s', __file__], cwd=ROOT, env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  start_new_session=os.name != 'nt') as child:
                try:
                    output, _ = child.communicate(json.dumps(args).encode(), timeout=max(0, deadline - time.monotonic()))
                except subprocess.TimeoutExpired:
                    report.update(status='failed', reason='wall deadline' if deadline == wall else 'active limit')
                    return ''
                finally:
                    if child.poll() is None:
                        stop(child)
                    report['wallSeconds'] = time.monotonic() - start
                    progress = directory / 'progress.json'
                    if progress.exists():
                        report.update(json.loads(progress.read_text(encoding='utf-8')))
                        progress.unlink()
                    progress.with_suffix('.tmp').unlink(missing_ok=True)
            if child.returncode:
                report['reason'] = 'bridge worker failed'
                return ''
            receipt, answer = json.loads(output)
            report.update(receipt)
            report['activeSeconds'] = receipt['elapsedSeconds'] - receipt['reviewSeconds']
            reason = report['provider'].get('stop')
            if not reason and (receipt['error'] or receipt['paused'] or not answer):
                reason = 'chat failed or paused'
            if reason:
                report.update(status='failed', reason=reason)
            else:
                report['status'] = 'awaiting independent review'
            return answer


if __name__ == '__main__':
    json.dump(worker(*json.load(sys.stdin)), sys.stdout)
