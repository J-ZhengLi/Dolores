"""Capture pinned public package metadata and local Codex schema fingerprints for HC00."""
import hashlib
from datetime import date
import json
from pathlib import Path
import subprocess
import shutil
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
ADAPTER = ROOT / 'adapters/dsh'
PACKAGES = [('@xmanrui/dsh-im', '5.7.0'), ('@changfenhuang/dsh-genui', '0.15.0'),
            ('ds-bot', '0.2.3'), ('@deepseek-ai/dsh-tool-todo', '0.2.2-alpha.2'),
            ('@deepseek-ai/dsh-session-title', '0.2.2-alpha.2'),
            ('@deepseek-ai/dsh-persona', '0.2.2-alpha.2')]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    lock = json.loads((ADAPTER / 'package-lock.json').read_text())
    installed = []
    for location, record in lock['packages'].items():
        if not location:
            continue
        manifest = json.loads((ADAPTER / location / 'package.json').read_text(encoding='utf-8'))
        installed.append({'name': manifest['name'], 'version': record['version'],
                          'integrity': record['integrity'], 'license': manifest.get('license'),
                          'nativeInstall': manifest.get('gypfile', False) or 'install' in manifest.get('scripts', {}),
                          'peerDependencies': manifest.get('peerDependencies', {})})
    candidates = []
    for name, version in PACKAGES:
        with urllib.request.urlopen(f'https://registry.npmjs.org/{name}/{version}', timeout=30) as response:
            manifest = json.load(response)
        candidates.append({key: manifest[key] for key in ('name', 'version', 'license', 'engines', 'dependencies',
                          'peerDependencies', 'peerDependenciesMeta', 'optionalDependencies', 'dsh') if key in manifest} |
                          {'integrity': manifest['dist']['integrity'], 'tarball': manifest['dist']['tarball']})
    schemas = ROOT / 'output/hc00/codex-schema'
    if not schemas.is_dir():
        raise ValueError('First generate public schemas: codex app-server generate-json-schema --out output/hc00/codex-schema')
    selected = [path for path in schemas.rglob('*.json') if path.stem in
                ('Thread', 'ThreadListParams', 'ThreadReadParams', 'ThreadTurnsListParams', 'ThreadItemsListParams',
                 'ThreadResumeParams', 'PluginManifest', 'PluginInstallParams')]
    if len(selected) < 4:
        raise ValueError('Expected history schemas are missing; inspect the CLI baseline.')
    baseline = {'schema': 1, 'captured': date.today().isoformat(),
                'dshSource': {'repository': 'https://github.com/deepseek-ai/deepseek-harness',
                              'commit': 'f3803c96974ad4a94195fb97e5c637e9c2a3afe3', 'version': '0.2.2-alpha.2'},
                'node': {'version': '24.22.1', 'platform': 'win-x64',
                         'url': 'https://nodejs.org/dist/v24.22.1/win-x64/node.exe',
                         'sha256': 'd702daa815eabbff763c7d3808e235cf031cf2ca70211b56847bc72f51e240e5',
                         'license': 'MIT; preserve full Node third-party notices'},
                'corePackages': installed, 'pluginCandidates': candidates,
                'superpowers': {'repository': 'https://github.com/obra/superpowers',
                               'commit': '2ce8aa15d05bd57213e6f746f953aafb7ded7a8b', 'version': '7.0.1',
                               'manifest': '.codex-plugin/plugin.json', 'license': 'MIT'},
                'codex': {'cli': subprocess.check_output([shutil.which('codex'), '--version'], text=True).strip(),
                          'schemas': {str(path.relative_to(schemas)).replace('\\', '/'): digest(path) for path in sorted(selected)}},
                'upstreamProbeSources': {'probes/vendor/inbox.ts': digest(ADAPTER / 'probes/vendor/inbox.ts')},
                'qualification': 'Core composition tested; target plugin behavior remains HC05-HC07 work. Peer ranges alone are not qualification.'}
    destination = ADAPTER / 'baseline.json'
    destination.write_text(json.dumps(baseline, ensure_ascii=False, indent=2)+'\n', encoding='utf-8')
    print(f'Captured {len(installed)} core packages, {len(candidates)} candidates, {len(selected)} schema fingerprints.')


if __name__ == '__main__':
    main()
