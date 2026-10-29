import test from 'node:test';
import assert from 'node:assert/strict';
import { fork } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { NativeClient } from './native-client.mjs';
import { createWorld, fixtureFactory } from './host.mjs';

test('killed JS sidecar recovers only durable input, without replaying effects', {timeout:10000},async () => {
  const base = resolve(import.meta.dirname,'../../../output/hc00');
  mkdirSync(base,{recursive:true});
  const native = new NativeClient(resolve(mkdtempSync(resolve(base,'sidecar ')),'native.db'));
  const sidecar = fork(new URL('./sidecar-worker.mjs',import.meta.url),[],{silent:true,windowsHide:true});
  let diagnostics = '';
  sidecar.stderr.on('data',chunk => { diagnostics = (diagnostics + chunk).slice(-8192); });
  const ready = new Promise((resolve,reject) => {
    sidecar.on('exit',code => reject(new Error(`Sidecar exited ${code}: ${diagnostics}`)));
    sidecar.on('message',async data => {
      if (data.ready) { resolve(data); return; }
      try { const result = await native.request(data.payload); sidecar.send({id:data.id,result}); }
      catch(error) { sidecar.send({id:data.id,error:String(error)}); }
    });
  });
  try {
    const accepted = await ready;
    assert.deepEqual(accepted.pending,['durable','accepted-only']);
    const exited = once(sidecar,'exit'); sidecar.kill(); await exited;
    assert.equal((await native.request({op:'receipt',key:'remote-sidecar-input'})).session,'sidecar');
    await native.request({op:'release',session:'sidecar',epoch:accepted.epoch});
    const recovered = await native.request({op:'open',session:'sidecar'});
    const world = await createWorld();
    try {
      let actions=0;
      world.root.agents.setFactory(await fixtureFactory(world.root,world.inboxProjection,()=>{actions++;}));
      const handle = await world.root.agents.create({sessionId:'sidecar',seed:recovered.events});
      assert.deepEqual(handle.agent.inbox.nextStep.map(x=>x.id),['durable']);
      assert.equal(actions,0);
      await assert.rejects(native.request({op:'flush',session:'sidecar',epoch:accepted.epoch,events:[]}),/stale_epoch/);
      await handle.dispose();
    } finally { await world.close(); }
  } finally { sidecar.kill(); await native.close(); }
});
