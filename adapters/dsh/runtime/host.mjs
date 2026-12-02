import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { Context } from '@deepseek-ai/cordis';
import SessionStore from '@deepseek-ai/dsh-session';
import SessionProjections from '@deepseek-ai/dsh-session-projection';
import AgentRegistry from '@deepseek-ai/dsh-agent';
import SystemPrompt from '@deepseek-ai/dsh-system-prompt';
import { LIMITS } from '../contracts.mjs';
import { connect } from '../transport/peer.mjs';
import { ipcStreams } from './ipc.mjs';
import { mountService } from './bundles.mjs';
import { bindEvents, installNativeFactory } from './agent.mjs';
import { InstallationTools, installToolPipeline } from './tools.mjs';
import { installNativeStorage } from './storage.mjs';
import { installNativeLlm } from './llm.mjs';
import { installSessionQuery } from './session-query.mjs';
import { channelServices } from './channel-services.mjs';
import { openTextChannel } from './text-channel.mjs';

if (typeof process.send !== 'function' || !process.connected) {
  throw new Error('Start the DSH runtime through its owned broker.');
}

const baseline = readFileSync(new URL('../baseline.json', import.meta.url));
const manifest = JSON.parse(baseline.toString('utf8'));
if (process.versions.node !== manifest.node.version) {
  throw new Error('DSH runtime differs from the pinned Node version.');
}
const root = new Context();
const { input, output } = ipcStreams(process);
let bundles;

class InstallationSessions extends SessionStore {
  enter(session) {
    bindEvents(this.ctx, session);
    return super.enter(session);
  }
}

class InstallationAgents extends AgentRegistry {
  enter(agent, ...args) {
    bindEvents(this.ctx, agent);
    return super.enter(agent, ...args);
  }
}

try {
  await root.plugin(SessionStore);
  await root.plugin(SessionProjections);
  await root.plugin(AgentRegistry);
  const connected = Promise.withResolvers();
  const native = async (method, args, signal) => {
    const peer = await connected.promise;
    const response = await peer.call(method, args, { signal });
    if (response?.ok !== true) throw new Error(response?.error ?? 'Native DSH agent request failed.');
    return response.value;
  };
  const nativeAgent = (method, args, signal) => native('native.agent.' + method, args, signal);
  const channels = new WeakMap();
  bundles = mountService(root, manifest, async (ctx, authority, channel) => {
    await ctx.plugin(InstallationSessions);
    await ctx.plugin(SessionProjections);
    await ctx.plugin(InstallationAgents);
    await ctx.plugin(SystemPrompt, { includeHarnessIdentity: false });
    await ctx.plugin(InstallationTools);
    if (authority) {
      await installNativeStorage(ctx, authority, (args, signal) => native('native.storage.apply', args, signal));
      await installNativeLlm(ctx, authority, (args, signal) => native('native.model.request', args, signal));
      await installSessionQuery(ctx, authority, (args, signal) => native('native.session.read', args, signal));
    }
    const services = await installNativeFactory(ctx, nativeAgent, await installToolPipeline(ctx),
      (args, signal) => native('native.model.primary', args, signal));
    if (channel) {
      const lifetime = new AbortController();
      ctx.effect(() => () => lifetime.abort());
      const call = (method, args, signal) => native('native.channel.' + method, {
        ...authority, account: channel.account.id, revision: channel.account.revision, ...args,
      }, signal);
      const provided = channelServices(call, lifetime.signal);
      await ctx.plugin(scope => {
        for (const [name, service] of Object.entries(provided)) scope.provide(name, service);
      });
      channels.set(services, { call, lifetime });
    }
    return services;
  }, async (ctx, services, plan, signal) => {
    if (!plan.channel) return;
    const { call, lifetime } = channels.get(services);
    const channel = await openTextChannel(ctx.get('dshIm'), plan.channel.account,
      (event, inputSignal) => call('accept', { event }, inputSignal),
      AbortSignal.any([signal, lifetime.signal]));
    ctx.effect(() => channel.close);
    services.deliver = async ({ delivery, attempt }, requestSignal) => {
      let current;
      try {
        current = await call('canSend', attempt, requestSignal);
      } catch {
        return { state: 'deferred', reason: 'channel-unavailable' };
      }
      return current === true ? channel.deliver(delivery, requestSignal)
        : { state: 'cancelled', reason: 'source-changed' };
    };
    services.channelStatus = async () => ({ available: await channel.available() });
    services.channelTarget = args => channel.registerTarget(args.target);
  });
  const peer = await connect(input, output, {
    hello: {
      protocol: LIMITS.protocol, schema: LIMITS.schema,
      hostVersion: process.versions.node,
      baselineDigest: 'sha256:' + createHash('sha256').update(baseline).digest('hex'),
      capabilities: ['host.describe', 'host.mount', 'host.unmount', 'host.prompt', 'host.prompt.admit', 'host.tool',
        'host.compaction.policy', 'host.model.stream',
        'host.channel.deliver', 'host.channel.status', 'host.channel.target'],
      limits: {
        frameBytes: LIMITS.frameBytes, eventBytes: LIMITS.eventBytes,
        pendingRequests: LIMITS.pendingRequests,
      },
    },
    handlers: new Map([
      ['host.mount', bundles.mount],
      ['host.unmount', bundles.unmount],
      ['host.prompt', bundles.prompt],
      ['host.prompt.admit', bundles.admit],
      ['host.compaction.policy', bundles.compactionPolicy],
      ['host.model.stream', bundles.modelStream],
      ['host.tool', bundles.tool],
      ['host.channel.deliver', bundles.deliver],
      ['host.channel.status', bundles.channelStatus],
      ['host.channel.target', bundles.channelTarget],
      ['host.describe', () => ({
        sessionStore: Boolean(root.sessions),
        projections: Boolean(root.sessionProjections),
        registry: Boolean(root.agents),
        dshVersion: manifest.dshSource.version,
        nodeVersion: process.versions.node,
      })],
    ]),
  });
  connected.resolve(peer);
  await peer.closed;
} finally {
  try {
    await root.fiber.dispose();
  } finally {
    bundles?.close();
    if (process.connected) process.disconnect();
  }
}
