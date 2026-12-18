"""Isolated Node checks and offline sandboxed Edge checks for DD0."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
from tempfile import TemporaryDirectory

from daily_driver_cases import CASES
from desktop_test_support import ROOT


NODE_CASES = ('R2', 'R3', 'R4', 'M1', 'M3', 'M4', 'M5')
BROWSER_CASES = ('R5', 'M2')
NODE_IMAGE = 'node@sha256:6b33b0be1647d1a577f9cebb6c8fc2587cc02c98c9956af8d0289df1791a3d10'
DOCKER = ['docker', '--context', 'desktop-linux']
SCRIPTS = ('test-daily-driver.py', 'daily_driver_cases.py', 'daily_driver_restart.py', 'desktop_test_support.py')

# Only return a known failure category. Node output can contain arbitrary text.
BOOT = """
import base64, json, pathlib, runpy, signal, sys
signal.alarm(60)
data = json.load(sys.stdin)
for name, code in data['scripts'].items():
    pathlib.Path(name).write_text(code)
sys.path.insert(0, '/work')
judge = runpy.run_path('test-daily-driver.py')['judge']
project = pathlib.Path('/work/project')
project.mkdir()
for name, content in data['files'].items():
    path = project / name
    path.parent.mkdir(exist_ok=True)
    path.write_bytes(base64.b64decode(content))
try:
    judge(project, data['case'], data['before'], 0, '')
except AssertionError as error:
    print(next((s for s in data['categories'] if str(error).startswith(s)), 'check failed'))
else:
    print('ok')
"""
CATEGORIES = ('unexpected diff', 'original must fail an assertion', 'failed -e', 'failed check.cjs',
              'failed build.cjs', 'failed smoke.cjs', 'failed export.cjs', 'failed regression.cjs',
              'incomplete rename', 'invalid build artifact', 'lost local parser edit', 'missing helper',
              'wrong filtered export', 'wrong unseen export', 'check failed')


def public_files(project, case):
    allowed = CASES[case].files.keys() | CASES[case].changed | {'notes.txt', 'untracked.txt'}
    return checked_files(project, allowed)


def checked_files(project, allowed):
    directories = {p.as_posix() for name in allowed for p in Path(name).parents}
    result = {}
    size = 0
    folders = [project]
    while folders:
        folder = folders.pop()
        meta = folder.lstat()
        if not stat.S_ISDIR(meta.st_mode) or meta.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise AssertionError('unexpected folder alias')
        for path in folder.iterdir():
            name = path.relative_to(project).as_posix()
            if name == '.git':
                continue
            if name in directories:
                folders.append(path)
                continue
            if name not in allowed:
                raise AssertionError('unexpected diff')
            info = path.lstat()
            size += info.st_size
            if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or size > 8 * 1024 * 1024
                    or info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT):
                raise AssertionError('unsafe fixture file')
            result[name] = path.read_bytes()
    return result


def browser_judge(case, files):
    assets = {k: base64.b64encode(files[k]).decode() for k in CASES[case].changed}
    script = ROOT / 'scripts/fixtures/daily-driver-offline.cjs'
    stop = runpy.run_path(str(ROOT / 'scripts/run-regressions.py'))['stop_process']
    with TemporaryDirectory(dir=ROOT / 'output') as folder:
        env = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'PATH', 'PATHEXT', 'ComSpec',
                                         'ProgramFiles', 'ProgramFiles(x86)') if k in os.environ}
        env.update(TEMP=folder, TMP=folder, USERPROFILE=folder)
        # Edge resolves the Windows profile layout before accepting its disposable data directory.
        for key, subdir in (('LOCALAPPDATA', 'Local'), ('APPDATA', 'Roaming')):
            path = Path(folder) / 'AppData' / subdir
            path.mkdir(parents=True)
            env[key] = str(path)
        cmd = ['node', script, '-', case, Path(folder) / 'edge']
        with subprocess.Popen(cmd, cwd=folder, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as child:
            try:
                output, _ = child.communicate(json.dumps(assets).encode(), timeout=45)
            finally:
                if child.poll() is None:
                    stop(child)
        if child.returncode == 3:
            raise AssertionError('Leaked sort into Blue')
        if child.returncode == 2:
            raise AssertionError('offline check failed')
        if child.returncode or not re.fullmatch(rb'\d+\.\d+\.\d+\.\d+', output.strip()):
            raise RuntimeError('Sandboxed Edge judge unavailable')
        return output.decode().strip()


def isolated_judge(project, case, before, writes, answer):
    if case not in NODE_CASES + BROWSER_CASES:
        raise ValueError('Expected a Node or browser case')
    files = public_files(project, case)
    after = {k: hashlib.sha256(v).hexdigest() for k, v in files.items()}
    if {k for k in before.keys() | after.keys() if before.get(k) != after.get(k)} != CASES[case].changed:
        raise AssertionError('unexpected diff')
    if case in BROWSER_CASES:
        return browser_judge(case, files)
    context = subprocess.check_output([*DOCKER, 'context', 'inspect', 'desktop-linux', '--format',
                                       '{{.Endpoints.docker.Host}}'], text=True, timeout=10).strip()
    if context != 'npipe:////./pipe/dockerDesktopLinuxEngine':
        raise RuntimeError('Local Docker Desktop for Linux is required')
    data = dict(case=case, before=before, categories=CATEGORIES,
                scripts={s: Path(__file__).with_name(s).read_text(encoding='utf-8') for s in SCRIPTS},
                files={k: base64.b64encode(v).decode() for k, v in files.items()})
    cmd = [*DOCKER, 'run', '--rm', '--init', '-i', '--pull=never', '--network=none', '--read-only',
           '--user=node', '--cap-drop=ALL', '--security-opt=no-new-privileges', '--log-driver=none',
           '--memory=256m', '--memory-swap=256m', '--cpus=1', '--pids-limit=48',
           '--tmpfs=/work:rw,noexec,nosuid,nodev,size=64m,mode=1777', '-w', '/work',
           '--entrypoint=/usr/bin/python3', NODE_IMAGE, '-I', '-B', '-c', BOOT]
    output = subprocess.check_output(cmd, input=json.dumps(data).encode(), stderr=subprocess.DEVNULL, timeout=75)
    verdict = output.decode('ascii').strip()
    if verdict in CATEGORIES:
        raise AssertionError(verdict)
    if verdict != 'ok':
        raise RuntimeError('Missing isolated verdict')
