"""Render a saved public DD5 reply after the worker and provider relay have stopped."""
import hashlib
import os
from pathlib import Path
import runpy
import subprocess

import desktop
from desktop_test_support import ROOT


RENDER_TEST = Path('test/native_daily_driver_review_test.dart')


def check_source(bundle, revision):
    app = bundle.parents[4]
    if (app.name != 'dolores_flutter' or
            subprocess.run(['git', 'diff', '--quiet', revision, '--', 'lib', 'pubspec.yaml', 'pubspec.lock'],
                           cwd=app, timeout=15).returncode):
        raise ValueError('Use the Flutter sources matching this bridge revision')
    return app


def render_chat(directory, bundle, report, answer):
    profile = directory / 'profile'
    if ROOT / 'output' not in profile.resolve().parents or not (profile / 'data').is_dir():
        raise ValueError('Expected a disposable public profile')
    app = check_source(bundle, report['implementation']['revision'])
    test = app / RENDER_TEST
    source = (desktop.APP / RENDER_TEST).read_bytes()
    # A pre-fix checkout lacks the observer. Never replace an existing test.
    created = not test.exists()
    if created:
        with test.open('xb') as stream:
            stream.write(source)
    elif test.read_bytes() != source:
        raise ValueError('The review test differs between builds')
    try:
        env = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'PATH', 'PATHEXT', 'ComSpec', 'ProgramFiles',
                                         'ProgramFiles(x86)', 'ProgramData', 'USERPROFILE', 'APPDATA',
                                         'LOCALAPPDATA', 'PUB_CACHE', 'TMP', 'TEMP') if k in os.environ}
        env.update(DOLORES_DATA_DIR=str(profile / 'data'), DOLORES_GLOBAL_SKILLS_DIR=str(profile / 'skills'),
                   DOLORES_AUDIT_LIBRARY=str(bundle / 'dolores_flutter_bridge.dll'),
                   DOLORES_DD_SESSION=report['session'], DOLORES_DD_OUTPUT=str(ROOT / 'output'),
                   FLUTTER_SUPPRESS_ANALYTICS='true', DART_SUPPRESS_ANALYTICS='true')
        if report.get('lastRole') is None and report['status'] == 'failed' and not answer:
            env['DOLORES_DD_EMPTY_CHAT'] = '1'
        (profile / 'expected.txt').write_bytes(answer.encode())
        command = [desktop.flutter_path(), '--no-version-check', 'test', '--no-pub', str(RENDER_TEST)]
        with subprocess.Popen(command, cwd=app, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT) as child:
            try:
                if child.wait(timeout=90):
                    raise RuntimeError('Could not verify the reopened public answer in Flutter')
            finally:
                if child.poll() is None:
                    runpy.run_path(str(ROOT / 'scripts/run-regressions.py'))['stop_process'](child)
        image = (profile / 'chat.png').read_bytes()
        with (directory / 'chat.png').open('xb') as stream:
            stream.write(image)
        report['chatSha256'] = hashlib.sha256(image).hexdigest()
    finally:
        if created and test.read_bytes() == source:
            test.unlink()
