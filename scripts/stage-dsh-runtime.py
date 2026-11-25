"""Stage the pinned DSH runtime for Windows experiments and release qualification."""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import time
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'adapters/dsh'
NODE_LICENSE = '5888dbb9a1d2b18f2c3e6c5f6af1b39de658372b402a0577b002777f14c62ace'
RUNTIME_DIR = 'dsh-runtime'
INVENTORY = 'DEPENDENCIES.json'
NODE_NOTICE = 'NODE-LICENSE'
WEB_SOURCE = 'web-build/'
WEB_NOTICES = 'web-notices/'
WEB_ROOT_FILES = {'web/index.html', 'web/panel.js', 'web/panel.css', 'web/clients/dsh-im.js'}
WEB_GENUI = {'echarts-core', 'echarts-full', 'icons', 'maplibre', 'mermaid', 'standalone-runtime', 'three'}
ENTRYPOINTS = (
    'baseline.json', 'contracts.mjs', 'package.json', 'package-lock.json',
    'transport/framing.mjs', 'transport/peer.mjs',
    'runtime/broker.mjs', 'runtime/host.mjs', 'runtime/ipc.mjs', 'runtime/bundles.mjs',
    'runtime/agent.mjs', 'runtime/tools.mjs', 'runtime/storage.mjs', 'runtime/llm.mjs',
    'runtime/authority.mjs', 'runtime/session-query.mjs',
    'runtime/channel-services.mjs', 'runtime/text-channel.mjs',
    'runtime/vendor/inbox.mjs', 'runtime/vendor/LICENSE',
    'web-build/package.json', 'web-build/package-lock.json', 'web-build/index.html',
    'web-build/panel.css', 'web-build/panel.jsx', 'web-build/bridge.mjs',
    'web-build/services.mjs', 'web-build/build.mjs',
)


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def pinned_dependencies(baseline, lock=None):
    if lock is None:
        lock = json.loads((SOURCE / 'package-lock.json').read_text(encoding='utf-8'))
    packages = lock.get('packages') if isinstance(lock, dict) else None
    components = baseline.get('corePackages') if isinstance(baseline, dict) else None
    if not isinstance(packages, dict) or not isinstance(components, list) or not components:
        raise ValueError('Invalid DSH baseline or lockfile.')
    expected = {}
    for item in components:
        if not isinstance(item, dict) or not all(
            isinstance(item.get(key), str) and item[key] for key in ('name', 'version', 'integrity')
        ):
            raise ValueError('Invalid DSH component in the baseline.')
        entry = 'node_modules/' + item['name']
        if not safe_member(entry) or entry in expected:
            raise ValueError(f'Invalid or repeated DSH package path: {entry}')
        expected[entry] = item
    if set(packages) - {''} != set(expected):
        raise ValueError('The pinned DSH dependencies differ from the baseline.')
    for name, item in expected.items():
        locked = packages[name]
        if (not isinstance(locked, dict)
                or locked.get('version') != item['version'] or locked.get('integrity') != item['integrity']
                or locked.get('hasInstallScript') or locked.get('link')
                or not isinstance(locked.get('resolved'), str)
                or not locked['resolved'].startswith('https://registry.npmjs.org/')):
            raise ValueError(f'Unreviewed DSH dependency: {name}')
    return {name: packages[name] for name in expected if not packages[name].get('dev')}


def safe_member(path):
    return (len(path) <= 240 and re.fullmatch(r'[@a-zA-Z0-9_./+-]+', path) is not None
            and all(part and not part.endswith('.') and not re.fullmatch(
                r'(?i)(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\..*)?', part)
                for part in path.split('/')))


def validate_paths(files):
    paths = {}
    for name in files:
        if not safe_member(name):
            raise ValueError(f'Unsafe DSH runtime filename: {name}')
        ancestor = name
        while ancestor:
            if paths.setdefault(ancestor.lower(), ancestor) != ancestor:
                raise ValueError(f'Conflicting DSH runtime filename: {name}')
            ancestor = ancestor.rpartition('/')[0]
            if ancestor in files:
                raise ValueError(f'DSH runtime file and directory conflict: {name}')


