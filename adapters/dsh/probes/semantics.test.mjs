import test from 'node:test';
import assert from 'node:assert/strict';
import { z } from 'zod';
import { appendPluginRecord } from '@deepseek-ai/dsh-session';
import { createWorld, fixtureFactory, message } from './host.mjs';
import { ReactLoopInbox } from './vendor/inbox.ts';

// A normal Cordis consumer; exactly the same code runs against both assemblies.
const consumer = {
  name:'hc00-consumer', inject:['agents','sessionProjections'],
  async apply(ctx, {id, ready}) {
    const handle = await ctx.agents.create({sessionId:id});
    ready(handle);
    ctx.effect(() => () => handle.dispose());
  },
};

test('real registries and unchanged consumer use native factory without a model request',async () => {
  const world = await createWorld();
  try {
    let models = 0;
    world.root.agents.setFactory(await fixtureFactory(world.root,world.inboxProjection,async () => { models++; }));
    let handle;
    const plugin = await world.root.plugin(consumer,{id:'fixture',ready:value => { handle=value; }});
    assert.equal(models,0);
    assert.equal(world.root.agents.get('fixture').session,handle.agent.session);
    assert.throws(() => world.root.agents.setFactory({}),/factory/);
    await plugin.dispose();
    assert.equal(world.root.agents.get('fixture'),undefined);
    assert.equal(world.root.sessions.get('fixture'),undefined);
    assert.throws(() => handle.agent.followup(message('late')),/disposed/);
  } finally { await world.close(); }
});

test('synchronous inbox behavior equals pinned upstream facade, with immutable immediate projections',async () => {
  const world = await createWorld();
  try {
    world.root.agents.setFactory(await fixtureFactory(world.root,world.inboxProjection));
    const handle = await world.root.agents.create({sessionId:'adapter'});
    const oracleSession = world.root.sessions.create('upstream');
    const oracle = new ReactLoopInbox(world.inboxProjection.readerFor(oracleSession),oracleSession,{emit(){}});
    const exercise = inbox => {
      inbox.append('next-turn',message('a'));
      inbox.prepend('next-turn',message('b'));
      inbox.append('next-step',message('c'));
      assert.throws(() => inbox.append('next-turn',message('c')),/already pending/);
      const before = inbox.nextTurn;
      const removed = inbox.splice('next-turn',-1,Infinity,[message('d')]);
      assert.deepEqual(before.map(x => x.id),['b','a']);
      assert.equal(inbox.replace('b',message('e')),true);
      assert.equal(inbox.remove('absent'),false);
      return {removed,turn:inbox.nextTurn,step:inbox.nextStep};
    };
    assert.deepEqual(exercise(handle.agent.inbox),exercise(oracle));
    handle.agent.followup(message('followup'));
    handle.agent.steer(message('steer'));
    handle.agent.inject(message('context'));
    assert.deepEqual(handle.agent.inbox.nextTurn.map(x=>x.id),['e','d','followup']);
    assert.deepEqual(handle.agent.inbox.nextStep.map(x=>x.id),['c','steer','context']);
    await handle.agent.whenIdle();
    await handle.dispose();
  } finally { await world.close(); }
});

test('append reads are immediate; reentrant append fails without losing accepted event or later observers',async () => {
  const world = await createWorld();
  try {
    const projection = await world.root.sessionProjections.register({
      key:'probe-state',stateVersion:1,stateSchema:z.number(),init:()=>0,
      apply:(state,event) => event.type==='plugin:hc00/value' ? event.data.value : state,
      wire:{viewSchema:z.number(),view:state=>state},
    });
    const session = world.root.sessions.create('nested');
    const observed = [];
    world.root.on('session/event',(s,event) => {
      observed.push(['first',event.seq,projection.stateOf(s)]);
      assert.throws(() => appendPluginRecord(s,'plugin:hc00/value',{value:9}),/reenter|reentrant/i);
      throw new Error('intentional observer failure');
    });
    world.root.on('session/event',(_s,event) => observed.push(['second',event.seq]));
    const borrowed = {value:3};
    assert.equal(appendPluginRecord(session,'plugin:hc00/value',borrowed),0);
    borrowed.value = 99;
    assert.equal(projection.stateOf(session),3);
    assert.deepEqual(observed,[['first',0,3],['second',0]]);
    assert.equal(session.seq,1);
    assert.equal(world.root.sessionProjections.snapshot(session).values['probe-state'],3);
    await projection.dispose();
  } finally { await world.close(); }
});

test('serial creation hooks finish before a wake; failed setup cleans both registries',async () => {
  const world = await createWorld();
  const order = [];
  try {
    world.root.agents.setFactory(await fixtureFactory(world.root,world.inboxProjection,async () => { order.push('drive'); }));
    world.root.on('agent/created',async ({agent}) => {
      order.push('first'); agent.followup(message('during-hook'));
      await Promise.resolve(); order.push('awaited');
    });
    world.root.on('agent/created',() => { order.push('second'); });
    const handle = await world.root.agents.create({sessionId:'ordered'});
    await handle.agent.whenIdle();
    assert.deepEqual(order,['first','awaited','second','drive']);
    await assert.rejects(world.root.agents.create({sessionId:'failed',setup:()=>{throw new Error('setup failed');}}),/setup failed/);
    assert.equal(world.root.agents.get('failed'),undefined);
    assert.equal(world.root.sessions.get('failed'),undefined);
    await handle.dispose();
  } finally { await world.close(); }
});

test('Stop during a creation callback prevents effects; unrelated agent remains usable',async () => {
  const world = await createWorld();
  const effects = [];
  try {
    world.root.agents.setFactory(await fixtureFactory(world.root,world.inboxProjection,async agent=>effects.push(agent.id)));
    world.root.on('agent/created',({agent}) => {
      agent.followup(message('input-'+agent.id));
      if (agent.id==='cancelled') agent.cancel('user',{keepInbox:true});
    });
    const cancelled = await world.root.agents.create({sessionId:'cancelled'});
    const unrelated = await world.root.agents.create({sessionId:'unrelated'});
    await Promise.all([cancelled.agent.whenIdle(),unrelated.agent.whenIdle()]);
    assert.deepEqual(effects,['unrelated']);
    await cancelled.dispose(); await unrelated.dispose();
  } finally { await world.close(); }
});

test('provider unload waits for active callback and keeps its session attached through drain',async () => {
  const world = await createWorld();
  try {
    const started = Promise.withResolvers();
    const release = Promise.withResolvers();
    const order = [];
    const factory = await fixtureFactory(world.root,world.inboxProjection,async (agent,signal) => {
      started.resolve();
      await release.promise;
      assert.equal(signal.aborted,true);
      assert.equal(world.root.sessions.get(agent.id),agent.session);
      order.push('drained');
    });
    world.root.agents.setFactory(factory);
    const handle = await world.root.agents.create({sessionId:'drain'});
    world.root.on('agent/disposed',()=>order.push('detached'));
    handle.agent.followup(message('input'));
    await started.promise;
    const provider = [...world.root.registry.values()].find(entry=>entry.callback.name==='NativeFactory');
    const unloading = [...provider.fibers][0].dispose();
    release.resolve();
    await unloading;
    assert.deepEqual(order,['drained','detached']);
    assert.equal(world.root.sessions.get('drain'),undefined);
    await handle.dispose();
  } finally { await world.close(); }
});
