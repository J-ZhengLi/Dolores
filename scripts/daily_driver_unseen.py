"""The DD5 transfer tasks use clean subsets of public source, outside the comparison sample."""
import hashlib
import json
from pathlib import Path
import subprocess

from desktop_test_support import ROOT


CRITERIA = Path(__file__).with_name('fixtures') / 'daily-driver-unseen.json'
content = CRITERIA.read_text(encoding='utf-8')
if hashlib.sha256(content.encode()).hexdigest() != '879b0412360bf2c5496e0a03ba9b00b5bc071ac3dda71bf0d7c159a476f52fd4':
    raise ValueError('Unseen task criteria changed')
FROZEN = json.loads(content)
UNSEEN = {item['id']: item for item in FROZEN['cases']}


def source_paths(case):
    spec = UNSEEN[case]
    return spec['sources'].keys() | set(spec['allowed'])


def seed_source(project, case):
    spec = UNSEEN[case]
    project.mkdir()
    for name, expected in spec['sources'].items():
        data = subprocess.check_output(['git', 'show', FROZEN['revision'] + ':' + name], cwd=ROOT, timeout=15)
        if hashlib.sha256(data).hexdigest() != expected:
            raise ValueError('Frozen public source changed')
        path = project / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    # Keep the fixture independent of the operator's hooks, signing and identity.
    git = ['git', '-c', 'core.autocrlf=false', '-c', 'core.hooksPath=.git/disabled-hooks',
           '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid']
    for args in (['init', '-q', '--template='], ['add', '-f', '--', *spec['sources']],
                 ['commit', '-qm', 'Public fixture', '--no-gpg-sign']):
        subprocess.run([*git, *args], cwd=project, timeout=15, check=True)
    return spec['sources']
