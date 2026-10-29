// Feasibility assembly only: a real Cordis world with no stock agent driver.
import { Context, Service } from '@deepseek-ai/cordis';
import SessionStore from '@deepseek-ai/dsh-session';
import SessionProjections from '@deepseek-ai/dsh-session-projection';
import AgentRegistry, { agentEvents } from '@deepseek-ai/dsh-agent';
import { createScope } from '@deepseek-ai/dsh-scope';
import { ReactLoopInbox, inboxProjectionDefinition } from './vendor/inbox.ts';

export async function createWorld() {
  const root = new Context();
  await root.plugin(SessionStore);
  await root.plugin(SessionProjections);
  await root.plugin(AgentRegistry);
  const inboxProjection = await root.sessionProjections.register(inboxProjectionDefinition);
  return { root, inboxProjection, close: () => root.fiber.dispose() };
}

export async function fixtureFactory(root, inboxProjection, driver) {
  const createAgent = async function (owner, options) {
    const agent = { id: options.sessionId, options: options.agentOptions ?? {}, status: 'idle' };
    // The consumer only injects `agents`; the provider owns its dependencies.
    // Never widen the consumer's service scope to make a facade appear to work.
    agent.session = this.runtime.ctx.sessions.prepare(agent.id, { seed: options.seed, meta: options.meta });
    const scope = createScope(this.runtime.ctx, agent);
    agent.ctx = scope.ctx;
    const sessionDetach = scope.ctx.sessions.enter(agent.session);
    let agentDetach;
    let disposed = false;
    let published = false;
    let waking = false;
    let work = Promise.resolve();
    let signal = new AbortController();
    const publication = Promise.withResolvers();
    let disposing;
    let unfollowOwner, unfollowScope;
    const teardown = () => disposing ??= (async () => {
      disposed = true;
      signal.abort('disposed');
      await publication.promise;
      await work.catch(() => {});
      await scope.dispose();
      await agentDetach?.();
      sessionDetach();
    })();
    const dispose = async () => {
      try { await teardown(); }
      finally { await unfollowOwner?.(); await unfollowScope?.(); }
    };
    // Preserve the original scope disposer identity so Cordis nests cleanup.
    unfollowScope = this.runtime.ctx.effect(function* () {
      yield scope.rawDispose;
      yield () => teardown();
    });
    unfollowOwner = owner.effect(() => () => teardown());
    agent.inbox = new ReactLoopInbox(inboxProjection.readerFor(agent.session), agent.session, agentEvents(agent.ctx,agent));
    const wake = () => {
      if (published && waking) {
        waking = false;
        agent.status = 'running';
        work = work.then(async () => {
          if (signal.signal.aborted) return;
          await driver?.(agent,signal.signal);
        }).finally(() => { agent.status = 'idle'; });
      }
    };
    agent.send = (message, target, wakeup) => {
      if (disposed) throw new Error('disposed');
      agent.inbox.append(target,message);
      waking ||= wakeup;
      wake();
    };
    agent.followup = message => agent.send(message,'next-turn',true);
    agent.steer = message => agent.send(message,'next-step',true);
    agent.inject = message => agent.send(message,'next-step',false);
    agent.whenIdle = () => work;
    agent.cancel = (cause, options = {}) => {
      signal.abort(cause);
      if (!options.keepInbox) agent.inbox.clear();
    };
    try {
      scope.ctx.sessions.announce(agent.session);
      const setup = await options.setup?.(scope.ctx,agent);
      setup?.commit();
      options.signal?.throwIfAborted();
      agentDetach = scope.ctx.agents.enter(agent, options.parentAgent);
      await scope.ctx.agents.announce(agent,'startup',options.signal);
      published = true;
      wake();
      return { agent, dispose };
    } catch (error) {
      publication.resolve();
      await dispose();
      throw error;
    } finally {
      publication.resolve();
    }
  };
  class NativeFactory extends Service {
    static inject = ['sessions','agents','sessionProjections'];
    constructor(ctx) { super(ctx,'hc00Factory'); this.runtime = {ctx}; }
    createAgent(owner,options) { return createAgent.call(this,owner,options); }
    resume(owner,options) { return createAgent.call(this,owner,{...options,sessionId:options.resumeSessionId}); }
  }
  await root.plugin(NativeFactory);
  return root.hc00Factory;
}

export function message(id, text = id) {
  return { id, role:'user',source:{kind:'user'},content:[{type:'text',text}] };
}
