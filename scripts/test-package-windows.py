"""Package completeness, integrity and private-file/missing-runtime recovery."""
import importlib.util
import io
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.dont_write_bytecode=True
spec=importlib.util.spec_from_file_location('packaging',Path(__file__).with_name('package-windows.py'))
packaging=importlib.util.module_from_spec(spec);spec.loader.exec_module(packaging)

class PackageTests(unittest.TestCase):
    def test_runtime_staging_excludes_optional_adapter_and_preserves_sources(self):
        with tempfile.TemporaryDirectory(dir=packaging.ROOT/'output') as temp:
            directory=Path(temp);bundle=self.fixture(directory)
            adapter=bundle/'browser-adapter/worker.cjs';adapter.parent.mkdir();adapter.write_text('public optional fixture')
            target=directory/'runtime'
            packaging.stage_runtime(bundle,target)
            self.assertEqual({p.relative_to(target).as_posix() for p in target.rglob('*') if p.is_file()},packaging.RUNTIME)
            self.assertTrue(adapter.is_file())
            with self.assertRaisesRegex(ValueError,'exists'): packaging.stage_runtime(bundle,target)
            unexpected=bundle/'private.db';unexpected.write_text('public refusal fixture')
            refused=directory/'refused'
            with self.assertRaisesRegex(ValueError,'Unexpected'): packaging.stage_runtime(bundle,refused)
            self.assertFalse(refused.exists())
            self.assertTrue(unexpected.is_file())

    def test_private_path_across_stream_chunks(self):
        for path in (packaging.ROOT,Path.home()):
            for encoding in ('utf-8','utf-16-le'):
                with self.subTest(encoding=encoding):
                    prefix=str(path).upper().encode(encoding)
                    source=io.BytesIO(b'x'*(1024*1024-len(prefix)//2)+prefix+b'\0')
                    with self.assertRaisesRegex(ValueError,'Local build path'): packaging.sha(source,'synthetic.bin')

    def fixture(self,directory):
        bundle=directory/'bundle';bundle.mkdir()
        for name in packaging.RUNTIME:
            path=bundle/name;path.parent.mkdir(parents=True,exist_ok=True)
            value=b'runtime fixture'
            if name.endswith(('.exe','.dll')):
                value=bytearray(134);value[:2]=b'MZ';struct.pack_into('<I',value,60,128);value[128:]=b'PE\0\0\x64\x86'
            path.write_bytes(value)
        return bundle

    def notices(self,directory,bundle):
        result=directory/'notices';result.mkdir()
        text=b'SYNTHETIC MIT license fixture, not a real dependency audit.'
        files=packaging.payload_files(bundle)
        runtime={name:packaging.dsh.sha(path) for name,path in files.items()}
        inventory={'format':1,'platform':'windows-x64','components':[
            {'name':'synthetic','source':'https://example.invalid','notices':[{'file':'LICENSE'}]}],
            'runtime':runtime,
            'inputs':packaging.audit_inputs(runtime),
            'noticesSha256':hashlib.sha256(text).hexdigest()}
        if packaging.DSH_PREFIX+packaging.dsh.INVENTORY in runtime:
            for name,path in (
                ('Node.js',packaging.dsh.NODE_NOTICE),
                ('DSH inbox projection','runtime/vendor/LICENSE'),
                ('@standard-schema/spec','node_modules/@standard-schema/spec/LICENSE'),
            ):
                inventory['components'].append({
                    'name':name,'source':'https://example.invalid','category':'DSH runtime',
                    'notices':[{'file':path,'sha256':runtime[packaging.DSH_PREFIX+path]}],
                })
            dsh = json.loads((bundle/packaging.DSH_PREFIX/packaging.dsh.INVENTORY).read_text('utf-8'))
            for item in dsh['webPackages']:
                inventory['components'].append({
                    'name': item['package'], 'version': item['version'],
                    'source': item['source'], 'category': 'DSH web client',
                    'notices': [{'file': path, 'sha256': runtime[packaging.DSH_PREFIX+path]}
                                for path in item['notices']],
                })
        (result/'DEPENDENCIES.json').write_text(json.dumps(inventory),encoding='utf-8')
        (result/'THIRD-PARTY-NOTICES.txt').write_bytes(text)
        return result

    def dsh_fixture(self,directory,bundle):
        source=directory/'dsh-source'
        runtime=bundle/packaging.dsh.RUNTIME_DIR
        name='@standard-schema/spec'
        entry='node_modules/'+name
        dependency={'name':name,'version':'1.0.0','integrity':'sha512-fixture',
                    'resolved':'https://registry.npmjs.org/fixture/-/fixture-1.0.0.tgz'}
        genui = dict(dependency, name='@changfenhuang/dsh-genui')
        im = dict(dependency, name='@xmanrui/dsh-im', tarball=dependency['resolved'], license='MIT')
        web_lock = {'packages': {'': {}, 'node_modules/' + genui['name']: genui}}
        files={
            'node.exe':(bundle/'dolores_flutter.exe').read_bytes(),
            packaging.dsh.NODE_NOTICE:b'public synthetic Node notice',
            entry+'/package.json':json.dumps(dependency).encode(),
            entry+'/LICENSE':b'public synthetic dependency notice',
            entry+'/dist/index.js':b'',
        }
        baseline={'node':{'version':'fixture','sha256':hashlib.sha256(files['node.exe']).hexdigest()},
                  'corePackages':[dependency], 'pluginCandidates':[genui, im]}
        packages = packaging.dsh.web_packages(baseline, web_lock)
        for path, package in packages.items():
            notice = packaging.dsh.WEB_NOTICES + path + '/LICENSE'
            files[notice] = b'public synthetic web notice'
            package['notices'] = [notice]
        for path in packaging.dsh.WEB_ROOT_FILES | {
                f'web/genui/{name}.js' for name in packaging.dsh.WEB_GENUI}:
            files[path] = b'public synthetic web asset'
        for path in packaging.dsh.ENTRYPOINTS:
            data=b'public synthetic DSH source'
            if path=='baseline.json': data=json.dumps(baseline).encode()
            if path=='package-lock.json': data=json.dumps({'packages':{'':{},entry:dependency}}).encode()
            if path==packaging.dsh.WEB_SOURCE+'package-lock.json': data=json.dumps(web_lock).encode()
            original=source/path
            original.parent.mkdir(parents=True,exist_ok=True)
            original.write_bytes(data)
            files[path]=data
        for path,data in files.items():
            member=runtime/path
            member.parent.mkdir(parents=True,exist_ok=True)
            member.write_bytes(data)
        checksum={path:hashlib.sha256(data).hexdigest() for path,data in files.items()}
        (runtime/packaging.dsh.INVENTORY).write_text(json.dumps({
            'schema':1,'node':'fixture','files':checksum,
            'packages':[{'package':name,'version':'1.0.0','integrity':'sha512-fixture','notices':[entry+'/LICENSE']}],
            'webPackages':list(packages.values()),
        }),encoding='utf-8')
        return patch.multiple(packaging.dsh,SOURCE=source,NODE_LICENSE=checksum[packaging.dsh.NODE_NOTICE])

    def test_expected_dsh_subtree_and_empty_shipped_member(self):
        with tempfile.TemporaryDirectory(dir=packaging.ROOT/'output') as temp:
            directory=Path(temp)
            bundle=self.fixture(directory)
            with self.dsh_fixture(directory,bundle):
                staged=directory/'runtime'
                count=packaging.stage_runtime(bundle,staged)
                notices=self.notices(directory,staged)
                archive=packaging.package(staged,directory/'release',notices)
                manifest=packaging.verify_archive(archive)
                self.assertEqual(len(manifest['files']),count+len(packaging.DOCUMENTS))
                empty,=packaging.DSH_EMPTY_FILES
                self.assertEqual(manifest['files'][empty]['bytes'],0)
                self.assertTrue((staged/empty).is_file())
                self.assertTrue((staged/packaging.DSH_PREFIX/'web/panel.js').is_file())

                # Rewrite the outer manifest so the nested inventory has to catch these changes.
                for label,replacement in (('missing',None),('changed',b'changed')):
                    with zipfile.ZipFile(archive) as original,zipfile.ZipFile(directory/(label+'.zip'),'w') as damaged:
                        records=dict(manifest['files'])
                        for name in records.copy():
                            raw=original.read(packaging.PREFIX+name)
                            if name==empty:
                                if replacement is None:
                                    del records[name]
                                    continue
                                raw=replacement
                                records[name]={'bytes':len(raw),'sha256':hashlib.sha256(raw).hexdigest()}
                            damaged.writestr(packaging.info(name),raw)
                        damaged.writestr(packaging.info('MANIFEST.json'),json.dumps(dict(manifest,files=records)))
                    with self.subTest(label=label),self.assertRaisesRegex(ValueError,'staging inventory'):
                        packaging.verify_archive(directory/(label+'.zip'))

                (staged/empty).unlink()
                with self.assertRaisesRegex(ValueError,'staging inventory'):
                    packaging.stage_runtime(staged,directory/'refused')
                self.assertFalse((directory/'refused').exists())

    def test_dsh_rejects_unsafe_windows_member_paths(self):
        for paths in (
            {'node_modules/pkg/../file'}, {'node_modules/pkg/COM1.js'},
            {'node_modules/Pkg/start.js','node_modules/pkg/end.js'},
            {'node_modules/pkg/foo','node_modules/pkg/foo/bar'},
        ):
            with self.subTest(paths=paths),self.assertRaises(ValueError):
                packaging.dsh.validate_paths(paths)

    def test_complete_archive_hashes_and_no_overwrite(self):
        with tempfile.TemporaryDirectory(dir=packaging.ROOT/'output') as temp:
            directory=Path(temp);bundle=self.fixture(directory);destination=directory/'release'
            notices=self.notices(directory,bundle)
            archive=packaging.package(bundle,destination,notices)
            manifest=packaging.verify_archive(archive)
            self.assertEqual(len(manifest['files']),len(packaging.RUNTIME|packaging.DOCUMENTS))
            self.assertFalse(manifest['signed'])
            self.assertTrue(archive.with_suffix('.zip.sha256').is_file())
            prior=archive.read_bytes()
            with self.assertRaisesRegex(ValueError,'exists'): packaging.package(bundle,destination,notices)
            self.assertEqual(archive.read_bytes(),prior)
            damaged=directory/'damaged.zip'
            with zipfile.ZipFile(archive) as source,zipfile.ZipFile(damaged,'w') as target:
                for entry in source.infolist():
                    target.writestr(entry,b'changed' if entry.filename.endswith('USER_GUIDE.md') else source.read(entry))
            with self.assertRaises(ValueError): packaging.verify_archive(damaged)
            malformed=directory/'malformed.zip'
            with zipfile.ZipFile(archive) as source,zipfile.ZipFile(malformed,'w') as target:
                for entry in source.infolist():
                    target.writestr(entry,b'[]' if entry.filename.endswith('MANIFEST.json') else source.read(entry))
            with self.assertRaisesRegex(ValueError,'manifest'): packaging.verify_archive(malformed)

    def test_missing_private_and_wrong_arch_refuse_then_explicit_recovery(self):
        with tempfile.TemporaryDirectory(dir=packaging.ROOT/'output') as temp:
            directory=Path(temp);bundle=self.fixture(directory);bridge=bundle/'dolores_flutter_bridge.dll'
            notices=self.notices(directory,bundle)
            original=bridge.read_bytes();bridge.unlink()
            with self.assertRaisesRegex(ValueError,'Missing'): packaging.package(bundle,directory/'missing',notices)
            self.assertFalse((directory/'missing').exists())
            bridge.write_bytes(original)
            private=bundle/'data/dolores.db';private.write_bytes(b'SYNTHETIC PRIVATE DATA')
            with self.assertRaisesRegex(ValueError,'Unexpected'): packaging.package(bundle,directory/'private',notices)
            self.assertFalse((directory/'private').exists());private.unlink()
            invalid=bytearray(original);invalid[-2:]=b'\x4c\x01';bridge.write_bytes(invalid)
            with self.assertRaisesRegex(ValueError,'x64'): packaging.package(bundle,directory/'wrong-arch',notices)
            bridge.write_bytes(original)
            bridge.write_bytes(original+str(packaging.ROOT).encode('utf-16-le'))
            with self.assertRaisesRegex(ValueError,'Local build path'): packaging.package(bundle,directory/'build-path',notices)
            self.assertFalse((directory/'build-path').exists())
            bridge.write_bytes(original)
            self.assertTrue(packaging.package(bundle,directory/'recovered',notices).is_file())

    def test_stale_notices_and_changed_locks_refuse_then_recover(self):
        with tempfile.TemporaryDirectory(dir=packaging.ROOT/'output') as temp:
            directory=Path(temp);bundle=self.fixture(directory);notices=self.notices(directory,bundle)
            inventory_path=notices/'DEPENDENCIES.json';original=inventory_path.read_bytes()
            bridge=bundle/'dolores_flutter_bridge.dll';prior=bridge.read_bytes();bridge.write_bytes(prior+b'new build')
            with self.assertRaisesRegex(ValueError,'Stale'): packaging.package(bundle,directory/'stale',notices)
            self.assertFalse((directory/'stale').exists());bridge.write_bytes(prior)
            inventory=json.loads(original);inventory['inputs']['Cargo.lock']='0'*64
            inventory_path.write_text(json.dumps(inventory),encoding='utf-8')
            with self.assertRaisesRegex(ValueError,'inputs changed'): packaging.package(bundle,directory/'locks',notices)
            self.assertFalse((directory/'locks').exists());inventory_path.write_bytes(original)
            text=notices/'THIRD-PARTY-NOTICES.txt';prior_text=text.read_bytes();text.write_bytes(b'cut off')
            with self.assertRaisesRegex(ValueError,'mismatched'): packaging.package(bundle,directory/'truncated-notice',notices)
            text.write_bytes(prior_text)
            archive=packaging.package(bundle,directory/'recovered',notices)
            self.assertTrue(archive.is_file());self.assertEqual(inventory_path.read_bytes(),original)

if __name__=='__main__': unittest.main()
