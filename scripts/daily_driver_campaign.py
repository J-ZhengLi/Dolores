"""Freeze and advance DD5 one paired slot at a time. Never replay an occupied slot."""
import argparse
from dataclasses import asdict
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import time
from urllib.parse import urlsplit

import desktop
from daily_driver_attempt import NODE, TASKS, attempt
from daily_driver_cases import CASES
from daily_driver_judge import NODE_IMAGE
from daily_driver_relay import Limits, validate_endpoint
from daily_driver_score import CLAIMS, SLOTS, compare, inspect_result, review_form, summarize, verdict
from daily_driver_ui import RENDER_TEST, check_source
from daily_driver_unseen import CRITERIA, FROZEN, UNSEEN
from desktop_test_support import BUNDLE, ROOT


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
             scripts / 'fixtures/daily-driver-offline.cjs', scripts / 'desktop.py', CRITERIA,
             ROOT / 'apps/dolores_flutter' / RENDER_TEST,
             ROOT / 'apps/dolores_flutter/test/support/render_fonts.dart']
    sdk = read(Path(desktop.flutter_path()).parent / 'cache/flutter.version.json')
    return dict(windows=platform.version(), python=platform.python_version(), nodeJudge=NODE_IMAGE,
                flutter=sdk['frameworkRevision'], dart=sdk['dartSdkVersion'],
                node=subprocess.check_output(['node', '--version'], text=True, timeout=10).strip(),
                drivers={p.name: digest(p.read_bytes()) for p in paths})


def build_id(bundle):
    return {name: digest((bundle / name).read_bytes()) for name in
            ('dolores_flutter_bridge.dll', 'dolores_flutter.exe', 'data/app.so', 'flutter_windows.dll')}


