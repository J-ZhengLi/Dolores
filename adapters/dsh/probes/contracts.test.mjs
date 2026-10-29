import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { ExecutionBinding, CompatibilityEvent, Hello, LIMITS } from '../contracts.mjs';
import semver from 'semver';

test('wire contracts separate group memory, source identity, and installation revision',()=>{
  const binding = {schema:1,source:{kind:'im',binding:'b',account:'a',tenant:'t',conversation:'c',principal:'p',audience:'group',remoteMessage:'m'},
    session:'s',run:'r',parentRun:null,installation:null,installationRevision:null,epoch:1,
    permissionRevision:1,accountingOwner:'owner',memoryScope:{kind:'group',id:'group'}};
  assert.equal(ExecutionBinding.safeParse(binding).success,true);
  assert.equal(ExecutionBinding.safeParse({...binding,memoryScope:{kind:'private',id:'user'}}).success,false);
  assert.equal(ExecutionBinding.safeParse({...binding,installationRevision:3}).success,false);
  assert.equal(ExecutionBinding.safeParse({...binding,source:{...binding.source,token:'not-a-wire-field'}}).success,false);
});

test('watermarks cannot acknowledge unseen events and unknown protocol versions fail',()=>{
  const event = {schema:1,namespace:'fixture',session:'s',epoch:1,seq:0,payload:{},source:{kind:'desktop',profile:'p'},acceptedThrough:0,durableThrough:-1};
  assert.equal(CompatibilityEvent.safeParse(event).success,true);
  assert.equal(CompatibilityEvent.safeParse({...event,durableThrough:1}).success,false);
  assert.equal(CompatibilityEvent.safeParse({...event,payload:'x'.repeat(LIMITS.eventBytes)}).success,false);
  const hello = {protocol:1,schema:1,hostVersion:'fixture',baselineDigest:'sha256:'+'0'.repeat(64),capabilities:[],limits:{frameBytes:1024,eventBytes:512,pendingRequests:4}};
  assert.equal(Hello.safeParse(hello).success,true);
  assert.equal(Hello.safeParse({...hello,protocol:2}).success,false);
});

test('upstream inbox and installed package identities match the frozen baseline',()=>{
  const baseline = JSON.parse(readFileSync(new URL('../baseline.json',import.meta.url)));
  const source = readFileSync(new URL('./vendor/inbox.ts',import.meta.url));
  assert.equal(createHash('sha256').update(source).digest('hex'),baseline.upstreamProbeSources['probes/vendor/inbox.ts']);
  const lock = JSON.parse(readFileSync(new URL('../package-lock.json',import.meta.url)));
  assert.equal(Object.keys(lock.packages).length-1,baseline.corePackages.length);
  for(const entry of baseline.corePackages) {
    const installed = lock.packages['node_modules/'+entry.name];
    assert.equal(installed.version,entry.version);
    assert.equal(installed.integrity,entry.integrity);
  }
  assert.equal(baseline.corePackages.some(x=>x.name==='@deepseek-ai/dsh-agent-loop'),false);
});

test('explicit candidate peer ranges match; wildcard declarations remain unqualified',()=>{
  const baseline = JSON.parse(readFileSync(new URL('../baseline.json',import.meta.url)));
  for(const candidate of baseline.pluginCandidates) {
    if(candidate.engines?.node) assert.ok(semver.satisfies(baseline.node.version,candidate.engines.node),candidate.name);
    for(const [name,range] of Object.entries(candidate.peerDependencies??{})) {
      const version = name==='@deepseek-ai/cordis' ? '4.0.6-alpha.1' : name.startsWith('@deepseek-ai/dsh-') ? baseline.dshSource.version : null;
      // A '*' host declaration is explicitly unbounded; this is a candidate
      // check, not evidence that its unspecified runtime APIs are compatible.
      if(version && range!=='*') assert.ok(semver.satisfies(version,range),`${candidate.name}: ${name}@${range}`);
      if(version && range==='*') assert.equal(semver.satisfies(version,range),false,'wildcard does not establish prerelease compatibility');
    }
  }
});
