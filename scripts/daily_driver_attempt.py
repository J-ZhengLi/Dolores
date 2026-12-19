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
import uuid

from daily_driver_cases import CASES
from daily_driver_judge import NODE_IMAGE, checked_files, public_files
from daily_driver_relay import relay
from daily_driver_restart import implementation
from daily_driver_unseen import UNSEEN, seed_source, source_paths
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


def container_runtime(profile, project, case):
    """Expose only the selected project's test runtime through a private Node launcher."""
    program = UNSEEN[case]['check'].split()[0] if case in UNSEEN else 'node'
    if program not in ('node', 'python'):
        raise ValueError('Unknown public test runtime')
    node = Path(shutil.which('node.exe')).resolve()
    docker = Path(shutil.which('docker.exe')).resolve()
    if ',' in str(project) or project.resolve() != project:
        raise ValueError('Expected a direct disposable project path')
    owner = 'dolores-dd5=' + uuid.uuid4().hex
    cli = Path(profile) / 'cli'
    cli.mkdir()
    if node.drive != cli.drive:
        # The supported Node CLI launcher uses paths relative to its own directory.
        (cli / 'runtime').mkdir()
        node = Path(shutil.copyfile(node, cli / 'runtime/node.exe'))
    runtime = os.path.relpath(node, cli)
    (cli / f'{program}.cmd').write_text(f'@"%~dp0{runtime}" "%~dp0container-node.cjs" %*', encoding='utf-8')
    engine = [str(docker), '-H', 'npipe:////./pipe/dockerDesktopLinuxEngine']
    mount = f'type=bind,source={project},target=/project'
    if case in UNSEEN:
        mount += ',readonly'
    args = [*engine[1:], 'run', '--rm', '--init', '--pull=never', '--label', owner,
            '--network=none', '--read-only', '--user=node', '--cap-drop=ALL',
            '--security-opt=no-new-privileges', '--log-driver=none', '--memory=256m', '--memory-swap=256m',
            '--cpus=1', '--pids-limit=48', '--ulimit=fsize=8388608:8388608',
            '--mount', mount, '--tmpfs=/project/.git:ro',
            *(['--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=16m,mode=1777'] if program == 'python' else []),
            '-w', '/project', '--entrypoint=/usr/bin/timeout', NODE_IMAGE, '-k', '1', '20',
            'python3' if program == 'python' else 'node']
    launcher = cli / 'container-node.cjs'
    launcher.write_text(
        "const {spawnSync} = require('node:child_process');\n"
        f"const docker = {json.dumps(str(docker))}, args = {json.dumps(args)};\n"
        "const result = spawnSync(docker, args.concat(process.argv.slice(2)), {stdio:'inherit'});\n"
        "process.exitCode = result.status ?? 125;\n", encoding='utf-8')
    return dict(node=str(node), launcher=str(launcher), engine=engine, label=owner)


def check_containers(runtime):
    command = [*runtime['engine'], 'ps', '-aq', '--no-trunc', '--filter', 'label=' + runtime['label']]
    ids = subprocess.check_output(command, timeout=10, text=True).split()
    if ids:
        subprocess.run([*runtime['engine'], 'rm', '-f', *ids], timeout=15, check=True, stdout=subprocess.DEVNULL)
        raise RuntimeError('An isolated command outlived its owner. Inspect its effects before continuing.')


def approve(case, project, request, runtime=None):
    name, target = request['name'], request['target']
    source = UNSEEN.get(case)
    files = source['sources'] if source else CASES[case].files
    edits = set(source['allowed']) if source else CASES[case].changed
    if name in ('list_folder', 'search_text'):
        return target == '.' or bool(source and any(p.startswith(target + '/') for p in files))
    if name == 'read_text_file':
        return target in files or target in edits
    if name in ('create_text_file', 'edit_text_file'):
        return target in edits - {'out.csv', 'dist/result.txt'}
    if name != 'run_command':
        return False
    command = request['command']
    scope = command.get('isolation')
    if runtime:
        checks = [source['check'].split(' ', 1)[1]] if source else NODE.get(case, [])
        executable = Path(command['executable'].removeprefix('\\\\?\\'))
        invocation = command['invocation']
        return (not scope and not command.get('inherit_env') and executable == Path(runtime['node'])
                and Path(invocation['program'].removeprefix('\\\\?\\')) == executable
                and any(invocation['args'] == [runtime['launcher'], *script.split()]
                        for script in checks))
    if source:
        return False
    # Rust canonicalizes both Windows paths with the extended-length prefix.
    node = shutil.which('node')
    if (not scope or Path(scope['workspace'].removeprefix('\\\\?\\')) != project or scope['readonly_roots'] != []
            or command.get('inherit_env') or not node
            or Path(command['executable'].removeprefix('\\\\?\\')) != Path(node)):
        return False
    return any(command['invocation'] == {'program': 'node', 'args': flags + script.split()}
               for flags in ([], FLAGS) for script in NODE.get(case, []))


