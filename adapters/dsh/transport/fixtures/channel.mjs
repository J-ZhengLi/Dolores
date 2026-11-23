import { createHash } from 'node:crypto';
import { readFileSync, appendFileSync } from 'node:fs';
import { join } from 'node:path';

export const inject = ['connection', 'credentials', 'typertGateway', 'sessionController', 'workspaceController'];

export async function apply(ctx, config) {
  const marker = FIXTURE_MARKER;
  const note = value => appendFileSync(marker, JSON.stringify(value) + '\n');
  const { bots: [account] } = JSON.parse(readFileSync(join(config.dshHome, 'integrations/dsh-feishu/config.json')));
  if (account.consumerMode !== 'external-consumer') throw new Error('Unsafe connector profile mode');
  const secret = await ctx.credentials.resolve(account.secretRef);
  if (secret.value !== 'fixture-placeholder') throw new Error('Credential scope did not resolve');
  const { domain, appId, botOpenId } = account;
  const fingerprint = createHash('sha256').update(JSON.stringify({ provider: 'feishu', domain, appId, botOpenId })).digest('hex');
  const member = 'ou_fixture_owner';
  const route = { messageId: 'synthetic_message', conversationId: 'synthetic_chat', actorId: member };
  const event = { version: 1, channel: 'feishu', botId: account.id, fingerprint, at: '2026-11-24T00:00:00Z',
    eventId: 'synthetic_event', messageId: route.messageId, mentionedAccount: false,
    actor: { kind: 'user', id: member }, conversation: { kind: 'dm', id: route.conversationId },
    text: 'I prefer concise replies with one short example.', reply: route };
  const targets = [];
  ctx.provide('dshIm', {
    inboundVersion: 1, contractVersion: 1,
    async describeBot(botId) {
      return { version: 1, botId, channel: 'feishu', connected: true, account: { fingerprint },
        capabilities: ['exclusive-text-consumer', 'reply-text-checked', 'proactive-text-checked'] };
    },
    async consumeInbound(botId, options) {
      if (botId !== account.id || options.expectedFingerprint !== fingerprint) throw new Error('Wrong account');
      const first = await options.onEvent(event, { signal: options.signal });
      const second = await options.onEvent(event, { signal: options.signal });
      note({ kind: 'receive', accepted: first.accepted, deduplicated: second.accepted });
      return () => note({ kind: 'closed' });
    },
    async replyChecked(botId, reply, text, options) {
      if (botId !== account.id || options.expectedFingerprint !== fingerprint
          || Object.keys(route).some(key => reply[key] !== route[key])) throw new Error('Wrong reply route');
      note({ kind: 'delivery', text });
      return { sent: true, messageId: 'fixture-reply' };
    },
    async listTargets() { return targets; },
    async createTarget(botId, target) {
      if (botId !== account.id || target.kind !== 'user' || target.route.openId !== member) throw new Error('Wrong target');
      targets.push(target);
    },
    async sendChecked(botId, targetId, text, options) {
      const target = targets.find(item => item.targetId === targetId);
      if (!target || botId !== account.id || options.expectedFingerprint !== fingerprint) throw new Error('Wrong send authority');
      const digest = createHash('sha256').update(JSON.stringify({ kind: target.kind, route: target.route })).digest('hex');
      if (digest !== options.expectedTargetDigest) throw new Error('Wrong reviewed target');
      note({ kind: 'initiative', text });
      return { sent: true, messageId: 'fixture-initiative' };
    },
  });
}