def freeze(directory, builds, base, limits, campaign_seconds, track, unseen=False):
    if (not directory.is_absolute() or ROOT / 'output' not in directory.resolve().parents
            or set(builds) not in ({'candidate'}, {'baseline', 'candidate'})
            or (limits.no_limits and campaign_seconds is not None)
            or (not limits.no_limits and (type(campaign_seconds) is not int or campaign_seconds <= 0))):
        raise ValueError('Expected a fresh campaign under output/, a candidate and a consistent budget mode')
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
        records[role] = dict(files=files, implementation=proof['implementation'],
                             matrixSha256=digest((matrix / 'report.json').read_bytes()))
    if len(records) == 2 and records['baseline']['implementation'] == records['candidate']['implementation']:
        raise ValueError('Baseline and candidate must be distinct builds')
    order = [f'{role}-{slot}' for slot in SLOTS for role in records]
    prompts = {c: CASES[c].prompt for c in TASKS}
    checks = NODE
    if unseen:
        if len(records) != 1 or records['candidate']['implementation']['revision'] != FROZEN['revision']:
            raise ValueError('Use the frozen candidate alone for unseen tasks')
        projects = {c: spec['sources'] for c, spec in UNSEEN.items()}
        prompts = {c: spec['prompt'] for c, spec in UNSEEN.items()}
        checks = {c: spec['check'] for c, spec in UNSEEN.items()}
        order = [f'candidate-{case}-1' for case in UNSEEN]
    calls = None if limits.no_limits else len(order) * min(limits.calls, limits.tokens // limits.provider_token_bound)
    manifest = dict(track=track, environment=env, builds=records, before=projects, order=order,
                    prompts=prompts, limits=asdict(limits), unseen=unseen,
                    endpointSha256=digest(base.encode()), campaignSeconds=campaign_seconds,
                    maxCalls=calls, maxReservedTokens=None if limits.no_limits else calls * limits.provider_token_bound,
                    maxActiveSeconds=None if limits.no_limits else len(order) * limits.active_seconds,
                    profile='fresh project chat, Review, automatic memory off, default request and task settings',
                    isolatedChecks=checks, projectImage=NODE_IMAGE,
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
    if not bundles.get(role):
        raise ValueError('Supply the frozen baseline bundle for this slot')
    if build_id(bundles[role]) != build['files']:
        raise ValueError('Build changed since freeze')
    check_source(bundles[role], build['implementation']['revision'])
    limits = Limits(**manifest['limits'])
    validate_endpoint(base, key, no_limits=limits.no_limits)
    deadline = None
    if not limits.no_limits:
        elapsed = (time.time() - manifest['startedUtc'], time.monotonic() - manifest['startedMonotonic'])
        if min(elapsed) < 0 or max(elapsed) >= manifest['campaignSeconds']:
            raise RuntimeError('Campaign deadline expired or clock changed')
        deadline = time.monotonic() + manifest['campaignSeconds'] - max(elapsed)
    row = dict(track=manifest['track'], case=case, repeat=int(repeat), role=role, status='invalid',
               manifest=fingerprint, review=review_form(case))
    folder.mkdir()
    try:
        answer = attempt(folder / 'attempt', case, base, key, limits, row,
                         bundles[role], deadline, manifest['before'][case], container=True, render=True)
        if row.get('implementation') != build['implementation']:
            row.update(status='invalid', identityFailure='Unconfirmed build identity')
            row.setdefault('reason', row['identityFailure'])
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
    unseen = manifest.get('unseen', False)
    slots = [f'{case}-1' for case in UNSEEN] if unseen else SLOTS
    for role, build in manifest['builds'].items():
        rows = {}
        for slot in slots:
            folder = directory / f'{role}-{slot}'
            if not folder.exists():
                continue
            if not (folder / 'report.json').exists():
                case, repeat = slot.split('-')
                rows[slot] = dict(case=case, repeat=int(repeat), track=manifest['track'], status='invalid')
                continue
            row = read(folder / 'report.json')
            if (row['manifest'] != fingerprint or row['role'] != role or row['track'] != manifest['track']
                    or f"{row['case']}-{row['repeat']}" != slot):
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
        if unseen:
            outcomes = {}
            for slot in slots:
                row = rows.get(slot)
                if row is None:
                    outcomes[slot] = dict(status='missing', flags=[])
                    continue
                status, flags = verdict(row)
                if row.get('implementation') != build['implementation'] or row.get('before') != manifest['before'][row['case']]:
                    status = 'invalid'
                outcomes[slot] = dict(status=status, flags=flags)
            return dict(track=manifest['track'], unseen=outcomes, allThreePassed=manifest['track'] == 'live'
                        and all(v['status'] == 'passed' for v in outcomes.values()))
        summaries[role] = summarize(rows, build['implementation'], manifest['track'])
    summaries['pairs'] = compare(summaries.get('baseline'), summaries['candidate'])
    return summaries


def record_review(directory, fingerprint, name, entry):
    if name not in load_manifest(directory, fingerprint)['order']:
        raise ValueError('Unknown slot')
    if (not isinstance(entry, dict) or set(entry) != {'receipt', 'review'}
            or not isinstance(entry['review'], dict)):
        raise ValueError('Supply only receipt and review')
    folder = directory / name
    path = folder / 'report.json'
    row = read(path)
    if (row['manifest'] != fingerprint or entry.get('receipt') != digest(path.read_bytes())
            or name != f"{row['role']}-{row['case']}-{row['repeat']}"
            or digest((folder / 'attempt/chat.png').read_bytes()) != row.get('chatSha256')):
        raise ValueError('Review does not match the receipt and image')
    row['review'] = entry['review']
    status, flags = verdict(row)
    if status not in ('passed', 'failed'):
        raise ValueError('Incomplete review or invalid attempt')
    save(folder / 'review.json', entry)
    return dict(slot=name, status=status, flags=flags)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('--directory', type=Path, required=True, help='Absolute campaign path under output/')
    commands = parser.add_subparsers(dest='command', required=True)
    setup = commands.add_parser('freeze', allow_abbrev=False, help='Prepare a live manifest without sending requests')
    setup.add_argument('--matrix', type=Path, required=True)
    setup.add_argument('--baseline-matrix', type=Path)
    setup.add_argument('--unseen', action='store_true', help='Only the three separate DD5 transfer tasks')
    setup.add_argument('--model', required=True)
    setup.add_argument('--no-limits', action='store_true',
                       help='Remove all evaluation caps, including the campaign deadline. Costs can be unbounded.')
    budget_flags = ('calls', 'active-seconds', 'wall-seconds', 'tokens', 'provider-token-bound', 'campaign-seconds')
    for flag in budget_flags:
        setup.add_argument('--' + flag, type=int, help='Required unless using --no-limits')
    advance = commands.add_parser('next', allow_abbrev=False, help='Send one attempt')
    advance.add_argument('--send-one', action='store_true', required=True)
    for cmd in (setup, advance):
        cmd.add_argument('--baseline-bundle', type=Path)
        cmd.add_argument('--candidate-bundle', type=Path, default=BUNDLE,
                         help='Windows Release folder in the frozen candidate checkout')
    review = commands.add_parser('review', help='Read receipt and completed review as JSON from stdin')
    review.add_argument('--slot', required=True, help='Claim values are ' + ', '.join(CLAIMS))
    for cmd in (advance, review, commands.add_parser('summary')):
        cmd.add_argument('--fingerprint', required=True)
    args = parser.parse_args(argv)
    if args.command == 'freeze':
        supplied = [getattr(args, flag.replace('-', '_')) is not None for flag in budget_flags]
        if (args.no_limits and any(supplied)) or (not args.no_limits and not all(supplied)):
            parser.error('Supply all six budget flags or --no-limits alone')
    directory = args.directory
    if args.command == 'summary':
        return results(directory, args.fingerprint)
    if args.command == 'review':
        return record_review(directory, args.fingerprint, args.slot, json.load(sys.stdin))
    base = os.environ.pop('DOLORES_TEST_BASE_URL', '')
    key = os.environ.pop('DOLORES_TEST_API_KEY', '')
    if args.command == 'freeze':
        validate_endpoint(base, key, no_limits=args.no_limits)
    candidate = args.candidate_bundle.resolve()
    suffix = BUNDLE.relative_to(desktop.APP)
    app = candidate.parents[len(suffix.parts) - 1] if len(candidate.parts) > len(suffix.parts) else None
    if app is None or candidate != app / suffix:
        parser.error('Expected the candidate Windows Release folder')
    desktop.require_normal_build(app=app)
    if args.command == 'freeze':
        if bool(args.baseline_bundle) != bool(args.baseline_matrix):
            parser.error('Supply both baseline paths or neither')
        builds = {'candidate': (candidate, args.matrix)}
        if args.baseline_bundle:
            builds['baseline'] = (args.baseline_bundle.resolve(), args.baseline_matrix)
        limits = Limits(args.model, args.calls, args.active_seconds, args.wall_seconds,
                        args.tokens, args.provider_token_bound, no_limits=args.no_limits)
        fingerprint = freeze(directory, builds, base, limits, args.campaign_seconds, 'live', args.unseen)
        manifest = load_manifest(directory, fingerprint)
        return dict(fingerprint=fingerprint, attempts=len(manifest['order']), model=args.model, noLimits=args.no_limits,
                    maxCalls=manifest['maxCalls'], maxReservedTokens=manifest['maxReservedTokens'],
                    maxActiveSeconds=manifest['maxActiveSeconds'], campaignSeconds=args.campaign_seconds)
    bundles = {'candidate': candidate}
    if args.baseline_bundle:
        bundles['baseline'] = args.baseline_bundle.resolve()
    name, answer = run_next(directory, args.fingerprint, bundles, base, key)
    receipt = directory / name / 'report.json'
    row = read(receipt)
    return dict(slot=name, answer=answer, status=row['status'], independent=row.get('independent'),
                form=dict(receipt=digest(receipt.read_bytes()), review=row['review']))


if __name__ == '__main__':
    try:
        print(json.dumps(main(), indent=2))
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error)) from None
