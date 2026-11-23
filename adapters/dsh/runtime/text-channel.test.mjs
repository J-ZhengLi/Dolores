import assert from 'node:assert/strict';
import test from 'node:test';
import { openTextChannel } from './text-channel.mjs';

const account = { botId: 'fixture', fingerprint: 'b'.repeat(64) };
const route = { messageId: 'message', conversationId: 'chat', actorId: 'user', threadId: 'thread' };
const event = { ...account, version: 1, channel: 'feishu', messageId: 'message', reply: route };

function fixture() {
  let consumer;
  const state = { mode: 'disabled', replies: [], sends: [] };
  const service = {
    inboundVersion: 1,
    contractVersion: 1,
    async describeBot(botId) {
      assert.equal(botId, account.botId);
      return { version: 1, botId, channel: 'feishu', account,
        capabilities: ['exclusive-text-consumer', 'reply-text-checked', 'proactive-text-checked'] };
    },
    async consumeInbound(botId, { expectedFingerprint, onEvent }) {
      assert.equal(botId, account.botId);
      assert.equal(expectedFingerprint, account.fingerprint);
      assert.equal(consumer, undefined);
      state.mode = 'external-consumer';
      consumer = onEvent;
      return () => { consumer = undefined; };
    },
    async replyChecked(botId, exactRoute, text, options) {
      assert.equal(botId, account.botId);
      assert.equal(options.expectedFingerprint, account.fingerprint);
      assert.deepEqual(exactRoute, route);
      state.replies.push(text);
      return { sent: true, messageId: 'remote-reply' };
    },
    async sendChecked(botId, target, text, options) {
      assert.equal(botId, account.botId);
      assert.equal(options.expectedFingerprint, account.fingerprint);
      state.sends.push({ target, text, digest: options.expectedTargetDigest });
      return { sent: true };
    },
  };
  return { state, service, receive: (value = event) => {
    assert.ok(consumer, 'No exclusive consumer owns ingress');
    return consumer(value, { signal: new AbortController().signal });
  } };
}

test('exclusive intake acknowledges only the native commit and keeps provider mode on close', async () => {
  const { state, service, receive } = fixture();
  const shutdown = new AbortController();
  const commit = Promise.withResolvers();
  let entered = false;
  const channel = await openTextChannel(service, account, async value => {
    assert.equal(value, event);
    entered = true;
    return commit.promise;
  }, shutdown.signal);
  await assert.rejects(receive({ ...event, fingerprint: 'a'.repeat(64) }), /reviewed bot/);
  const received = receive();
  assert.ok(entered);
  assert.equal(await Promise.race([received, Promise.resolve('pending')]), 'pending');
  commit.resolve({ accepted: true });
  assert.deepEqual(await received, { accepted: true });
  assert.deepEqual(await channel.deliver({ kind: 'reply', route, text: 'saved reply' }),
    { state: 'accepted', messageId: 'remote-reply' });
  assert.deepEqual(state.replies, ['saved reply']);
  shutdown.abort();
  assert.equal(state.mode, 'external-consumer');
  assert.throws(receive, /No exclusive consumer/);
  assert.deepEqual(await channel.deliver({ kind: 'reply', route, text: 'late reply' }),
    { state: 'deferred', reason: 'channel-unavailable' });
  assert.deepEqual(state.replies, ['saved reply']);
});

test('storage refusal, disconnect, and ambiguous transport outcomes remain distinct', async () => {
  const { state, service, receive } = fixture();
  const channel = await openTextChannel(service, account, () => Promise.reject(new Error('store unavailable')));
  await assert.rejects(receive(), /store unavailable/);
  const reply = { kind: 'reply', route, text: 'saved reply' };
  for (const [code, expected] of [
    ['bot-not-connected', { state: 'deferred', reason: 'channel-unavailable' }],
    ['stale-route', { state: 'refused', reason: 'stale-route' }],
    ['reply-result-unknown', { state: 'uncertain', reason: 'outcome-unknown' }],
  ]) {
    service.replyChecked = async () => { throw Object.assign(new Error(code), { code }); };
    assert.deepEqual(await channel.deliver(reply), expected);
  }
  const send = { kind: 'send', targetId: 'target', targetDigest: 'reviewed', text: 'initiative' };
  assert.equal((await channel.deliver(send)).state, 'accepted');
  assert.deepEqual(state.sends, [{ target: 'target', digest: 'reviewed', text: 'initiative' }]);
  service.sendChecked = async () => { throw Object.assign(new Error(), { code: 'target-changed' }); };
  assert.deepEqual(await channel.deliver(send), { state: 'refused', reason: 'target-changed' });
  channel.close();
});