def web_packages(baseline, lock):
    pins = {item['name']: item for item in baseline['pluginCandidates']}
    if lock['packages']['node_modules/@changfenhuang/dsh-genui']['integrity'] != pins[
            '@changfenhuang/dsh-genui']['integrity']:
        raise ValueError('GenUI browser code differs from the DSH baseline.')
    packages = {}
    for path, item in sorted(lock['packages'].items()):
        if not path or item.get('dev'):
            continue
        name = path.rsplit('node_modules/', 1)[1]
        if (not safe_member(path) or not item['resolved'].startswith('https://registry.npmjs.org/')
                or not item['integrity'].startswith('sha512-') or item.get('link')):
            raise ValueError(f'Unreviewed browser dependency: {path}')
        packages[path] = dict(package=name, version=item['version'], source=item['resolved'],
                              integrity=item['integrity'], license=item.get('license') or 'See license')
    channel = pins['@xmanrui/dsh-im']
    packages['client/dsh-im'] = dict(package=channel['name'], version=channel['version'],
                                    source=channel['tarball'], integrity=channel['integrity'],
                                    license=channel['license'])
    return packages


def validate_web(read_json, files, baseline, inventory):
    packages = web_packages(baseline, read_json(WEB_SOURCE + 'package-lock.json'))
    for path, record in packages.items():
        prefix = WEB_NOTICES + path + '/'
        record['notices'] = sorted(name for name in files if name.startswith(prefix)
                                   and '/' not in name[len(prefix):])
        if not record['notices']:
            raise ValueError(f'Missing browser dependency license: {path}')
    if list(packages.values()) != inventory.get('webPackages'):
        raise ValueError('Web dependency notices differ from the locked runtime.')
    assets = {name for name in files if name.startswith('web/')}
    required = WEB_ROOT_FILES | {f'web/genui/{name}.js' for name in WEB_GENUI}
    if not required <= assets or any(
            path not in required and not re.fullmatch(
                r'web/(?:fonts/[^/]+\.(?:ttf|woff2?)|chunks/[^/]+\.js)', path)
            for path in assets):
        raise ValueError('Missing or unexpected local browser assets.')
    return assets | {name for item in packages.values() for name in item['notices']}


def stage_web(staging, directory, baseline, npm_install, env):
    build = directory / 'web-build'
    shutil.copytree(staging / WEB_SOURCE, build)
    subprocess.run(npm_install + ['--legacy-peer-deps'], cwd=build, env=env, check=True, timeout=180)
    packages = web_packages(baseline, json.loads((build / 'package-lock.json').read_text('utf-8')))
    channel = packages['client/dsh-im']
    with urlopen(channel['source'], timeout=45) as response:
        payload = response.read(32 * 1024 * 1024 + 1)
    if ('sha512-' + base64.b64encode(hashlib.sha512(payload).digest()).decode()
            != channel['integrity']):
        raise ValueError('dsh-im browser code differs from the DSH baseline.')
    with tarfile.open(fileobj=io.BytesIO(payload), mode='r:gz') as archive:
        client = staging / 'web/clients'
        client.mkdir(parents=True)
        (client / 'dsh-im.js').write_bytes(archive.extractfile('package/lib/client.js').read())
        for name in ('LICENSE', 'THIRD_PARTY_NOTICES.md'):
            target = staging / WEB_NOTICES / 'client/dsh-im' / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(archive.extractfile('package/' + name).read())
    for path, record in packages.items():
        target = staging / WEB_NOTICES / path
        if path != 'client/dsh-im':
            target.mkdir(parents=True, exist_ok=True)
            for source in (build / path).iterdir():
                if source.is_file() and source.name.lower().startswith(
                        ('license', 'copying', 'notice', 'third_party_notices')):
                    shutil.copyfile(source, target / source.name)
        record['notices'] = sorted(p.relative_to(staging).as_posix() for p in target.iterdir())
    subprocess.run([str(staging / 'node.exe'), 'build.mjs', str(staging / 'web')],
                   cwd=build, env=env, check=True, timeout=120)
    return list(packages.values())


