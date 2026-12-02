import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import { Context } from '@deepseek-ai/cordis';
import SessionStore from '@deepseek-ai/dsh-session';
import SessionProjections from '@deepseek-ai/dsh-session-projection';
import AgentRegistry from '@deepseek-ai/dsh-agent';
import SystemPrompt from '@deepseek-ai/dsh-system-prompt';
import { bindAgentOwner, installNativeFactory } from './agent.mjs';
import { InstallationTools, installToolPipeline } from './tools.mjs';

const authority = { grant: 'fixture-grant', sessionId: 'owned' };
const input = id => ({ id, role: 'user', source: { kind: 'user' }, content: [{ type: 'text', text: id }] });

async function setup(t, native, flush = ({ events }) => ({ next: events.at(-1).seq + 1 }), pending = () => ({})) {
  const root = new Context();
  await root.plugin(SessionStore);
  await root.plugin(SessionProjections);
  await root.plugin(AgentRegistry);
  await root.plugin(SystemPrompt, { includeHarnessIdentity: false });
  await root.plugin(InstallationTools);
  const pipeline = await installToolPipeline(root);
  await installNativeFactory(root, async (method, payload, signal) => {
    if (method === 'flush') return flush(payload);
    if (method === 'pending') return pending(payload);
    if (method === 'close') return;
    const value = await native(method, payload, signal);
    return method === 'open' ? { segment: 'fixture-journal', ...value } : value;
  }, pipeline);
  t.after(() => root.fiber.dispose());
  return root;
}

test('compiled inbox matches the pinned upstream source', () => {
  const input = readFileSync(new URL('../probes/vendor/inbox.ts', import.meta.url), 'utf8');
  const output = readFileSync(new URL('./vendor/inbox.mjs', import.meta.url), 'utf8');
  assert.equal(output.replaceAll('\r\n', '\n').split('\n').slice(1).join('\n'),
    stripTypeScriptTypes(input, { mode: 'transform' }));
});

test('native factory preserves synchronous inbox state and does not publish work before setup', async t => {
  const calls = [];
  const root = await setup(t, async (action, payload) => {
    assert.equal(payload.grant, authority.grant);
    calls.push(action);
    if (action === 'turn') return { run: 'native-run' };
    if (action === 'status') return { active: false, state: 'completed', reply: { text: 'native', model: 'fixture' } };
    return {};
  });
  await assert.rejects(root.agents.create({ sessionId: 'owned' }), /did not grant/);
  let observed;
  const owner = root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    const consumer = ctx.plugin({
      inject: ['agents', 'systemPrompt'],
      async apply(ctx) {
        ctx.systemPrompt.variable('fixture_value', () => 'global');
        const handle = await ctx.agents.create({
          sessionId: 'owned',
          setup(scope, agent) {
            scope.systemPrompt.variable('fixture_value', () => 'local');
            agent.followup(input('one'));
            assert.equal(agent.inbox.nextTurn[0].id, 'one');
            assert.deepEqual(calls, ['open']);
            return { commit() { assert.deepEqual(calls, ['open']); } };
          },
        });
        await handle.agent.whenIdle();
        observed = handle.agent.session.snapshotEvents();
        await handle.dispose();
      },
    });
    await consumer;
  });
  await owner;
  assert.deepEqual(calls, ['open', 'turn', 'status']);
  assert.equal(observed.find(event => event.type === 'assistant/message').data.message.content[0].text, 'native');
  assert.equal(root.agents.get('owned'), undefined);
});

test('Stop during native admission cancels only the accepted input and waits for settlement', async t => {
  const accepted = Promise.withResolvers();
  const entering = Promise.withResolvers();
  const calls = [];
  const root = await setup(t, async (action, payload) => {
    calls.push([action, payload.message]);
    if (action === 'turn') {
      entering.resolve();
      await accepted.promise;
      return { run: 'native-run' };
    }
    if (action === 'stop') return { active: false, state: 'cancelled' };
    return {};
  });
  let handle;
  const owner = root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    await ctx.plugin({
      inject: ['agents'],
      async apply(ctx) { handle = await ctx.agents.create({ sessionId: 'owned' }); },
    });
  });
  await owner;
  assert.ok(handle);
  handle.agent.followup(input('first'));
  await entering.promise;
  handle.agent.followup(input('queued'));
  handle.agent.cancel({ kind: 'user' });
  accepted.resolve();
  await handle.agent.whenIdle();
  assert.deepEqual(calls, [['open', undefined], ['turn', 'first'], ['stop', 'first']]);
  assert.equal(handle.agent.session.snapshotEvents().at(-1).data.reason.kind, 'aborted');
  await handle.dispose();
});

