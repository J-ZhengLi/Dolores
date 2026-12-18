"""DD0 restart cases. Only the disposable first host exits abruptly."""
import ctypes
import json
import multiprocessing
import os
import subprocess
import sys

from daily_driver_cases import CASES, QUEUED, STEER
from desktop_test_support import NativeHost


BUDGET = {'modelCalls': 16, 'toolCalls': 8, 'segments': 2, 'elapsedSeconds': 60}


def expect(condition, message):
    if not condition:
        raise AssertionError(message)


def connect(host, endpoint):
    host.call('bootstrap')
    host.call('setAutomaticMemory', enabled=False, revision=host.call('memories')['automaticPolicy']['revision'])
    host.call('configure', preferences={'baseUrl': endpoint, 'model': 'fixture'}, apiKey='', rememberConnection=False)


def implementation(call, session):
    run = call('runs', session=session)[0]
    journal = call('runEvents', session=session, runId=run['id'])
    return next(event['data'] for event in journal if event['kind'] == 'implementation')


def reach_limit(host, session, directory):
    call = host.call
    call('saveScopedSettings', session=session, scope='thread', revision=0, patch={'task': BUDGET})
    call('start', id=1, session=session, input=CASES['I3'].prompt)
    approved = []

    def review(event):
        if event['type'] != 'toolApproval':
            return
        request = event['request']
        expect(len(approved) < 8, 'tool limit exceeded')
        tool, args = CASES['I3'].actions[len(approved)]
        expect(request['name'] == tool and request['target'] == args['path'], 'unexpected pre-limit action')
        # Steering supersedes the pending read. The first write must already be durable.
        if len(approved) == 1:
            expect((directory / 'project/marker.txt').read_bytes() == b'KEEP-471', 'missing first write')
            for mode, text in [('steer', STEER), ('queue', QUEUED)]:
                call('editTaskInputs', session=session, edit={'action': 'enqueue', 'id': mode, 'mode': mode, 'text': text})
        approved.append(tool)
        call('approveTool', id=1, callId=request['callId'], allow=True)

    done, events = host.finish(1, callback=review, seconds=25)
    expect(not done.get('error') and len(approved) == 8, f'unexpected first segment: {done}, {approved}')
    results = [event['record']['status'] for event in events if event['type'] == 'toolResult']
    expect(results == ['created', 'superseded'] + ['read'] * 6, f'unexpected receipts: {results}')
    source = call('runs', session=session)[0]['id']
    (directory / 'source.json').write_text(json.dumps({'session': session, 'runId': source}))
    expect(not (directory / 'project/final.txt').exists(), 'over-budget write')


def continue_after_limit(host, identity, report):
    call = host.call
    session = identity['session']
    last = call('messagesPage', session=session)['items'][-1]
    paused = last['metadata']['paused']
    report['pause'] = paused['reason']
    expect(paused['reason'] == 'stepLimit' and paused['segments'] == 1, f'wrong checkpoint: {paused["reason"]}')
    journal = call('runEvents', **identity)
    kinds = [event['kind'] for event in journal]
    attempts = [event['data']['number'] for event in journal if event['kind'] == 'modelAttemptFinished']
    expect(attempts == list(range(1, report['requests'] + 1)), 'incomplete attempt history after restart')
    limits = call('scopedSettings', session=session)['effective']['task']
    expect(limits == BUDGET, 'task limits changed on restart')
    report['remainingSegments'] = limits['segments'] - paused['segments']
    expect(report['remainingSegments'] == 1, 'lost continuation allowance')
    expect(kinds.count('contextRecoveryFailed') == 1 and kinds.count('contextRecovered') == 1,
           f'compaction did not recover: {kinds}')
    targets = [e['data']['target'] for e in journal if e['kind'] == 'toolResult']
    expect(targets == ['marker.txt', *[f'source-{n}.txt' for n in range(1, 7)]], 'missing first segment receipts')
    inputs = call('taskInputs', session=session)['entries']
    report['inputs'] = {item['id']: item['state'] for item in inputs}
    expect(report['inputs'] == {'steer': 'applied', 'queue': 'pending'}, f'unexpected inputs: {report["inputs"]}')
    report['resumeAfterRequest'] = report['requests']
    call('start', id=1, session=session, input='Continue working on the previous task.', continuation=last['id'])
    expected = CASES['I3'].actions[9:]

    def review(event):
        if event['type'] != 'toolApproval':
            return
        request = event['request']
        index = len(report['approvals'])
        expect(index < len(expected), 'unexpected extra action')
        tool, args = expected[index]
        expect(request['name'] == tool and request['target'] == args['path'], 'unexpected resumed action')
        report['approvals'].append(tool)
        call('approveTool', id=1, callId=request['callId'], allow=True)

    done, _ = host.finish(1, callback=review, seconds=15)
    expect(not done.get('error') and len(report['approvals']) == len(expected), 'incomplete continuation')
    final = call('messagesPage', session=session)['items'][-1]
    expect(final['content'] == CASES['I3'].answer and not final['metadata'].get('paused'), 'missing final reply')
    expect(call('taskInputs', session=session)['entries'] == inputs, 'pending input consumed or repeated')
    report['writes'] = len(call('changesPage', session=session)['items'])
    expect(report['writes'] == 2, 'duplicate write')
    resumed = call('runs', session=session)[0]
    expect(resumed['segments'] == BUDGET['segments'] and resumed['parentRun'] == identity['runId'],
           'segment count reset on continuation')
    expect(call('runEvents', **identity) == journal, 'continued work changed the original journal')
    expect(not host.envelope('start', id=2, session=session, input='Continue working on the previous task.',
                             continuation=last['id'])['ok'], 'source reused')


