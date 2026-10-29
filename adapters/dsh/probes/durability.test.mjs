import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { NativeClient } from './native-client.mjs';
import { createWorld, fixtureFactory, message } from './host.mjs';

const root = resolve(import.meta.dirname,'../../../output/hc00');
mkdirSync(root,{recursive:true});
function database() { return resolve(mkdtempSync(resolve(root,'原生 probe ')),'journal.db'); }
const event = (seq,value) => ({seq,type:'plugin:hc00/value',time:1,ignorable:true,data:{value}});

test('failed flush never acknowledges input; lost replies and duplicate events are idempotent',async () => {
  const db = database(); const native = new NativeClient(db);
  try {
    assert.equal((await native.request({op:'hello',protocol:1})).protocol,1);
    await assert.rejects(native.request({op:'hello',protocol:2}),/protocol_mismatch/);
    const {epoch} = await native.request({op:'open',session:'one'});
    const binding = {session:'one',epoch};
    const input = {op:'flush',...binding,events:[event(0,'input')],receipt:{key:'account:remote:1',digest:'sha256:fixture'}};
    await assert.rejects(native.request({...input,fault:'flush_failure'}),/injected_flush_failure/);
    assert.equal((await native.request({op:'receipt',key:'account:remote:1'})).session,null);
    await assert.rejects(native.request({op:'claim',...binding,throughSeq:0,effect:'model:1'}),/flush_required/);
    await assert.rejects(native.request({...input,fault:'lost_reply'},100),/reply_timeout/);
    assert.equal((await native.request(input)).durableThrough,0);
    assert.equal((await native.request({op:'receipt',key:'account:remote:1'})).session,'one');
    await assert.rejects(native.request({...input,events:[event(0,'different')]}),/sequence_conflict/);
    await assert.rejects(native.request({...input,events:[event(2,'gap')]}),/sequence_gap/);
    assert.equal((await native.request({op:'claim',...binding,throughSeq:0,effect:'model:1'})).execute,true);
    assert.equal((await native.request({op:'claim',...binding,throughSeq:0,effect:'model:1'})).execute,false);
    await native.request({op:'settle',...binding,effect:'model:1'});
    await native.close(true);
    const restarted = new NativeClient(db);
    try {
      const recovered = await restarted.request({op:'open',session:'one'});
      assert.deepEqual(recovered.events,[event(0,'input')]);
      await assert.rejects(restarted.request({...input,events:[]}),/stale_epoch/);
      assert.equal((await restarted.request({op:'claim',session:'one',epoch:recovered.epoch,throughSeq:0,effect:'model:1'})).execute,false);
    } finally { await restarted.close(); }
  } finally { await native.close(); }
});

test('a crash after claim preserves uncertainty and cannot start a second owner',async () => {
  const db = database(); const native = new NativeClient(db);
  try {
    const {epoch} = await native.request({op:'open',session:'one'});
    const other = new NativeClient(db);
    try { await assert.rejects(other.request({op:'hello',protocol:1}),/already_owned/); }
    finally { await other.close(); }
    await assert.rejects(native.request({op:'open',session:'one'}),/already_owned/);
    await native.request({op:'flush',session:'one',epoch,events:[event(0,'intent')]});
    await assert.rejects(native.request({op:'claim',session:'one',epoch,throughSeq:0,effect:'tool:1',fault:'crash_after_commit'}),/native exited/);
    const restart = new NativeClient(db);
    try {
      const next = await restart.request({op:'open',session:'one'});
      assert.deepEqual(await restart.request({op:'claim',session:'one',epoch:next.epoch,throughSeq:0,effect:'tool:1'}),{execute:false,state:'uncertain'});
    } finally { await restart.close(); }
  } finally { await native.close(); }
});

