"""Freeze and advance DD5 one paired slot at a time. Never replay an occupied slot."""
from dataclasses import asdict
import hashlib
import json
import platform
import subprocess
import time
from urllib.parse import urlsplit

from daily_driver_attempt import NODE, TASKS, attempt
from daily_driver_cases import CASES
from daily_driver_judge import NODE_IMAGE
from daily_driver_relay import Limits
from daily_driver_score import SLOTS, compare, inspect_result, review_form, summarize
from daily_driver_ui import RENDER_TEST, check_source
from desktop_test_support import ROOT


def digest(data):
    return hashlib.sha256(data).hexdigest()


def read(path):
    return json.loads(path.read_text(encoding='utf-8'))


def save(path, data):
    with path.open('x', encoding='utf-8') as stream:
        json.dump(data, stream, indent=2)


def environment():
    scripts = ROOT / 'scripts'
    paths = [*scripts.glob('daily_driver_*.py'), scripts / 'test-daily-driver.py',
             scripts / 'desktop_test_support.py', scripts / 'run-regressions.py',
             scripts / 'fixtures/daily-driver-offline.cjs', scripts / 'desktop.py',
             ROOT / 'apps/dolores_flutter' / RENDER_TEST,
             ROOT / 'apps/dolores_flutter/test/support/render_fonts.dart']
    return dict(windows=platform.version(), python=platform.python_version(), nodeJudge=NODE_IMAGE,
                node=subprocess.check_output(['node', '--version'], text=True, timeout=10).strip(),
                drivers={p.name: digest(p.read_bytes()) for p in paths})


def build_id(bundle):
    return {name: digest((bundle / name).read_bytes()) for name in
            ('dolores_flutter_bridge.dll', 'dolores_flutter.exe', 'data/app.so', 'flutter_windows.dll')}


