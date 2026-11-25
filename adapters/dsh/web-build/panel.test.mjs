import test from 'node:test';
import assert from 'node:assert/strict';
import { connect, handlePanelEscape } from './bridge.mjs';
import { createClientServices } from './services.mjs';

test('Escape leaves IME composition and consumed keystrokes with the WebView', () => {
  let closes = 0;
  let prevented = 0;
  const escape = { key: 'Escape', preventDefault: () => { prevented++; } };
  const close = () => { closes++; };
  for (const state of [{ isComposing: true }, { keyCode: 229 },
    { defaultPrevented: true }, { repeat: true }, { key: 'Enter' }]) {
    handlePanelEscape({ ...escape, ...state }, close);
  }
  assert.equal(closes, 0);
  assert.equal(prevented, 0);
  handlePanelEscape(escape, close);
  assert.equal(closes, 1);
  assert.equal(prevented, 1);
});

test('an independent fixture can register a supported slot and release it', () => {
  const services = createClientServices({ request() {} }, 'en');
  const fixture = () => 'fixture panel';
  let disposed = false;
  services.add({
    inject: ['slots', 'locale'],
    apply(ctx) {
      ctx.effect(() => ctx.slots.inject('settings.section', () =>
        ctx.slots.register({ name: 'settings.section', id: 'fixture' }, fixture)));
      return () => { disposed = true; };
    },
  });
  assert.equal(services.slot('settings.section', 'fixture').Component, fixture);
  assert.throws(() => services.add({ inject: ['externalEffect'], apply() {} }), /Unavailable client services/);
  services.dispose();
  assert.equal(services.slot('settings.section', 'fixture'), undefined);
  assert.equal(disposed, true);
});

test('client bridge correlates replies and cancels pending work when disposed', async () => {
  const port = new EventTarget();
  const sent = [];
  port.postMessage = message => sent.push(message);
  const bridge = connect(port, () => {});
  const expected = bridge.request('rpc', { endpoint: 'status' });
  const disconnected = bridge.request('rpc', {});
  const aborted = assert.rejects(disconnected, { name: 'AbortError' });
  port.dispatchEvent(new MessageEvent('message', {
    data: { v: 1, type: 'result', id: sent[0].id, result: 'ready' },
  }));
  assert.equal(await expected, 'ready');
  bridge.close();
  await aborted;
  await assert.rejects(bridge.request('rpc', {}), { name: 'AbortError' });
});
