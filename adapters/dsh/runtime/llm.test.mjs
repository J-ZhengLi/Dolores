import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Context } from '@deepseek-ai/cordis';
import { installNativeLlm } from './llm.mjs';
import { nativeWork } from './authority.mjs';

test('native DSH model requests carry one job identity and emit ordered text and usage', async t => {
  const root = new Context();
  t.after(() => root.fiber.dispose());
  const calls = [];
  const model = { provider: 'dolores', id: 'fixture', name: 'fixture', inputModalities: ['text'] };
  await installNativeLlm(root, { grant: 'fixture', sessionId: 'chat' }, async payload => {
    calls.push(payload);
    switch (payload.request.kind) {
      case 'describe': return model;
      case 'start': return null;
      case 'poll': return { deltas: ['one', ' two'], outcome: {
        outputLimit: false, usage: { inputTokens: 7, outputTokens: 2, cachedInputTokens: 3 },
      } };
      case 'stop': return null;
    }
  });
  const options = { provider: 'dolores', model: 'fixture', maxTokens: 64,
    messages: [{ role: 'user', content: [{ type: 'text', text: 'fixture' }] }] };
  const llm = root.get('llm');
  assert.throws(() => llm.stream({ ...options, sessionId: 'foreign' }), /another conversation/);
  assert.throws(() => llm.registerAdapter([], {}), /owns the model provider/);
  const chunks = [];
  for await (const chunk of llm.stream(options)) chunks.push(chunk);
  assert.deepEqual(chunks.map(chunk => chunk.type), [
    'block-start', 'text-delta', 'text-delta', 'block-end', 'usage', 'finish',
  ]);
  assert.equal(chunks[3].block.text, 'one two');
  assert.equal(chunks[4].usage.inputTokens, 4);
  assert.deepEqual(chunks[5].reason, { kind: 'stop' });
  assert.deepEqual(calls.map(call => call.request.kind), ['describe', 'start', 'poll', 'stop']);
  const id = calls[1].request.id;
  assert.ok(calls.slice(1).every(call => call.request.id === id && call.grant === 'fixture'));
  assert.ok(calls.every(call => call.run === undefined));

  const run = { id: 'native-parent', message: 'accepted-input' };
  const controller = new AbortController();
  calls.length = 0;
  await nativeWork.run({ run, signal: controller.signal }, async () => {
    for await (const _chunk of llm.stream(options)) {}
  });
  assert.ok(calls.some(call => call.request.kind === 'start'));
  assert.ok(calls.every(call => call.run === run));
});

test('native DSH model streams completed tool proposals through the normal waterfall', async t => {
  const root = new Context();
  t.after(() => root.fiber.dispose());
  let start;
  await installNativeLlm(root, { grant: 'fixture', sessionId: 'chat' }, async payload => {
    if (payload.request.kind === 'start') start = payload.request;
    if (payload.request.kind === 'poll') {
      return { deltas: [], calls: [{ id: 'call-1', name: 'lookup', arguments: '{"q":"x"}' }],
        outcome: { outputLimit: false } };
    }
    if (payload.request.kind === 'describe') {
      return { provider: 'dolores', id: 'fixture', name: 'fixture', inputModalities: ['text'] };
    }
    return null;
  });
  const chunks = [];
  for await (const chunk of root.get('llm').stream({
    provider: 'dolores', model: 'fixture',
    messages: [{ role: 'user', content: [{ type: 'text', text: 'find x' }] }],
    tools: [{ name: 'lookup', description: 'lookup', parameters: { type: 'object' } }],
  })) chunks.push(chunk);
  assert.equal(start.tools[0].name, 'lookup');
  assert.deepEqual(chunks.find(chunk => chunk.type === 'block-end').block, {
    type: 'tool-call', id: 'call-1', name: 'lookup', arguments: '{"q":"x"}',
  });
});

test('native DSH rejects malformed completed tool proposals before consumers see them', async t => {
  const root = new Context();
  t.after(() => root.fiber.dispose());
  await installNativeLlm(root, { grant: 'fixture', sessionId: 'chat' }, async payload => {
    if (payload.request.kind === 'describe') {
      return { provider: 'dolores', id: 'fixture', name: 'fixture', inputModalities: ['text'] };
    }
    if (payload.request.kind === 'poll') {
      return { deltas: [], calls: [{ id: 1, name: 'lookup', arguments: '{}' }], outcome: { outputLimit: false } };
    }
    return null;
  });
  const chunks = [];
  for await (const chunk of root.get('llm').stream({
    provider: 'dolores', model: 'fixture',
    messages: [{ role: 'user', content: [{ type: 'text', text: 'find x' }] }],
    tools: [{ name: 'lookup', description: 'lookup', parameters: { type: 'object' } }],
  })) chunks.push(chunk);
  assert.equal(chunks.at(-1).reason.kind, 'error');
  assert.match(chunks.at(-1).reason.failure.message, /invalid completed tool call/);
});