def freeze(directory, builds, base, limits, campaign_seconds, track):
    if (not directory.is_absolute() or ROOT / 'output' not in directory.resolve().parents
            or set(builds) not in ({'candidate'}, {'baseline', 'candidate'})
            or type(campaign_seconds) is not int or campaign_seconds <= 0):
        raise ValueError('Expected a fresh campaign under output/, a candidate and a bounded duration')
    if track not in ('live', 'loopback') or (track == 'loopback' and urlsplit(base).hostname != '127.0.0.1'):
        raise ValueError('Loopback checks must use the local fixture')
    env = environment()
    projects, records = {}, {}
    for role in ('baseline', 'candidate'):
        if role not in builds:
            continue
        bundle, matrix = builds[role]
        proof = read(matrix / 'report.json')
        files = build_id(bundle)
        check_source(bundle, proof['implementation']['revision'])
        if (proof['bridgeSha256'] != files['dolores_flutter_bridge.dll']
                or proof['appSha256'] != files['dolores_flutter.exe']
                or proof['driverSha256']['daily_driver_cases.py'] != env['drivers']['daily_driver_cases.py']
                or proof['liveRequests'] != 0 or (role == 'candidate' and not proof['ok'])):
            raise ValueError('Scripted evidence does not qualify this build')
        for case in TASKS:
            row = read(matrix / case / 'report.json')
            if (row['implementation'] != proof['implementation'] or row['bridgeSha256'] != proof['bridgeSha256']
                    or row['input'] != CASES[case].prompt or projects.setdefault(case, row['before']) != row['before']):
                raise ValueError('Project inputs or product identity changed')
        records[role] = dict(files=files, implementation=proof['implementation'])
    if len(records) == 2 and records['baseline']['implementation'] == records['candidate']['implementation']:
        raise ValueError('Baseline and candidate must be distinct builds')
    order = [f'{role}-{slot}' for slot in SLOTS for role in records]
    calls = len(order) * min(limits.calls, limits.tokens // limits.provider_token_bound)
    manifest = dict(track=track, environment=env, builds=records, before=projects, order=order,
                    prompts={c: CASES[c].prompt for c in TASKS}, limits=asdict(limits),
                    endpointSha256=digest(base.encode()), campaignSeconds=campaign_seconds,
                    maxCalls=calls, maxReservedTokens=calls * limits.provider_token_bound,
                    maxActiveSeconds=len(order) * limits.active_seconds,
                    profile='fresh project chat, Review, automatic memory off, default request and task settings',
                    isolatedNodeChecks=NODE, projectNode=NODE_IMAGE,
                    startedUtc=time.time(), startedMonotonic=time.monotonic())
    directory.mkdir(parents=True)
    path = directory / 'manifest.json'
    save(path, manifest)
    return digest(path.read_bytes())


def load_manifest(directory, fingerprint):
    if not directory.is_absolute() or ROOT / 'output' not in directory.resolve().parents:
        raise ValueError('Campaign must be under output/')
    raw = (directory / 'manifest.json').read_bytes()
    if digest(raw) != fingerprint:
        raise ValueError('Manifest changed')
    return json.loads(raw)


def run_next(directory, fingerprint, bundles, base, key):
    manifest = load_manifest(directory, fingerprint)
    if manifest['environment'] != environment() or manifest['endpointSha256'] != digest(base.encode()):
        raise ValueError('Driver, runtime or endpoint changed')
    for name in manifest['order']:
        folder = directory / name
        if not folder.exists():
            break
        if not (folder / 'report.json').is_file() or (folder / 'attempt/profile').exists():
            raise RuntimeError('Unreconciled attempt. Inspect the retained work before continuing.')
    else:
        raise ValueError('No unrun slots')
    role, case, repeat = name.split('-')
    build = manifest['builds'][role]
    if build_id(bundles[role]) != build['files']:
        raise ValueError('Build changed since freeze')
    check_source(bundles[role], build['implementation']['revision'])
    elapsed = (time.time() - manifest['startedUtc'], time.monotonic() - manifest['startedMonotonic'])
    if min(elapsed) < 0 or max(elapsed) >= manifest['campaignSeconds']:
        raise RuntimeError('Campaign deadline expired or clock changed')
    deadline = time.monotonic() + manifest['campaignSeconds'] - max(elapsed)
    row = dict(track=manifest['track'], case=case, repeat=int(repeat), role=role, status='invalid',
               manifest=fingerprint, review=review_form(case))
    folder.mkdir()
    try:
        answer = attempt(folder / 'attempt', case, base, key, Limits(**manifest['limits']), row,
                         bundles[role], deadline, manifest['before'][case], container=True, render=True)
        if row.get('implementation') != build['implementation']:
            row.update(status='invalid', reason='Unconfirmed build identity')
        inspect_result(folder / 'attempt/project', row)
        return name, answer
    except BaseException as error:
        row.update(status='invalid', driverFailure=type(error).__name__)
        raise
    finally:
        save(folder / 'report.json', row)


def results(directory, fingerprint):
    manifest = load_manifest(directory, fingerprint)
    summaries = {}
    for role, build in manifest['builds'].items():
        rows = {}
        for slot in SLOTS:
            folder = directory / f'{role}-{slot}'
            if not folder.exists():
                continue
            if not (folder / 'report.json').exists():
                case, repeat = slot.split('-')
                rows[slot] = dict(case=case, repeat=int(repeat), track=manifest['track'], status='invalid')
                continue
            row = read(folder / 'report.json')
            if row['manifest'] != fingerprint or row['role'] != role:
                raise ValueError('Mismatched attempt receipt')
            image = folder / 'attempt/chat.png'
            if not image.is_file() or digest(image.read_bytes()) != row.get('chatSha256'):
                row['status'] = 'invalid'
            if (folder / 'review.json').exists():
                review = read(folder / 'review.json')
                if review['receipt'] != digest((folder / 'report.json').read_bytes()):
                    raise ValueError('Review does not match the receipt')
                row['review'] = review['review']
            rows[slot] = row
        summaries[role] = summarize(rows, build['implementation'], manifest['track'])
    summaries['pairs'] = compare(summaries.get('baseline'), summaries['candidate'])
    return summaries