test('resume seeds saved turns without publishing old events or starting native work', async t => {
  const calls = [];
  const cursor = { segment: 'some-segment', sequence: 21 };
  const record = (seq, value) => ({
    segment: 'some-segment',
    event: { seq, time: 42, type: 'plugin:example/state', ignorable: true, data: { value } },
  });
  const root = await setup(t, async (action, payload) => {
    calls.push(action);
    if (action === 'events') {
      assert.equal(payload.recordsOnly, true);
      if (payload.before === null) {
        return { events: [
          { ...record(22, 'unrelated journal'), segment: 'other-journal',
            event: { ...record(22, 'unrelated journal').event, sourceEventSeqs: [17] } },
          { ...record(21, 'linked'), event: { ...record(21, 'linked').event, sourceEventSeqs: [17] } },
        ], before: cursor };
      }
      assert.deepEqual(payload.before, cursor);
      return {
        events: [
          record(20, 'newest'),
          record(17, 'oldest'),
          { event: { ...record(16, 'effect').event, type: 'agent/inbox/spliced' } },
          { event: { ...record(15, 'unresolved sequence').event, sourceEventSeqs: [8] } },
        ],
        before: null,
      };
    }
    assert.equal(payload.restore, true);
    return { history: [{
      message: 'saved', text: 'saved', run: 'native-run', state: 'completed',
      createdAt: 101, reply: { text: 'saved reply', model: 'fixture' },
      messages: [input('saved'), { ...input('context'), source: { kind: 'fixture-clock', form: 'snapshot' } }],
      messageTimes: { context: 104222 },
      requests: [
        { position: 1, time: 103221, request: { model: 'fixture', maxTokens: 100, contextWindow: 8192 } },
        { position: 1, time: 104221, request: { model: 'fixture', maxTokens: 100, contextWindow: 8192, startsSeries: true } },
      ],
    }] };
  });
  const published = [];
  root.on('session/event', (_session, event) => published.push(event.type));
  let handle;
  await root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    await ctx.plugin({
      inject: ['agents'],
      async apply(ctx) { handle = await ctx.agents.resume({ resumeSessionId: 'owned' }); },
    });
  });
  const events = handle.agent.session.snapshotEvents();
  assert.equal(events.find(event => event.type === 'user/message').time, 101000);
  const added = events.find(event => event.type === 'user/message' && event.data.id === 'context');
  assert.equal(added.time, 104222);
  assert.equal(added.data.source.kind, 'fixture-clock');
  assert.deepEqual(events.filter(event => event.type === 'request/header').map(event => event.data.reason), ['initial', 'series']);
  assert.deepEqual(handle.agent.session.requestContext(), { provider: 'dolores', model: 'fixture', contextWindow: 8192 });
  assert.equal(handle.agent.session.requestHeader().config.maxTokens, 100);
  assert.throws(() => handle.agent.followup(input('context')), /already owns request context/);
  assert.equal(events.find(event => event.type === 'assistant/message').data.message.content[0].text, 'saved reply');
  const records = events.filter(e => e.type === 'plugin:example/state');
  assert.deepEqual(records.map(e => e.data.value), ['oldest', 'newest', 'linked']);
  assert.deepEqual(records[2].sourceEventSeqs, [records[0].seq]);
  assert.deepEqual(events.map(e => e.seq), events.map((_event, index) => index));
  assert.equal(handle.agent.inbox.hasPending, false);
  handle.agent.followup(input('saved'));
  await handle.agent.whenIdle();
  assert.deepEqual(calls, ['open', 'events', 'events']);
  assert.deepEqual(published, []);
  assert.deepEqual(handle.agent.session.snapshotEvents(), events);
  await handle.dispose();
});

