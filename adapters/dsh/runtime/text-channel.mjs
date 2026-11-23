import { createHash } from 'node:crypto';

const replyCapability = 'reply-text-checked';
const sendCapability = 'proactive-text-checked';
const intakeCapability = 'exclusive-text-consumer';

const knownRefusals = new Set([
  'account-changed', 'account-unverified', 'bad-request', 'capability-unavailable',
  'stale-route', 'target-changed', 'unknown-target',
]);

// `accept` returns only after native storage commits the original event and
// its input. The provider owns session mode and rechecks the exact send route.
export async function openTextChannel(service, account, accept, signal) {
  if (service?.inboundVersion !== 1 || service.contractVersion !== 1) {
    throw new Error('This DSH service does not support exclusive text intake.');
  }
  const { botId, fingerprint } = account;
  const owner = new AbortController();
  const lifetime = signal ? AbortSignal.any([signal, owner.signal]) : owner.signal;
  let release;
  const close = () => {
    owner.abort();
    signal?.removeEventListener('abort', close);
    release?.();
    release = undefined;
  };
  try {
    lifetime.throwIfAborted();
    signal?.addEventListener('abort', close, { once: true });
    const description = await service.describeBot(botId);
    lifetime.throwIfAborted();
    if (description.version !== 1 || description.botId !== botId
        || description.account?.fingerprint !== fingerprint
        || !description.capabilities?.includes(intakeCapability)
        || !description.capabilities.includes(replyCapability)) {
      throw new Error('The reviewed bot cannot own exclusive text intake.');
    }
    release = await service.consumeInbound(botId, {
      expectedFingerprint: fingerprint,
      signal: lifetime,
      async onEvent(event, { signal: deliverySignal }) {
        const input = AbortSignal.any([deliverySignal, lifetime]);
        input.throwIfAborted();
        if (event.version !== 1 || event.botId !== botId
            || event.channel !== description.channel || event.fingerprint !== fingerprint) {
          throw new Error('Inbound event identity differs from the reviewed bot.');
        }
        const result = await accept(event, input);
        input.throwIfAborted();
        return { accepted: result?.accepted === true };
      },
    });
    lifetime.throwIfAborted();

    async function deliver(intent, signal) {
      const attempt = signal ? AbortSignal.any([signal, lifetime]) : lifetime;
      if (attempt.aborted) return { state: 'deferred', reason: 'channel-unavailable' };
      const options = { expectedFingerprint: fingerprint, signal: attempt };
      try {
        let result;
        if (intent.kind === 'reply') {
          result = await service.replyChecked(botId, intent.route, intent.text, options);
        } else if (intent.kind === 'send' && description.capabilities.includes(sendCapability)) {
          result = await service.sendChecked(botId, intent.targetId, intent.text, {
            ...options, expectedTargetDigest: intent.targetDigest,
          });
        } else {
          return { state: 'refused', reason: 'capability-unavailable' };
        }
        if (result?.sent === true) {
          const messageId = typeof result.messageId === 'string' && result.messageId.length <= 512
            ? result.messageId : undefined;
          return { state: 'accepted', messageId };
        }
        if (knownRefusals.has(result?.code)) return { state: 'refused', reason: result.code };
        return { state: 'uncertain', reason: 'outcome-unknown' };
      } catch (error) {
        if (intent.kind === 'reply' && error?.code === 'bot-not-connected') {
          return { state: 'deferred', reason: 'channel-unavailable' };
        }
        if (knownRefusals.has(error?.code)) return { state: 'refused', reason: error.code };
        return { state: 'uncertain', reason: 'outcome-unknown' };
      }
    }

    async function available() {
      lifetime.throwIfAborted();
      const current = await service.describeBot(botId);
      return current.connected === true && current.account?.fingerprint === fingerprint
        && current.capabilities?.includes(sendCapability);
    }

    async function registerTarget({ id, openId }) {
      if (!await available()) throw new Error('The verified channel cannot send to a proactive target.');
      lifetime.throwIfAborted();
      const route = { openId };
      const digest = createHash('sha256').update(JSON.stringify({ kind: 'user', route })).digest('hex');
      let current = (await service.listTargets(botId)).find(item => item.targetId === id);
      lifetime.throwIfAborted();
      if (!current) {
        await service.createTarget(botId, { targetId: id, name: 'Dolores', kind: 'user', route });
        current = (await service.listTargets(botId)).find(item => item.targetId === id);
      }
      if (current?.kind !== 'user' || current.route?.openId !== openId || Object.keys(current.route).length !== 1) {
        throw new Error('The saved proactive target differs from this private principal.');
      }
      return { id, digest };
    }

    return { close, deliver, available, registerTarget };
  } catch (error) {
    close();
    throw error;
  }
}