def validate_inventory(read_json, files):
    """Check an exact staged payload or the same files inside a verified ZIP."""
    inventory = read_json(INVENTORY)
    baseline = read_json('baseline.json')
    locked = pinned_dependencies(baseline, read_json('package-lock.json'))
    node = baseline.get('node')
    if (not isinstance(node, dict) or not isinstance(node.get('version'), str)
            or not isinstance(inventory, dict) or inventory.get('schema') != 1
            or inventory.get('node') != node['version']):
        raise ValueError('DSH runtime inventory does not match its baseline.')
    if files != inventory.get('files'):
        raise ValueError('DSH runtime files differ from the staging inventory.')
    if (not set(ENTRYPOINTS) <= files.keys() or 'node.exe' not in files
            or files['node.exe'] != node.get('sha256') or files.get(NODE_NOTICE) != NODE_LICENSE):
        raise ValueError('DSH runtime entrypoints, Node or its full license are missing or changed.')
    validate_paths({*files, INVENTORY})
    packages = []
    shims = set()
    for entry, package in sorted(locked.items()):
        metadata = read_json(entry + '/package.json')
        if (not isinstance(metadata, dict) or metadata.get('name') != entry.removeprefix('node_modules/')
                or metadata.get('version') != package['version']):
            raise ValueError(f'DSH dependency identity changed: {entry}')
        names = metadata.get('bin', {})
        if isinstance(names, str):
            names = [metadata['name'].rsplit('/', 1)[-1]]
        elif not isinstance(names, dict):
            raise ValueError(f'Invalid DSH package executable metadata: {entry}')
        shims.update(f'node_modules/.bin/{name}{suffix}' for name in names for suffix in ('', '.cmd', '.ps1'))
        notices = sorted(name for name in files if name.rpartition('/')[0] == entry
                         and name.rpartition('/')[2].lower().startswith(('license', 'notice', 'copying')))
        if not notices:
            raise ValueError(f'DSH dependency is missing its license: {entry}')
        packages.append({
            'package': metadata['name'], 'version': metadata['version'],
            'integrity': package['integrity'], 'notices': notices,
        })
    web_files = validate_web(read_json, files, baseline, inventory)
    allowed = {*ENTRYPOINTS, 'node.exe', NODE_NOTICE, 'node_modules/.package-lock.json', *shims, *web_files}
    roots = tuple(entry + '/' for entry in locked)
    for name in files:
        if name not in allowed and not name.startswith(roots):
            raise ValueError(f'Unexpected DSH runtime member: {name}')
    if packages != inventory.get('packages'):
        raise ValueError('DSH dependency notices do not match the locked runtime.')
    return inventory


def source_hashes():
    return {entry: sha(SOURCE / entry) for entry in ENTRYPOINTS}


def verify(directory):
    if directory.is_symlink() or getattr(directory.lstat(), 'st_file_attributes', 0) & 0x400:
        raise ValueError('DSH runtime directory must be local and unredirected.')
    files = {}
    for path in directory.rglob('*'):
        if path.is_symlink() or getattr(path.lstat(), 'st_file_attributes', 0) & 0x400:
            raise ValueError('DSH runtime contains a redirected path.')
        if path.is_file() and path != directory / INVENTORY:
            files[path.relative_to(directory).as_posix()] = sha(path)
    if any(files.get(entry) != digest for entry, digest in source_hashes().items()):
        raise ValueError('Stage a fresh DSH runtime matching the current checkout and pinned Node.')
    return validate_inventory(lambda name: json.loads((directory / name).read_text(encoding='utf-8')), files)