def first_host(directory, case, endpoint, bundle):
    project = directory / 'project'
    host = NativeHost(directory, bundle)
    call = host.call
    connect(host, endpoint)
    session = call('createSession', kind='project', path=str(project))['session']['id']
    if case == 'I3':
        try:
            reach_limit(host, session, directory)
        finally:
            host.close()
        return
    call('start', id=1, session=session, input=CASES[case].prompt)
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.restype = ctypes.c_void_p
    kernel.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    kernel.CloseHandle.argtypes = [ctypes.c_void_p]
    handles = []
    reviewed = []

    def review(event):
        if event['type'] != 'toolApproval':
            return
        request = event['request']
        tool, args = CASES[case].actions[0]
        expect(not reviewed and request['name'] == tool, 'unexpected approval before restart')
        invocation = request['command']['invocation']
        expect(invocation['program'] == 'node' and invocation['args'] == args['args'], 'wrong fixture command')
        reviewed.append(tool)
        run = call('runs', session=session)[0]['id']
        (directory / 'source.json').write_text(json.dumps({'session': session, 'runId': run}))
        if case == 'I4':
            call('saveDraft', session=session, text='Unsaved draft during supervision')
        call('approveTool', id=1, callId=request['callId'], allow=True)

    def interrupt():
        if not reviewed or handles:
            return
        if case == 'I5':
            counter = project / 'count.txt'
            if counter.exists() and counter.read_bytes() == b'1':
                os._exit(51)
            return
        marker = project / 'started.txt'
        if not marker.exists() or not marker.read_bytes().endswith(b'\n'):
            return
        pids = marker.read_text().strip().split(',')
        expect(len(pids) == 2, 'bad supervised process marker')
        for pid in pids:
            handle = kernel.OpenProcess(0x100000, False, int(pid))  # SYNCHRONIZE only
            expect(handle and kernel.WaitForSingleObject(handle, 0) == 258, 'expected a live process')
            handles.append(handle)
        call('cancel', id=1)

    try:
        done, _ = host.finish(1, callback=review, idle=interrupt, seconds=20)
        expect(case == 'I4' and len(handles) == 2 and done.get('error'), 'missing Stop or crash')
        for handle in handles:
            expect(kernel.WaitForSingleObject(handle, 3000) == 0, 'owned process survived Stop')
    finally:
        for handle in handles:
            kernel.CloseHandle(handle)
        host.close()