def worker(directory, profile, bundle, case, model, endpoint, password, deadline, runtime=None):
    if (case not in TASKS and case not in UNSEEN or urlsplit(endpoint).hostname != '127.0.0.1'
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
            allowed = approve(case, project, req, runtime)
            if allowed and runtime and req['name'] == 'run_command':
                if case in UNSEEN:
                    checked_files(project, source_paths(case))
                else:
                    public_files(project, case)
            operation = json.dumps({k: v for k, v in req.items() if k != 'callId'}, sort_keys=True)
            fingerprint = hashlib.sha256(operation.encode()).digest()
            report['repeatedRequests'] += int(fingerprint in seen)
            seen.add(fingerprint)
            # Never retain model-supplied arguments or rejected paths.
            target = req['target'] if allowed and req['name'] != 'run_command' else None
            if allowed and req['name'] == 'run_command':
                target = req['command']['invocation']['args'][1 if runtime else 0:]
            report['decisions'].append([req['name'] if req['name'] in TOOLS else 'other', target, allowed])
            checkpoint()
            call('approveTool', id=1, callId=req['callId'], allow=allowed)
            report['reviewSeconds'] += time.monotonic() - began
        if event['type'] == 'toolResult':
            record = event['record']
            report['results'].append([record['name'] if record['name'] in TOOLS else 'other', record['status']])
            checkpoint()
            if runtime and record['name'] == 'run_command' and record['status'] not in ('completed', 'failed'):
                check_containers(runtime)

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
        report['session'] = session
        checkpoint()
        permissions = call('taskPermissions', session=session)['policy']
        if permissions['mode'] != 'review' or permissions['grants'] or call('memories')['automaticPolicy']['enabled']:
            raise ValueError('Expected default Review access without automatic memory')
        prompt = UNSEEN[case]['prompt'] if case in UNSEEN else CASES[case].prompt
        call('start', id=1, session=session, input=prompt)
        # The parent enforces the deadline. This fallback only handles a lost parent.
        seconds = float('inf') if deadline is None else deadline - time.monotonic() + 5
        done, _ = host.finish(1, callback=review, seconds=seconds)
        report.update(elapsedSeconds=time.monotonic() - start, error=bool(done.get('error')))
        return saved_result(call, report)
    finally:
        host.close()


def saved_result(call, report):
    session = report['session']
    messages = call('messagesPage', session=session)['items']
    last = messages[-1] if messages else {'role': None}
    metadata = last.get('metadata') or {}
    answer = last['content'] if last['role'] == 'assistant' else ''
    report.update(implementation=implementation(call, session), lastRole=last['role'],
                  paused=bool(metadata.get('paused')), reportedUsage=metadata.get('usage'),
                  usageByCall=(metadata.get('agent') or {}).get('usageByCall'),
                  settings=metadata.get('requestSettings'),
                  writes=len(call('changesPage', session=session)['items']),
                  answerSha256=hashlib.sha256(answer.encode()).hexdigest())
    return report, answer


def recover(profile, bundle, session):
    # Reopen the disposable journal after the relay stops. Never restart the task.
    host = NativeHost(profile, Path(bundle))
    try:
        host.call('bootstrap')
        return saved_result(host.call, dict(session=session))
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


def attempt(directory, case, base, key, limits, report, bundle=BUNDLE, campaign_deadline=None, expected=None,
            container=False, render=False):
    if not directory.is_absolute() or (case not in TASKS and case not in UNSEEN):
        raise ValueError('Expected an absolute directory and public coding case')
    directory = directory.resolve()
    if ROOT / 'output' not in directory.parents:
        raise ValueError('Expected a fresh attempt under output/')
    directory.mkdir()
    if case in UNSEEN:
        container = render = True
        report['before'] = seed_source(directory / 'project', case)
    else:
        driver = runpy.run_path(str(Path(__file__).with_name('test-daily-driver.py')))
        report['before'] = driver['seed'](directory / 'project', case)
    if expected is not None and report['before'] != expected:
        raise ValueError('Seed differs from the frozen project')
    report['gitBefore'] = git_digest(directory / 'project')
    start = time.monotonic()
    wall = None if limits.no_limits else start + limits.wall_seconds
    if campaign_deadline is not None:
        if limits.no_limits:
            raise ValueError('Uncapped attempts cannot have a campaign deadline')
        wall = min(wall, campaign_deadline)
    report.update(case=case, provider={}, status='invalid')
    # Only the parent holds the upstream credential. The final answer travels
    # over a private pipe for review, separately from the durable report.
    env = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'PATH', 'PATHEXT', 'ComSpec') if k in os.environ}
    stop = runpy.run_path(str(Path(__file__).with_name('run-regressions.py')))['stop_process']
    with disposable_profile(directory) as profile:
        env.update(TEMP=profile, TMP=profile, USERPROFILE=profile, LOCALAPPDATA=profile, APPDATA=profile)
        runtime = container_runtime(profile, directory / 'project', case) if container else None
        if runtime:
            env['PATH'] = str(Path(profile) / 'cli') + os.pathsep + env['PATH']
            report['nodeRuntime'] = NODE_IMAGE
            report['containerLabel'] = runtime['label']
        with relay(base, key, limits, wall, report['provider']) as (endpoint, password, deadline):
            active_start = time.monotonic()
            args = [str(directory), profile, str(bundle), case, limits.model, endpoint, password, deadline, runtime]
            with subprocess.Popen([sys.executable, '-B', '-E', '-s', __file__], cwd=ROOT, env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  start_new_session=os.name != 'nt') as child:
                try:
                    timeout = None if deadline is None else max(0, deadline - time.monotonic())
                    output, _ = child.communicate(json.dumps(args).encode(), timeout=timeout)
                except subprocess.TimeoutExpired:
                    report.update(status='failed', reason='wall deadline' if deadline == wall else 'active limit')
                    output = None
                finally:
                    if child.poll() is None:
                        stop(child)
                    report['wallSeconds'] = time.monotonic() - start
                    if runtime:
                        check_containers(runtime)
                    progress = directory / 'progress.json'
                    if progress.exists():
                        report.update(json.loads(progress.read_text(encoding='utf-8')))
                        progress.unlink()
                    progress.with_suffix('.tmp').unlink(missing_ok=True)
        if output is None:
            report['activeSeconds'] = max(0, deadline - active_start - report.get('reviewSeconds', 0))
            if not render or not report.get('session'):
                return ''
            try:
                output = subprocess.check_output(
                    [sys.executable, '-B', '-E', '-s', __file__, '--recover'], cwd=ROOT, env=env,
                    input=json.dumps([profile, str(bundle), report['session']]).encode(),
                    timeout=15, stderr=subprocess.DEVNULL)
            except (OSError, subprocess.SubprocessError) as error:
                report['recoveryFailure'] = type(error).__name__
                return ''
        elif child.returncode:
            report['reason'] = 'bridge worker failed'
            return ''
        receipt, answer = json.loads(output)
        report.update(receipt)
        if report['status'] != 'failed':
            report['activeSeconds'] = receipt['elapsedSeconds'] - receipt['reviewSeconds']
            reason = report['provider'].get('stop')
            if not reason and (receipt['error'] or receipt['paused'] or not answer):
                reason = 'chat failed or paused'
            if reason:
                report.update(status='failed', reason=reason)
            else:
                report['status'] = 'awaiting independent review'
        if render:
            from daily_driver_ui import render_chat
            try:
                render_chat(directory, bundle, report, answer)
            except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
                # Still inspect the saved diff and preserve the original task outcome.
                report['renderFailure'] = type(error).__name__
        return answer


if __name__ == '__main__':
    entry = recover if sys.argv[1:] == ['--recover'] else worker
    json.dump(entry(*json.load(sys.stdin)), sys.stdout)
