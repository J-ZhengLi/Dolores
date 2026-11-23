import test from 'node:test';
import assert from 'node:assert/strict';
import { PassThrough, Writable } from 'node:stream';
import { encodeFrame, readFrames } from './framing.mjs';
import { connect } from './peer.mjs';

const hello = {
  protocol: 1, schema: 1, hostVersion: 'fixture',
  baselineDigest: 'sha256:' + 'a'.repeat(64),
  capabilities: ['fixture'],
  limits: { frameBytes: 2048, eventBytes: 512, pendingRequests: 2 },
};

function pair(t) {
  const leftToRight = new PassThrough();
  const rightToLeft = new PassThrough();
  t.after(() => {
    leftToRight.destroy();
    rightToLeft.destroy();
  });
  return {
    left: options => connect(rightToLeft, leftToRight, { hello, ...options }),
    right: options => connect(leftToRight, rightToLeft, { hello, ...options }),
    rightToLeft, leftToRight,
  };
}

test('framing preserves split UTF-8 and rejects oversize, invalid and partial frames', async () => {
  const encoded = encodeFrame({ text: '中' }, 100);
  const fragments = async function* () {
    yield encoded.subarray(0, 3);
    yield encoded.subarray(3, 6);
    yield encoded.subarray(6);
    yield Buffer.concat([encoded, encoded]);
  };
  const results = [];
  for await (const value of readFrames(fragments(), () => 100)) results.push(value);
  assert.deepEqual(results, Array.from({ length: 3 }, () => ({ text: '中' })));

  const check = async (data, limit) => {
    for await (const _ of readFrames([data], () => limit)) { /* consume */ }
  };
  await assert.rejects(check(Buffer.from([0, 0, 0, 0]), 100), /byte limit/);
  await assert.rejects(check(encoded.subarray(0, 4), 8), /byte limit/);
  await assert.rejects(check(encoded.subarray(0, encoded.length - 1), 100), /partial/);
  await assert.rejects(check(Buffer.from([0, 0, 0, 1, 0xff]), 100), /encoding/i);
});

test('negotiated peers can issue nested callbacks and reject oversized outputs', async t => {
  const link = pair(t);
  let right;
  const handlers = new Map([
    ['nested', async item => await right.call('double', item) + 1],
    ['large', () => 'x'.repeat(4096)],
  ]);
  const [left, other] = await Promise.all([
    link.left({ handlers: new Map([['double', x => x * 2]]), requiredCapabilities: ['fixture'] }),
    link.right({
      handlers,
      hello: { ...hello, limits: { frameBytes: 1024, eventBytes: 128, pendingRequests: 1 } },
    }),
  ]);
  right = other;
  assert.deepEqual(left.limits, { frameBytes: 1024, eventBytes: 128, pendingRequests: 1 });
  assert.equal(await left.call('nested', 3), 7);
  await assert.rejects(left.call('missing', null), /unknownMethod/);
  await assert.rejects(left.call('large', null), /responseTooLarge/);
  await assert.rejects(left.call('nested', 'x'.repeat(2048)), /byte limit/);
  assert.equal(await left.call('nested', 4), 9);
  left.close();
  other.close();
});

test('Hello refuses mismatched baseline, missing capabilities and a pre-Hello call', async t => {
  const mismatch = pair(t);
  const failed = Promise.allSettled([
    mismatch.left(),
    mismatch.right({ hello: { ...hello, baselineDigest: 'sha256:' + 'b'.repeat(64) } }),
  ]);
  assert.ok((await failed).some(row => /baseline digest mismatch/.test(row.reason?.message)));

  const missing = pair(t);
  const [required, other] = await Promise.allSettled([
    missing.left({ requiredCapabilities: ['unavailable'] }),
    missing.right(),
  ]);
  assert.match(required.reason.message, /capability negotiation/);
  if (other.status === 'fulfilled') other.value.close();

  const premature = pair(t);
  const ready = premature.left();
  premature.rightToLeft.write(encodeFrame({ kind: 'call', id: 1, method: 'run', payload: null }, 100));
  await assert.rejects(ready, /Hello must precede calls/);
});

test('cancel and deadlines release pending calls without accepting wrong responses', async t => {
  const link = pair(t);
  const started = Promise.withResolvers();
  const stopped = Promise.withResolvers();
  const handlers = new Map([
    ['hold', (_, signal) => new Promise(resolve => {
      started.resolve();
      signal.addEventListener('abort', () => {
        stopped.resolve();
        resolve('late value');
      }, { once: true });
    })],
    ['echo', value => value],
  ]);
  const [left, right] = await Promise.all([link.left(), link.right({ handlers })]);
  const cancel = new AbortController();
  const waiting = left.call('hold', null, { signal: cancel.signal });
  await started.promise;
  cancel.abort();
  await assert.rejects(waiting, /canceled/);
  await stopped.promise;
  // The cancel may race with a response already on the wire.
  link.rightToLeft.write(encodeFrame({ kind: 'result', id: 1, payload: 'stale' }, 100));
  assert.equal(await left.call('echo', 'current'), 'current');

  await assert.rejects(left.call('hold', null, { timeoutMs: 25 }), /timed out/);
  assert.equal(await left.call('echo', 'after timeout'), 'after timeout');
  link.rightToLeft.write(encodeFrame({ kind: 'result', id: 99, payload: 'unissued' }, 100));
  await assert.rejects(left.call('echo', 'another'), /Unmatched DSH result/);
  right.close();
});

test('pending budget and pipe close settle every request', async t => {
  const link = pair(t);
  const handlers = new Map([['hold', (_value, signal) => new Promise(resolve => {
    signal.addEventListener('abort', () => resolve(null), { once: true });
  })]]);
  const [left, right] = await Promise.all([link.left(), link.right({ handlers })]);
  const one = left.call('hold', null);
  const two = left.call('hold', null);
  await assert.rejects(left.call('hold', null), /pending request limit/);
  const outcome = Promise.allSettled([one, two]);
  link.rightToLeft.end();
  for (const item of await outcome) assert.match(item.reason.message, /pipe closed/);
  right.close();
});

test('startup abort and a stalled writer release the connection', async t => {
  const link = pair(t);
  const controller = new AbortController();
  const ready = link.left({ signal: controller.signal });
  controller.abort();
  await assert.rejects(ready, /connection canceled/);

  const input = new PassThrough();
  const stalled = new Writable({ write() {} });
  t.after(() => {
    input.destroy();
    stalled.destroy();
  });
  const waiting = connect(input, stalled, { hello });
  input.write(encodeFrame({ kind: 'hello', hello }, 1024));
  const peer = await waiting;
  for (let index = 0; index < 65 && !stalled.destroyed; index++) {
    const signal = new AbortController();
    const call = peer.call('fixture', null, { signal: signal.signal });
    signal.abort();
    await assert.rejects(call, /canceled|backpressure/);
  }
  assert.ok(stalled.destroyed);
  await assert.rejects(peer.call('fixture', null), /backpressure/);
});
