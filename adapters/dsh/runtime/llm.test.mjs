import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Context } from '@deepseek-ai/cordis';
import { installNativeLlm } from './llm.mjs';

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
});