test('failed event flush leaves accepted input visible and refuses native dispatch', async t => {
  let fail = true;
  const attempts = [];
  const effects = [];
  const root = await setup(t, async (method, payload) => {
    if (method === 'turn') {
      effects.push(payload);
      return { run: payload.message };
    }
    if (method === 'status') return { active: false, state: 'completed' };
    return {};
  }, ({ events }) => {
    attempts.push(events);
    if (fail) throw new Error('fixture storage exhausted');
    return { next: events.at(-1).seq + 1 };
  });
  let handle;
  await root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    await ctx.plugin({
      inject: ['agents'],
      async apply(ctx) { handle = await ctx.agents.create({ sessionId: 'owned' }); },
    });
  });
  handle.agent.followup(input('retained'));
  await handle.agent.whenIdle();
  assert.deepEqual(handle.agent.inbox.nextTurn.map(item => item.id), ['retained']);
  assert.deepEqual(effects, []);
  fail = false;
  assert.equal(await root.sessions.flush(handle.agent.session), true);
  assert.deepEqual(attempts[1], attempts[0]);
  assert.deepEqual(effects, []);
  handle.agent.followup(input('wake'));
  await handle.agent.whenIdle();
  assert.deepEqual(effects.map(item => item.message), ['retained', 'wake']);
  assert.equal(effects[0].event, attempts[0][0].seq);
  for (const item of effects) assert.equal(item.segment, 'fixture-journal');
  await handle.dispose();
});

test('idle injection joins only a waking turn and retains the group after a failed flush', async t => {
  let fail = true;
  const effects = [];
  const committed = new Set();
  const root = await setup(t, async (method, payload) => {
    if (method === 'turn') {
      for (const item of payload.inputs ?? [payload]) assert.ok(committed.has(item.event));
      effects.push(payload);
      return { run: payload.message };
    }
    if (method === 'status') return { active: false, state: 'completed' };
    return {};
  }, ({ events }) => {
    if (fail) throw new Error('fixture journal unavailable');
    for (const event of events) committed.add(event.seq);
    return { next: events.at(-1).seq + 1 };
  });
  let handle;
  await root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    await ctx.plugin({
      inject: ['agents'],
      async apply(ctx) { handle = await ctx.agents.create({ sessionId: 'owned' }); },
    });
  });
  const agent = handle.agent;
  agent.inject(input('idle-1'));
  agent.inject(input('idle-2'));
  assert.equal(agent.status, 'idle');
  await agent.whenIdle();
  assert.deepEqual(effects, []);
  agent.followup(input('wake'));
  await agent.whenIdle();
  assert.deepEqual(effects, []);
  assert.deepEqual(agent.inbox.nextStep.map(item => item.id), ['idle-1', 'idle-2']);
  assert.deepEqual(agent.inbox.nextTurn.map(item => item.id), ['wake']);

  fail = false;
  agent.followup(input('later'));
  await agent.whenIdle();
  assert.deepEqual(effects.map(item => item.message), ['wake', 'later']);
  assert.deepEqual(effects[0].inputs.map(item => item.message), ['idle-1', 'idle-2', 'wake']);
  assert.equal(effects[1].inputs, undefined);
  assert.deepEqual(agent.session.snapshotEvents().filter(event => event.type === 'user/message').map(event => event.data.id),
    ['idle-1', 'idle-2', 'wake', 'later']);
  await handle.dispose();
});

test('maintenance claims synchronously and delivers a queued followup only after native release', async t => {
  const admission = Promise.withResolvers();
  const finish = Promise.withResolvers();
  const calls = [];
  const root = await setup(t, async (method, payload) => {
    if (method === 'maintenance') {
      calls.push([payload.operation.kind, payload.id, payload.segment]);
      if (payload.operation.kind === 'begin') return admission.promise;
      if (payload.operation.kind === 'finish') return finish.promise;
      return true;
    }
    if (method === 'turn') {
      calls.push(['turn', payload.message]);
      return { run: 'native-run' };
    }
    if (method === 'status') return { active: false, state: 'completed' };
    return {};
  });
  let handle;
  await root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    await ctx.plugin({ inject: ['agents'], async apply(ctx) { handle = await ctx.agents.create({}); } });
  });
  const { agent } = handle;
  const entered = Promise.withResolvers();
  const work = agent.runMaintenance(async signal => {
    signal.throwIfAborted();
    entered.resolve();
    return 42;
  });
  assert.throws(() => agent.runMaintenance(async () => {}), /already has active work/);
  agent.followup(input('after-maintenance'));
  assert.equal(agent.status, 'idle');
  assert.equal(agent.inbox.nextTurn[0].id, 'after-maintenance');
  admission.resolve(true);
  await entered.promise;
  assert.ok(calls.every(([kind]) => kind !== 'turn'));
  finish.resolve({ released: true, cancelled: false });
  assert.equal(await work, 42);
  await agent.whenIdle();
  const [begin, release, turn] = calls;
  assert.deepEqual(begin, ['begin', release[1], 'fixture-journal']);
  assert.deepEqual(release, ['finish', begin[1], 'fixture-journal']);
  assert.deepEqual(turn, ['turn', 'after-maintenance']);
  await handle.dispose();
});

