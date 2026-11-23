"""Fetch pinned public plugin fixtures without installing or running them."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import io
import json
from pathlib import Path
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 32 * 1024 * 1024


def fetch(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'Dolores-public-compatibility-fixture'})
    with urllib.request.urlopen(request, timeout=30) as response:
        content = response.read(LIMIT + 1)
    if len(content) > LIMIT:
        raise ValueError('Public fixture download exceeds 32 MiB')
    return content


def assemble_subtree(package):
    repository = package['repository'].removeprefix('https://github.com/')
    revision = package['revision']
    prefix = package['subdirectory'].rstrip('/') + '/'
    tree = json.loads(fetch(f'https://api.github.com/repos/{repository}/git/trees/{revision}?recursive=1'))
    if tree.get('truncated'):
        raise ValueError('GitHub tree is truncated; package was not assembled')
    entries = [entry for entry in tree['tree'] if entry['path'].startswith(prefix) and entry['type'] == 'blob']
    if not entries or len(entries) > 4096 or sum(entry.get('size', LIMIT + 1) for entry in entries) > LIMIT:
        raise ValueError('Public subtree is empty or exceeds its allocation')
    if any(entry['mode'] not in ('100644', '100755') for entry in entries):
        raise ValueError('Public subtree contains links or unsupported file modes')

    def read(entry):
        data = fetch(f'https://raw.githubusercontent.com/{repository}/{revision}/{entry["path"]}')
        if hashlib.sha1(b'blob ' + str(len(data)).encode() + b'\0' + data).hexdigest() != entry['sha']:
            raise ValueError('Public Git blob identity mismatch')
        return entry['path'][len(prefix):], entry['mode'], data

    with ThreadPoolExecutor(max_workers=4) as pool:
        files = sorted(pool.map(read, entries))
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, 'w', compression=zipfile.ZIP_STORED) as archive:
        for path, mode, data in files:
            info = zipfile.ZipInfo(path, date_time=(2026, 10, 30, 0, 0, 0))
            info.compress_type = zipfile.ZIP_STORED
            info.create_system = 3
            info.external_attr = int(mode, 8) << 16
            archive.writestr(info, data)
    return stream.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--directory', type=Path, required=True, help='Destination below ignored output/')
    parser.add_argument('--verify-only', action='store_true', help='Verify existing archives without network access')
    parser.add_argument('--dsh-runtime-fixtures', action='store_true', help='Select the pinned standalone HC03 packages')
    args = parser.parse_args()
    directory = args.directory.resolve()
    if directory == ROOT / 'output' or not directory.is_relative_to(ROOT / 'output'):
        parser.error('Choose a directory strictly below output/.')
    directory.mkdir(parents=True, exist_ok=True)
    if args.dsh_runtime_fixtures:
        candidates = json.loads((ROOT / 'adapters/dsh/baseline.json').read_text(encoding='utf-8'))['pluginCandidates']
        selected = {'@deepseek-ai/dsh-tool-todo', '@deepseek-ai/dsh-session-title',
                    '@deepseek-ai/dsh-persona'}
        packages = [
            {'file': item['name'].split('/')[-1] + '.tgz', 'url': item['tarball'], 'integrity': item['integrity']}
            for item in candidates if item['name'] in selected
        ]
        if len(packages) != len(selected):
            raise ValueError('Missing pinned HC03 fixture metadata')
    else:
        packages = json.loads((ROOT / 'adapters/plugins/corpus.json').read_text(encoding='utf-8'))['packages']
    for package in packages:
        path = directory / package['file']
        if path.exists():
            if not path.is_file() or path.stat().st_size > LIMIT:
                raise ValueError(f'{path.name}: invalid existing fixture; preserved')
            content = path.read_bytes()
        elif args.verify_only:
            raise FileNotFoundError(f'{path.name}: missing public fixture')
        else:
            content = fetch(package['url']) if 'url' in package else assemble_subtree(package)
        if 'integrity' in package:
            actual = 'sha512-' + base64.b64encode(hashlib.sha512(content).digest()).decode('ascii')
            expected = package['integrity']
        else:
            actual = hashlib.sha256(content).hexdigest()
            expected = package['sha256']
        if actual != expected:
            raise ValueError(f'{path.name}: digest mismatch; existing files preserved')
        if not path.exists():
            with path.open('xb') as file:
                file.write(content)
        print(f'{path.name}: verified {len(content)} bytes', flush=True)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