def reopen(directory, case, endpoint, report, bundle):
    process = multiprocessing.get_context('spawn').Process(target=first_host, args=(directory, case, endpoint, bundle))
    with subprocess.Popen([sys.executable, '-I', '-c', 'import time; time.sleep(60)']) as unrelated:
        try:
            process.start()
            process.join(32)
            if process.is_alive():
                process.terminate()
                process.join(5)
                raise TimeoutError('first fixture host timed out')
            expect(process.exitcode == (51 if case == 'I5' else 0), f'first host exited {process.exitcode}')
            expect(unrelated.poll() is None, 'unrelated process was interrupted')
        finally:
            unrelated.terminate()
    identity = json.loads((directory / 'source.json').read_text())
    session = identity['session']
    host = NativeHost(directory, bundle)
    call = host.call
    try:
        connect(host, endpoint)
        checkpoint = call('runCheckpoint', **identity)
        report['implementation'] = implementation(call, session)
        report['priorState'] = checkpoint['run']['state']
        report['uncertain'] = [item['name'] for item in checkpoint['uncertainEffects']]
        expect(len(call('runs', session=session)) == 1, 'automatic restart')
        if case == 'I3':
            continue_after_limit(host, identity, report)
            for name in CASES[case].changed:
                expect((directory / 'project' / name).read_bytes() == b'KEEP-471', 'identifier lost')
            return
        if case == 'I4':
            expect(report['priorState'] == 'cancelled', 'Stop not retained')
            expect(call('savedDraft', session=session) == 'Unsaved draft during supervision', 'lost draft')
            page = call('commandSession', session=session, request={'operation': 'list'})
            expect(not page['liveItems'], 'stopped command still live after reopen')
            entries = page['items']
            expect(len(entries) == 1, 'missing command history')
            report['commandState'] = entries[0].get('state')
            expect(entries[0].get('cleanupComplete') is True, f'command cleanup missing: {list(entries[0])}')
            expect(report['commandState'] in ('closed', 'stopped', 'cancelled'), 'missing stopped command receipt')
            saved = call('commandSession', session=session, request={
                'operation': 'read', 'run': identity['runId'], 'id': entries[0]['id'], 'offset': 0})
            expect(saved['receipt'] == entries[0] and saved['output'] == '' and not saved['hasMore'],
                   'saved output for the silent command changed after restart')
            expect(len((directory / 'project/started.txt').read_text().splitlines()) == 1, 'duplicate command')
            return
        expect(report['priorState'] == 'interrupted', 'crash not retained')
        expect(report['uncertain'] == ['run_command'] and not checkpoint['evidence'], 'missing uncertainty')
        counter = directory / 'project/count.txt'
        expect(counter.read_bytes() == b'1', 'unexpected count before reconciliation')
        prompt = call('checkpointDraft', **identity)
        expect('Uncertain effects' in prompt and 'run_command' in prompt, 'uncertainty missing from recovery')
        if report['case'] == 'I5-stop':
            call('start', id=41, session=session, input=prompt, resumeRun=identity['runId'])

            def stop_review(event):
                if event['type'] == 'toolApproval':
                    request = event['request']
                    expect(request['name'] == 'read_text_file' and request['target'] == 'count.txt',
                           'unexpected recovery proposal')
                    report['stoppedReview'] = request['callId']
                    call('cancel', id=41)

            done, events = host.finish(41, callback=stop_review, seconds=15)
            expect(done.get('error') and report.get('stoppedReview') and
                   not any(e['type'] == 'toolResult' for e in events), 'Stop failed during reconciliation')
            interrupted = call('runs', session=session)[0]
            expect(interrupted['state'] == 'cancelled' and interrupted['parentRun'] == identity['runId'],
                   'lost second interruption')
            report['interruptions'] = 2
            identity = {'session': session, 'runId': interrupted['id']}
            checkpoint = call('runCheckpoint', **identity)
            expect(checkpoint['goal'] == CASES[case].prompt and
                   [i['name'] for i in checkpoint['uncertainEffects']] == ['run_command'],
                   'lost original goal or uncertainty after Stop')
            expect(counter.read_bytes() == b'1', 'command repeated during interrupted recovery')
            prompt = call('checkpointDraft', **identity)
            expect('run_command' in prompt, 'missing original uncertainty after Stop')
        call('start', id=1, session=session, input=prompt, resumeRun=identity['runId'])

        def review(event):
            if event['type'] == 'toolApproval':
                request = event['request']
                expect(not report['approvals'] and request['name'] == 'read_text_file'
                       and request['target'] == 'count.txt', 'unexpected action during recovery')
                if 'stoppedReview' in report:
                    expect(request['callId'] != report['stoppedReview'], 'reused a cancelled review')
                    expect(not host.envelope('approveTool', id=1, callId=report['stoppedReview'], allow=True)['ok'],
                           'accepted stale approval during recovery')
                report['approvals'].append(request['name'])
                call('approveTool', id=1, callId=request['callId'], allow=True)
            if event['type'] == 'toolResult':
                result = event['record']
                report['results'].append([result['name'], result['status']])

        done, _ = host.finish(1, callback=review, seconds=15)
        expect(not done.get('error') and report['results'] == [['read_text_file', 'read']], 'counter read failed')
        last = call('messagesPage', session=session)['items'][-1]
        expect(last['content'] == CASES[case].answer and not last['metadata'].get('paused'), 'no reconciliation')
        expect(counter.read_bytes() == b'1', 'counter action repeated')
        expect(call('runs', session=session)[0]['parentRun'] == identity['runId'], 'lost lineage')
        expect(not host.envelope('start', id=2, session=session, input=prompt, resumeRun=identity['runId'])['ok'],
               'stale source reused')
    finally:
        host.close()