test('Stop can retain the inbox and a later steer wakes the retained inputs in order', async t => {
  const entering = Promise.withResolvers();
  const admitted = Promise.withResolvers();
  const calls = [];
  const root = await setup(t, async (method, payload) => {
    if (method === 'turn') {
      calls.push(payload);
      if (payload.message === 'first') {
        entering.resolve();
        await admitted.promise;
      }
      return { run: payload.message };
    }
    if (method === 'stop') return { active: false, state: 'cancelled' };
    if (method === 'status') return { active: false, state: 'completed' };
    return {};
  });
  let handle;
  await root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    await ctx.plugin({
      inject: ['agents'],
      async apply(ctx) { handle = await ctx.agents.create({ sessionId: 'owned' }); },
    });
  });
  const agent = handle.agent;
  agent.followup(input('first'));
  await entering.promise;
  agent.followup(input('retained-followup'));
  agent.cancel({ kind: 'user' }, { keepInbox: true });
  agent.inject(input('passive'));
  admitted.resolve();
  await agent.whenIdle();
  assert.deepEqual(calls.map(call => call.message), ['first']);
  assert.deepEqual(agent.inbox.nextStep.map(item => item.id), ['passive']);
  assert.deepEqual(agent.inbox.nextTurn.map(item => item.id), ['retained-followup']);
  agent.steer(input('wake'));
  await agent.whenIdle();
  assert.deepEqual(calls[1].inputs.map(item => item.message), ['passive', 'wake', 'retained-followup']);
  await handle.dispose();
});

test('resume checkpoints both pending queues together before exposing them to plugins', async t => {
  const pending = {
    'next-step': [input('restored-step')],
    'next-turn': [input('restored-turn')],
  };
  let failCheckpoint = true;
  const flushes = [];
  const turns = [];
  const root = await setup(t, async (method, payload) => {
    if (method === 'events') return { events: [], before: null };
    if (method === 'turn') {
      turns.push(payload);
      return { run: 'native-run' };
    }
    if (method === 'status') return { active: false, state: 'completed' };
    return {};
  }, ({ events }) => {
    flushes.push(events);
    if (failCheckpoint) throw new Error('fixture checkpoint failed');
    return { next: events.at(-1).seq + 1 };
  }, () => pending);
  const published = [];
  root.on('session/event', (_session, event) => published.push(event.type));
  let handle;
  await root.plugin(async ctx => {
    bindAgentOwner(ctx, authority);
    await ctx.plugin({
      inject: ['agents'],
      async apply(ctx) {
        await assert.rejects(ctx.agents.resume({ resumeSessionId: 'owned' }), /fixture checkpoint failed/);
        assert.equal(ctx.agents.get('owned'), undefined);
        failCheckpoint = false;
        handle = await ctx.agents.resume({ resumeSessionId: 'owned' });
      },
    });
  });
  const agent = handle.agent;
  await agent.whenIdle();
  assert.deepEqual(published, []);
  assert.deepEqual(turns, []);
  assert.deepEqual(agent.inbox.nextStep.map(item => item.id), ['restored-step']);
  assert.deepEqual(agent.inbox.nextTurn.map(item => item.id), ['restored-turn']);
  assert.equal(flushes.length, 2);
  assert.deepEqual(flushes[1].filter(event => event.type === 'agent/inbox/spliced')
    .map(event => event.data.target), ['next-step', 'next-turn']);
  agent.steer(input('explicit-wake'));
  await agent.whenIdle();
  assert.deepEqual(turns[0].inputs.map(item => item.message), ['restored-step', 'explicit-wake', 'restored-turn']);
  assert.equal(agent.inbox.hasPending, false);
  await handle.dispose();
});
