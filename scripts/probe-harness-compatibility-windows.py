"""HC00: owned Windows bundle, job cleanup and WebView2 discovery. No profiles."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time
import winreg

ROOT = Path(__file__).resolve().parents[1]
K = c.WinDLL('kernel32', use_last_error=True)


class Startup(c.Structure):
    _fields_ = [('cb', w.DWORD), ('reserved', w.LPWSTR), ('desktop', w.LPWSTR),
                ('title', w.LPWSTR), ('x', w.DWORD), ('y', w.DWORD),
                ('xs', w.DWORD), ('ys', w.DWORD), ('xc', w.DWORD),
                ('yc', w.DWORD), ('fill', w.DWORD), ('flags', w.DWORD),
                ('show', w.WORD), ('count', w.WORD), ('bytes', c.c_void_p),
                ('stdin', w.HANDLE), ('stdout', w.HANDLE), ('stderr', w.HANDLE)]


class Process(c.Structure):
    _fields_ = [('process', w.HANDLE), ('thread', w.HANDLE), ('pid', w.DWORD), ('tid', w.DWORD)]


class BasicLimit(c.Structure):
    _fields_ = [('process_time', c.c_int64), ('job_time', c.c_int64),
                ('flags', w.DWORD), ('min_working_set', c.c_size_t),
                ('max_working_set', c.c_size_t), ('active_processes', w.DWORD),
                ('affinity', c.c_size_t), ('priority', w.DWORD), ('scheduling', w.DWORD)]


class Limits(c.Structure):
    _fields_ = [('basic', BasicLimit), ('io', c.c_uint64 * 6),
                ('process_memory', c.c_size_t), ('job_memory', c.c_size_t),
                ('peak_process', c.c_size_t), ('peak_job', c.c_size_t)]


class Memory(c.Structure):
    _fields_ = [('cb', w.DWORD), ('faults', w.DWORD)] + [(name, c.c_size_t) for name in
                ('peak_working', 'working', 'peak_paged', 'paged', 'peak_nonpaged', 'nonpaged', 'pagefile', 'peak_pagefile')]


def api(name, args, result=w.BOOL):
    fn = getattr(K, name)
    fn.argtypes, fn.restype = args, result
    return fn


close = api('CloseHandle', [w.HANDLE])
wait = api('WaitForSingleObject', [w.HANDLE, w.DWORD], w.DWORD)
open_process = api('OpenProcess', [w.DWORD, w.BOOL, w.DWORD], w.HANDLE)
create_job = api('CreateJobObjectW', [c.c_void_p, w.LPCWSTR], w.HANDLE)
set_limits = api('SetInformationJobObject', [w.HANDLE, c.c_int, c.c_void_p, w.DWORD])
assign = api('AssignProcessToJobObject', [w.HANDLE, w.HANDLE])
resume = api('ResumeThread', [w.HANDLE], w.DWORD)
terminate = api('TerminateProcess', [w.HANDLE, w.UINT])
create_process = api('CreateProcessW', [w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p,
                    w.BOOL, w.DWORD, c.c_void_p, w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process)])
times = api('GetProcessTimes', [w.HANDLE] + [c.POINTER(w.FILETIME)] * 4)
memory_info = c.WinDLL('psapi').GetProcessMemoryInfo
memory_info.argtypes = [w.HANDLE, c.POINTER(Memory), w.DWORD]
memory_info.restype = w.BOOL


def checked(ok):
    if not ok:
        raise c.WinError(c.get_last_error())


def cpu(handle):
    values = [w.FILETIME() for _ in range(4)]
    checked(times(handle, *[c.byref(v) for v in values]))
    return sum((v.dwHighDateTime << 32) + v.dwLowDateTime for v in values[2:]) / 10_000_000


def await_file(path, timeout=10):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if path.exists():
            try:
                return json.loads(path.read_text())
            except (ValueError, PermissionError):
                pass
        time.sleep(.02)
    raise TimeoutError(f'Worker did not become ready: {path}')


def webview_inventory():
    versions = []
    for hive, label in ((winreg.HKEY_LOCAL_MACHINE, 'machine'), (winreg.HKEY_CURRENT_USER, 'user')):
        for view in (winreg.KEY_WOW64_32KEY, winreg.KEY_WOW64_64KEY):
            try:
                with winreg.OpenKey(hive, r'SOFTWARE\Microsoft\EdgeUpdate\Clients', 0, winreg.KEY_READ | view) as parent:
                    for i in range(winreg.QueryInfoKey(parent)[0]):
                        with winreg.OpenKey(parent, winreg.EnumKey(parent, i)) as key:
                            try:
                                name = winreg.QueryValueEx(key, 'name')[0]
                                version = winreg.QueryValueEx(key, 'pv')[0]
                                if 'webview' in name.lower():
                                    versions.append({'scope': label, 'name': name, 'version': version})
                            except OSError:
                                pass
            except OSError:
                pass
    return versions


def run(node, node_license, directory):
    output = (ROOT / 'output').resolve()
    directory = directory.resolve()
    if not directory.is_relative_to(output) or directory == output or directory.exists():
        raise ValueError('Use a fresh absolute directory beneath output/.')
    if hashlib.sha256(node.read_bytes()).hexdigest() != 'd702daa815eabbff763c7d3808e235cf031cf2ca70211b56847bc72f51e240e5':
        raise ValueError('Select the verified official Node 24.22.1 win-x64 executable.')
    directory.mkdir(parents=True)
    bundle = directory / 'Dolores 插件 runtime'
    bundle.mkdir()
    shutil.copyfile(node, bundle / 'node.exe')
    if hashlib.sha256(node_license.read_bytes()).hexdigest() != '5888dbb9a1d2b18f2c3e6c5f6af1b39de658372b402a0577b002777f14c62ace':
        raise ValueError('Select the full official Node 24.22.1 LICENSE.')
    shutil.copyfile(node_license, bundle / 'NODE-LICENSE')
    source = ROOT / 'adapters/dsh'
    shutil.copytree(source / 'node_modules', bundle / 'node_modules')
    shutil.copytree(source / 'probes/vendor', bundle / 'probes/vendor')
    for filename in ('host.mjs', 'lifecycle-worker.mjs'):
        shutil.copyfile(source / 'probes' / filename, bundle / 'probes' / filename)
    shutil.copyfile(source / 'package.json', bundle / 'package.json')
    lock = json.loads((source / 'package-lock.json').read_text())
    inventory = []
    for location, package in lock['packages'].items():
        if not location:
            continue
        installed = bundle / location
        notices = [p for p in installed.iterdir() if p.is_file() and p.name.lower().startswith(('license', 'notice', 'copying'))]
        if not notices:
            raise ValueError(f'Missing dependency notice: {location}')
        inventory.append({'package': location.removeprefix('node_modules/'), 'version': package['version'],
                          'integrity': package['integrity'], 'notices': [str(p.relative_to(bundle)) for p in notices]})
    (bundle / 'DEPENDENCIES.json').write_text(json.dumps({'node':'24.22.1','packages':inventory},indent=2),encoding='utf-8')
    command = [str(bundle / 'node.exe'), '--experimental-transform-types', str(bundle / 'probes/lifecycle-worker.mjs')]
    unrelated_ready = directory / 'unrelated.json'
    unrelated = subprocess.Popen(command + [str(unrelated_ready), 'leaf'], stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
    job = None
    process = Process()
    child_handle = None
    try:
        await_file(unrelated_ready)
        job = create_job(None, None)
        checked(job)
        limits = Limits()
        limits.basic.flags = 0x2000 | 0x8  # kill on close + process limit; lifecycle containment only.
        limits.basic.active_processes = 16
        checked(set_limits(job, 9, c.byref(limits), c.sizeof(limits)))
        ready = directory / 'owned.json'
        startup = Startup()
        startup.cb = c.sizeof(startup)
        text = c.create_unicode_buffer(subprocess.list2cmdline(command + [str(ready), 'parent']))
        started = time.monotonic()
        checked(create_process(None, text, None, None, False, 0x4 | 0x08000000,
                               None, str(bundle), c.byref(startup), c.byref(process)))
        checked(assign(job, process.process))
        if resume(process.thread) == 0xffffffff:
            raise c.WinError(c.get_last_error())
        owned = await_file(ready)
        cold_ms = (time.monotonic() - started) * 1000
        child = await_file(Path(str(ready) + '.child'))
        assert child['pid'] == owned['child']
        child_handle = open_process(0x100000 | 0x1000, False, child['pid'])
        checked(child_handle)
        before = cpu(process.process)
        time.sleep(1)
        idle_cpu = cpu(process.process) - before
        memory = Memory()
        memory.cb = c.sizeof(memory)
        checked(memory_info(process.process, c.byref(memory), c.sizeof(memory)))
        stopping = time.monotonic()
        checked(close(job))
        job = None
        assert wait(process.process, 2000) == 0
        assert wait(child_handle, 2000) == 0
        shutdown_ms = (time.monotonic() - stopping) * 1000
        assert unrelated.poll() is None, 'Unrelated worker was terminated'
        webview = webview_inventory()
        receipt = {'platform': sys.platform, 'node': owned['version'], 'coldStartMs': cold_ms,
                   'idleCpuSecondsPerSecond': idle_cpu, 'workingSetBytes': memory.working,
                   'shutdownMs': shutdown_ms, 'descendantExited': True, 'unrelatedSurvived': True,
                   'webview2Registered': webview, 'webviewRendered': False,
                   'scope': 'real Windows process lifecycle; no model, channel or UI render'}
        (directory / 'receipt.json').write_text(json.dumps(receipt, indent=2), encoding='utf-8')
        print(json.dumps(receipt, indent=2))
    finally:
        if job:
            close(job)
        if process.process:
            # Also covers an assignment failure while the owned process is suspended.
            if wait(process.process, 0) != 0:
                terminate(process.process, 1)
                wait(process.process, 2000)
            close(process.process)
        if process.thread:
            close(process.thread)
        if child_handle:
            close(child_handle)
        if unrelated.poll() is None:
            unrelated.terminate()
        unrelated.wait(timeout=5)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--node-license', type=Path, required=True)
    parser.add_argument('--directory', type=Path, required=True)
    args = parser.parse_args()
    run(args.node.resolve(), args.node_license.resolve(), args.directory)