def stage(node, license_file, npm_cli, directory):
    if os.name != 'nt':
        raise ValueError('The pinned DSH runtime targets Windows x64.')
    output = (ROOT / 'output').resolve()
    directory = directory.resolve()
    if directory == output or not directory.is_relative_to(output) or directory.exists():
        raise ValueError('Use a fresh directory beneath output/.')
    baseline = json.loads((SOURCE / 'baseline.json').read_text(encoding='utf-8'))
    if sha(node) != baseline['node']['sha256'] or sha(license_file) != NODE_LICENSE:
        raise ValueError('Select the official pinned Node executable and full license file.')
    dependencies = pinned_dependencies(baseline)
    staging = directory / 'staging'
    staging.mkdir(parents=True)
    shutil.copyfile(node, staging / 'node.exe')
    shutil.copyfile(license_file, staging / NODE_NOTICE)
    if sha(staging / 'node.exe') != baseline['node']['sha256'] or sha(staging / NODE_NOTICE) != NODE_LICENSE:
        raise ValueError('Node assets changed during staging. Inspect the retained attempt.')
    for entry in ENTRYPOINTS:
        target = staging / entry
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(SOURCE / entry, target)

    # Use private configuration, cache and temp storage. Install the lockfile's
    # exact production dependencies with lifecycle scripts disabled.
    user_config = directory / 'user.npmrc'
    global_config = directory / 'global.npmrc'
    for config in (user_config, global_config):
        config.write_text('', encoding='utf-8')
    env = {name: os.environ[name] for name in ('SystemRoot', 'WINDIR') if name in os.environ}
    env.update(TEMP=str(directory), TMP=str(directory), APPDATA=str(directory),
               LOCALAPPDATA=str(directory), USERPROFILE=str(directory))
    npm_install = [
        str(staging / 'node.exe'), str(npm_cli.resolve(strict=True)), 'ci',
        '--ignore-scripts', '--no-audit', '--no-fund',
        '--userconfig', str(user_config), '--globalconfig', str(global_config),
        '--registry', 'https://registry.npmjs.org/', '--cache', str(directory / 'npm-cache'),
    ]
    subprocess.run(npm_install + ['--omit=dev'], cwd=staging, env=env, check=True, timeout=120)
    web_inventory = stage_web(staging, directory, baseline, npm_install, env)

    inventory = []
    for name, locked in sorted(dependencies.items()):
        installed = staging / name
        metadata = json.loads((installed / 'package.json').read_text(encoding='utf-8'))
        if metadata['name'] != name.removeprefix('node_modules/') or metadata['version'] != locked['version']:
            raise ValueError(f'DSH dependency identity changed: {name}')
        notices = sorted(p.relative_to(staging).as_posix() for p in installed.iterdir()
                         if p.is_file() and p.name.lower().startswith(('license', 'notice', 'copying')))
        if not notices:
            raise ValueError(f'DSH dependency is missing its license: {name}')
        inventory.append({
            'package': metadata['name'], 'version': metadata['version'],
            'integrity': locked['integrity'], 'notices': notices,
        })
    if (staging / 'node_modules/@deepseek-ai/dsh-agent-loop').exists():
        raise ValueError('The DSH stock agent loop must stay outside this runtime.')
    files = {}
    for path in sorted(staging.rglob('*')):
        if path.is_symlink() or getattr(path.lstat(), 'st_file_attributes', 0) & 0x400:
            raise ValueError(f'Runtime staging contains a redirected path: {path.name}')
        if path.is_file():
            files[path.relative_to(staging).as_posix()] = sha(path)
    (staging / INVENTORY).write_text(json.dumps({
        'schema': 1, 'node': baseline['node']['version'], 'packages': inventory,
        'files': files, 'webPackages': web_inventory,
    }, indent=2) + '\n', encoding='utf-8')
    verify(staging)
    bundle = directory / 'runtime'
    # Windows can briefly retain a sharing handle after npm, its package
    # scanners, or an inventory read. Never overwrite a completed destination.
    for attempt in range(6):
        try:
            staging.rename(bundle)
            break
        except PermissionError as error:
            if error.winerror not in (5, 32) or bundle.exists() or attempt == 5:
                raise
            time.sleep(0.15 * (attempt + 1))
    print(bundle)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--verify', type=Path)
    parser.add_argument('--node', type=Path)
    parser.add_argument('--node-license', type=Path)
    parser.add_argument('--npm-cli', type=Path)
    parser.add_argument('--directory', type=Path)
    args = parser.parse_args()
    inputs = (args.node, args.node_license, args.npm_cli, args.directory)
    if args.verify and not any(inputs):
        verify(args.verify)
    elif not args.verify and all(inputs):
        stage(*inputs)
    else:
        parser.error('Use --verify alone, or provide --node, --node-license, --npm-cli and --directory.')


if __name__ == '__main__':
    main()