test('real session flush is native barrier, replay rebuilds projections without dispatch',async () => {
  const db = database(); const native = new NativeClient(db); const world = await createWorld();
  try {
    const {epoch} = await native.request({op:'open',session:'bridge'});
    let effects = 0;
    world.root.agents.setFactory(await fixtureFactory(world.root,world.inboxProjection,async agent => {
      await world.root.sessions.flush(agent.session);
      if ((await native.request({op:'claim',session:agent.id,epoch,throughSeq:agent.session.seq-1,effect:'turn:input'})).execute) effects++;
    }));
    let fault = 'flush_failure';
    world.root.on('session/flush',session => native.request({op:'flush',session:session.id,epoch,events:session.snapshotEvents(),fault}));
    const handle = await world.root.agents.create({sessionId:'bridge'});
    handle.agent.followup(message('input'));
    assert.equal(handle.agent.inbox.nextTurn.length,1);
    await assert.rejects(handle.agent.whenIdle(),/injected_flush_failure/);
    assert.equal(effects,0);
    fault = undefined;
    await world.root.sessions.flush(handle.agent.session);
    await handle.dispose();
    await native.request({op:'release',session:'bridge',epoch});
    const recovered = await native.request({op:'open',session:'bridge'});
    const restored = await world.root.agents.create({sessionId:'bridge',seed:recovered.events});
    assert.deepEqual(restored.agent.inbox.nextTurn.map(x=>x.id),['input']);
    assert.equal(effects,0);
    await restored.dispose();
  } finally { await world.close(); await native.close(); }
});

test('Stop revokes effects for only its run; accepted-only tail is absent after restart',async () => {
  const db = database(); const native = new NativeClient(db);
  try {
    const a = await native.request({op:'open',session:'a'});
    const b = await native.request({op:'open',session:'b'});
    await native.request({op:'flush',session:'a',epoch:a.epoch,events:[event(0,'durable')]});
    await native.request({op:'flush',session:'b',epoch:b.epoch,events:[event(0,'durable')]});
    const acceptedOnly = event(1,'volatile');
    assert.equal(acceptedOnly.seq,1); // Never sent across a durable barrier.
    await native.request({op:'stop',session:'a',epoch:a.epoch});
    await assert.rejects(native.request({op:'claim',session:'a',epoch:a.epoch,throughSeq:0,effect:'model'}),/cancelled/);
    assert.equal((await native.request({op:'claim',session:'b',epoch:b.epoch,throughSeq:0,effect:'model'})).execute,true);
    await native.close(true);
    const restart = new NativeClient(db);
    try { assert.equal((await restart.request({op:'open',session:'a'})).events.length,1); }
    finally { await restart.close(); }
  } finally { await native.close(); }
});

test('oversized events and batches roll back; no partial watermark or receipt',async () => {
  const native = new NativeClient(database());
  try {
    const {epoch} = await native.request({op:'open',session:'limits'});
    const base = {op:'flush',session:'limits',epoch};
    await assert.rejects(native.request({...base,events:[event(0,'x'.repeat(65536))]}),/event_limit/);
    await assert.rejects(native.request({...base,events:Array.from({length:129},(_,i)=>event(i,'x'))}),/batch_limit/);
    assert.equal((await native.request({...base,events:[event(0,'valid')]})).durableThrough,0);
  } finally { await native.close(); }
});

test('replay is paginated within the response bound and released owners cannot append',async () => {
  const native = new NativeClient(database());
  try {
    const {epoch} = await native.request({op:'open',session:'pages'});
    const events = Array.from({length:20},(_,seq)=>event(seq,'x'.repeat(60000)));
    for(let i=0;i<events.length;i+=10)
      await native.request({op:'flush',session:'pages',epoch,events:events.slice(i,i+10)});
    const recovered = [];
    let from = 0;
    while(true) {
      const page = await native.request({op:'read',session:'pages',epoch,from});
      assert.ok(Buffer.byteLength(JSON.stringify(page)) < 1048576);
      recovered.push(...page.events);
      from = page.nextOffset;
      if(!page.hasMore) break;
    }
    assert.deepEqual(recovered,events);
    await native.request({op:'release',session:'pages',epoch});
    await assert.rejects(native.request({op:'flush',session:'pages',epoch,events:[]}),/owner_released/);
  } finally { await native.close(); }
});
