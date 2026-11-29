import { Context, Service } from '@deepseek-ai/cordis';
import { agentEvents } from '@deepseek-ai/dsh-agent';
import { pluginRecordOf } from '@deepseek-ai/dsh-session';
import { createScope } from '@deepseek-ai/dsh-scope';
import { renderContextSections, renderPrompt } from '@deepseek-ai/dsh-system-prompt';
import { setTimeout as wait } from 'node:timers/promises';
import { isDeepStrictEqual } from 'node:util';
import { LIMITS } from '../contracts.mjs';
import { ReactLoopInbox, inboxProjectionDefinition } from './vendor/inbox.mjs';
import { invokeTool, toolStep } from './tools.mjs';
import { nativeWork } from './authority.mjs';

const owners = new WeakMap();
const append = { surfaceOp: 'append' };
const RESTORE_RECORDS = 128;
const RESTORE_RECORD_BYTES = 512 * 1024;
const scopeServices = {
  inject: ['sessions', 'agents', 'sessionProjections', 'systemPrompt', 'tools'],
  apply() {},
};
const unsupported = feature => { throw new Error('Native Dolores does not yet provide DSH ' + feature + '.'); };

export function bindEvents(ctx, subject) {
  const filter = ctx[Context.filter];
  if (filter) Object.defineProperty(subject, Context.filter, { value: filter, configurable: true });
}

export function bindAgentOwner(ctx, authority) {
  if (typeof authority?.grant !== 'string' || typeof authority?.sessionId !== 'string') {
    throw new Error('Invalid native DSH agent authority.');
  }
  owners.set(ctx.fiber, Object.freeze({ grant: authority.grant, sessionId: authority.sessionId }));
}

function authorityFor(owner, sessionId) {
  for (let fiber = owner.fiber; fiber;) {
    const authority = owners.get(fiber);
    if (authority) {
      if (sessionId !== undefined && authority.sessionId !== sessionId) break;
      return authority;
    }
    const parent = fiber.parent?.fiber;
    if (parent === fiber) break;
    fiber = parent;
  }
  throw new Error('The native owner did not grant this DSH session.');
}

function inputText(message) {
  if (message?.role !== 'user' || typeof message.id !== 'string' || !message.id
      || !Array.isArray(message.content) || !message.content.length
      || message.content.some(part => part?.type !== 'text' || typeof part.text !== 'string')) {
    throw new Error('Native DSH turns currently require an identified text input.');
  }
  const text = message.content.map(part => part.text).join('\n');
  if (Buffer.byteLength(text) > 16 * 1024 || !text.trim()) {
    throw new Error('Choose nonempty native input within 16 KiB.');
  }
  return text;
}

async function preStepContexts(dispatch, offered, step, turn, modelSelection, signal) {
  const messages = structuredClone(offered);
  const decision = await dispatch.waterfall('agent/pre-step', {
    messages, step, turn, modelSelection, signal,
  }, () => Promise.resolve({ kind: 'enter', messages }));
  signal.throwIfAborted();
  if (decision?.kind === 'reject') throw new Error('A DSH pre-step hook rejected the native request.');
  if (decision?.kind !== 'enter' || !Array.isArray(decision.messages)
      || decision.startsRequestSeries !== undefined) {
    throw new Error('The DSH pre-step decision requires an unsupported request transformation.');
  }
  if (decision.messages.length > offered.length + 16
      || !isDeepStrictEqual(decision.messages.slice(0, offered.length), offered)) {
    throw new Error('DSH pre-step hooks must preserve the admitted input and may add at most 16 context messages.');
  }
  const ids = new Set(offered.map(message => message.id));
  return decision.messages.slice(offered.length).map(message => {
    const kind = message?.source?.kind;
    if (typeof kind !== 'string' || !/^[a-zA-Z0-9_.:/-]{1,96}$/.test(kind)
        || kind === 'user' || ids.has(message?.id)) {
      throw new Error('DSH pre-step context requires a distinct message identity and a plugin context source.');
    }
    const text = inputText(message);
    ids.add(message.id);
    return { name: 'agent/pre-step/' + kind, text };
  });
}

function appendTurnEnd(emit, turn, run, result, cause) {
  if (result.reply) {
    emit('step/start', { turn, step: 1 });
    emit('assistant/message', {
      turn, step: 1, stream: [],
      message: {
        id: run, role: 'assistant',
        source: { kind: 'model', provider: 'dolores', model: result.reply.model },
        content: [{ type: 'text', text: result.reply.text }],
      },
    }, append);
    emit('step/end', { turn, step: 1 });
  }
  const reason = result.state === 'completed' ? { kind: 'completed' }
    : result.state === 'cancelled' ? { kind: 'aborted', reason: cause ?? { kind: 'user' } }
    : { kind: result.state === 'interrupted' ? 'interrupted' : 'blocked' };
  emit('turn/end', { turn, reason });
}

async function restorePluginRecords(native, journal, signal) {
  const records = [];
  let before = null;
  let bytes = 0;
  for (let pages = 0; pages < 8; pages++) {
    const page = await native('events', { ...journal, before, recordsOnly: true }, signal);
    for (const { segment, event } of page.events) {
      const record = pluginRecordOf(event);
      if (!record || event.surfaceOp !== undefined) continue;
      const sources = event.sourceEventSeqs;
      if (sources !== undefined && (!Array.isArray(sources) || !sources.length
          || new Set(sources).size !== sources.length
          || sources.some(seq => !Number.isSafeInteger(seq) || seq < 0 || seq >= record.seq))) continue;
      const saved = { segment, record, sources };
      bytes += Buffer.byteLength(JSON.stringify(saved));
      if (bytes > RESTORE_RECORD_BYTES || records.length >= RESTORE_RECORDS) return records.reverse();
      records.push(saved);
    }
    if (!page.before) break;
    before = page.before;
  }
  return records.reverse();
}

export async function installNativeFactory(root, native, pipeline) {
  const projection = await root.get('sessionProjections').register(inboxProjectionDefinition);
  const flushers = new WeakMap();
  const runs = new Map();
  const route = method => (request, signal) => {
    const owner = runs.get(request.segment);
    if (!owner) throw new Error('The DSH agent session was closed.');
    return owner[method](request, signal);
  };
  root.on('session/flush', session => flushers.get(session)?.());

  class NativeFactory extends Service {
    static inject = ['sessions'];
    constructor(ctx) {
      super(ctx, 'doloresAgentFactory');
      this.runtime = { ctx };
    }
    createAgent(owner, options) { return create.call(this, owner, options, 'startup'); }
    resume(owner, options) {
      return create.call(this, owner, { ...options, sessionId: options.resumeSessionId }, 'resume');
    }
  }

  async function create(owner, options, origin) {
    const authority = authorityFor(owner, options.sessionId);
    if (options.parentAgent || options.seed?.length || options.inheritedEventCount) {
      unsupported('delegation or history seed');
    }
    if (options.meta?.cwd || options.meta?.parentSession) unsupported('plugin-owned workspace selection');
    options.signal?.throwIfAborted();
    const opened = await native('open', { ...authority, restore: origin === 'resume' });
    const journal = { ...authority, segment: opened.segment };
    try {
      options.signal?.throwIfAborted();
      const records = origin === 'resume'
        ? await restorePluginRecords(native, journal, options.signal)
        : [];
      const pendingInbox = origin === 'resume' ? await native('pending', journal, options.signal) : {};
      return await attach.call(this, owner, options, origin, journal, opened, records, pendingInbox);
    } catch (error) {
      await native('close', journal).catch(() => {});
      throw error;
    }
  }

  async function attach(owner, options, origin, journal, opened, records, pendingInbox) {
    const restored = new Map();
    const seed = [];
    let turn = 0;
    for (const item of opened.history ?? []) {
      const time = item.createdAt * 1000;
      const emit = (type, data, surface) => seed.push({ type, seq: seed.length, time, data, ...surface });
      emit('turn/start', { turn: ++turn });
      const messages = item.messages ?? [{
        id: item.message, role: 'user', source: { kind: 'user' },
        content: [{ type: 'text', text: item.text }],
      }];
      for (const message of messages) {
        restored.set(message.id, inputText(message));
        emit('user/message', message, append);
      }
      appendTurnEnd(emit, turn, item.run, item);
    }
    const projected = new Map();
    for (const { segment, record, sources } of records) {
      let sequences = projected.get(segment);
      if (!sequences) projected.set(segment, sequences = new Map());
      if (sources?.some(seq => !sequences.has(seq))) continue;
      const seq = seed.length;
      seed.push({
        ...record, seq, ignorable: true,
        ...(sources && { sourceEventSeqs: sources.map(old => sequences.get(old)) }),
      });
      sequences.set(record.seq, seq);
    }
    const inboxBase = seed.length;
    const recoveredAt = Date.now();
    for (const target of ['next-step', 'next-turn']) {
      let inserted, used = 0;
      for (const [start, message] of (pendingInbox[target] ?? []).entries()) {
        const bytes = Buffer.byteLength(JSON.stringify(message));
        if (!inserted || used + 1 + bytes > LIMITS.eventBytes - 256) {
          inserted = [];
          used = 0;
          seed.push({
            type: 'agent/inbox/spliced', time: recoveredAt, seq: seed.length,
            data: { target, start, removedCount: 0, inserted },
          });
        }
        used += bytes + (inserted.length ? 1 : 0);
        inserted.push(message);
      }
    }
    const agent = { id: journal.sessionId, options: options.agentOptions ?? {}, status: 'idle' };
    bindEvents(this.runtime.ctx, agent);
    agent.session = this.runtime.ctx.sessions.prepare(agent.id, seed.length ? { seed } : undefined);
    const base = seed.length > inboxBase ? inboxBase : agent.session.seq;
    let next = agent.session.seq;
    if (base < next) {
      // One transaction keeps the old checkpoint intact if recovery is
      // interrupted. The seed has never been published to plugin observers.
      const events = agent.session.snapshotEvents(base);
      const result = await native('flush', { ...journal, base, events }, options.signal);
      if (result.next !== next) throw new Error('Unexpected DSH inbox checkpoint watermark.');
      options.signal?.throwIfAborted();
    }
    const scope = createScope(this.runtime.ctx, agent);
    // Cordis stops inherited property lookup when it crosses an isolated
    // service label. Inject the supported services in the published scope.
    const scoped = scope.ctx.plugin({
      ...scopeServices,
      inject: [...scopeServices.inject, ...['storage', 'storageDomain', 'llm', 'sessionQuery'].filter(name => scope.ctx.get(name))],
    });
    try {
      await scoped;
      options.signal?.throwIfAborted();
      if (scoped.state !== this.runtime.ctx.fiber.state) {
        throw new Error('The DSH agent scope services are unavailable.');
      }
    } catch (error) {
      await scope.dispose();
      throw error;
    }
    agent.ctx = scoped.ctx;
    const dispatch = agentEvents(agent.ctx, agent);
    const sessions = agent.ctx.sessions;
    const agents = agent.ctx.agents;
    const sessionDetach = sessions.enter(agent.session);
    let flushing = Promise.resolve();
    const flush = async () => {
      if (agent.session.seq - next > 256) throw new Error('DSH accepted event tail exceeds 256 events. Reopen to recover committed history.');
      const tail = agent.session.snapshotEvents(next);
      let batch = [];
      let bytes = 0;
      const commit = async () => {
        const result = await native('flush', { ...journal, base, events: batch });
        if (result.next !== batch.at(-1).seq + 1) throw new Error('Unexpected DSH event watermark.');
        next = result.next;
        batch = [];
        bytes = 0;
      };
      for (const event of tail) {
        const encoded = Buffer.byteLength(JSON.stringify(event)) + 1;
        if (encoded > LIMITS.eventBytes + 1) throw new Error('DSH event exceeds 64 KiB.');
        if (batch.length === 128 || bytes + encoded > 256 * 1024) await commit();
        batch.push(event);
        bytes += encoded;
      }
      if (batch.length) await commit();
    };
    flushers.set(agent.session, () => {
      const current = flushing.then(flush, flush);
      flushing = current;
      return current;
    });
    const barrier = () => sessions.flush(agent.session);
    const proof = message => {
      for (let seq = agent.session.seq - 1; seq >= base; seq--) {
        const event = agent.session.eventAt(seq);
        if (event.type === 'agent/inbox/spliced' && event.data.inserted.includes(message)) {
          return { event: seq, message: message.id, text: inputText(message) };
        }
      }
      throw new Error('DSH input has no accepted inbox event.');
    };
    const commitInputs = async inputs => {
      await barrier();
      if (inputs.some(input => input.event >= next)) {
        throw new Error('DSH input did not reach its native flush barrier.');
      }
    };
    const publication = Promise.withResolvers();
    let detachAgent, detachOwner, detachScope, disposing, work, input;
    let published = false, disposed = false, waking = false;

    const inTurn = async (request, signal, operation) => {
      const current = input;
      const check = () => {
        signal.throwIfAborted();
        if (!current || current !== input || current.cause || current.broken || disposed
            || request.grant !== journal.grant || request.sessionId !== journal.sessionId
            || request.message !== current.message) {
          throw new Error('The DSH request has no usable active turn.');
        }
      };
      check();
      await current.admitted.promise;
      check();
      if (request.run !== current.run) throw new Error('The DSH request names another native run.');
      return nativeWork.run(
        { run: { id: request.run, message: request.message }, signal },
        () => operation(current, check),
      );
    };

    const assemble = (request, signal) => inTurn(request, signal, async (current, check) => {
      if (!Number.isSafeInteger(request.number) || request.number < 1) {
        throw new Error('Invalid native DSH step number.');
      }
      current.step?.dispose();
      current.step = undefined;
      const service = root.get('systemPrompt');
      const registry = agent.ctx.tools;
      const modelSelection = Object.freeze({ provider: 'dolores', model: request.model });
      const toolSet = await registry.resolve({ agent, modelSelection, signal });
      try {
        check();
        const step = toolStep(registry, toolSet, agent);
        const context = { agent, scope: agent, signal, toolSet };
        const assembly = await service.assemble(context);
        check();
        if (JSON.stringify(assembly.tools) !== JSON.stringify([...step.schemas].sort(
          (a, b) => a.name < b.name ? -1 : Number(a.name > b.name)
        ))) unsupported('tool schemas registered directly through systemPrompt');
        const refreshed = service.refreshContext(assembly, context);
        const sections = refreshed.sections.map(section => ({
          name: section.name,
          text: renderPrompt({ ...refreshed, sections: [section] }),
        })).filter(section => section.text.length > 0);
        const contexts = renderContextSections(refreshed);
        contexts.push(...await preStepContexts(dispatch, request.number === 1 ? current.offered : [],
          request.number, turn, modelSelection, signal));
        const entries = [...sections, ...contexts];
        if (entries.length > 64 || entries.some(entry => typeof entry.name !== 'string'
            || !entry.name.trim() || Buffer.byteLength(entry.name) > 128)
            || entries.reduce((bytes, entry) => bytes + Buffer.byteLength(entry.text), 0) > 16 * 1024) {
          throw new Error('DSH prompt contributions exceed the native limits.');
        }
        await barrier();
        check();
        current.step = step;
        return { sections, contexts, tools: assembly.tools, step: step.id };
      } finally {
        if (!current.step) toolSet.dispose();
      }
    });

    const execute = (request, signal) => inTurn(request, signal, async (current, check) => {
      if (current.step?.id !== request.step) throw new Error('The reviewed DSH tool set has expired.');
      try {
        await barrier();
        check();
        const selected = current.step.claim(request.call);
        const result = await agents.withInitiator(agent, () => invokeTool(pipeline, agent, selected, request.call, signal));
        await barrier();
        check();
        return result;
      } catch (error) {
        current.broken = true;
        throw error;
      }
    });

    const teardown = () => disposing ??= (async () => {
      disposed = true;
      runs.delete(journal.segment);
      stop({ kind: 'disposed' }, { keepInbox: !published });
      await publication.promise;
      await work;
      try {
        if (published) await barrier().catch(error => dispatch.emit('agent/error', { agent, turn, step: 0, error }));
        await scope.dispose();
        await detachAgent?.();
      } finally {
        flushers.delete(agent.session);
        sessionDetach();
        await native('close', journal).catch(() => {});
      }
    })();
    const dispose = async () => {
      try { await teardown(); }
      finally { await detachOwner?.(); await detachScope?.(); }
    };
    agent.inbox = new ReactLoopInbox(projection.readerFor(agent.session), agent.session, dispatch);

    const status = value => {
      if (agent.status !== value) {
        agent.status = value;
        dispatch.emit('agent/status', { agent, status: value });
      }
    };

    const stop = (cause, { keepInbox = false } = {}) => {
      if (input && !input.cause) {
        input.cause = cause;
        waking = false;
      }
      if (!keepInbox) {
        waking = false;
        agent.inbox.clear();
      }
    };

    const pending = target => target === 'next-step' ? agent.inbox.nextStep : agent.inbox.nextTurn;
    const removeClaimed = (target, message) => {
      const index = pending(target).indexOf(message);
      if (index >= 0) agent.session.append('agent/inbox/spliced', {
        target, start: index, removedCount: 1, inserted: [],
      });
    };

    async function submitSteering(current) {
      for (const { id } of agent.inbox.nextStep) {
        if (current.cause) break;
        const message = agent.inbox.nextStep.find(item => item.id === id);
        if (!message) continue;
        const payload = proof(message);
        await commitInputs([payload]);
        if (current.cause) break;
        if (!agent.inbox.nextStep.includes(message)) continue;
        try {
          await native('steer', { ...journal, ...payload, into: current.message });
          removeClaimed('next-step', message);
          if (!current.steering.has(id) && !current.settled.has(id)) {
            current.steering.set(id, message);
            dispatch.emit('agent/inbox/claimed', { message, turn });
          }
        } catch (error) {
          agent.inbox.remove(message.id);
          dispatch.emit('agent/error', { agent, turn, step: 0, error });
        }
      }
    }

    async function drive() {
      while (waking && !disposed) {
        waking = false;
        const claimed = agent.inbox.nextStep.map(message => ({ target: 'next-step', message }));
        const followup = agent.inbox.nextTurn[0];
        if (followup) claimed.push({ target: 'next-turn', message: followup });
        if (!claimed.length) break;
        if (claimed.length > 16) throw new Error('A DSH turn can claim at most 16 inbox messages. Edit pending input before retrying.');
        const inputs = claimed.map(({ message }) => proof(message));
        if (inputs.reduce((size, item) => size + Buffer.byteLength(item.text), 2 * (inputs.length - 1)) > 16 * 1024) {
          throw new Error('Pending DSH inputs exceed 16 KiB together. Edit the inbox before retrying.');
        }
        const primary = followup ? inputs.at(-1) : inputs[0];
        const current = {
          message: primary.message, steering: new Map(), settled: new Set(),
          offered: claimed.map(({ message }) => structuredClone(message)),
          admitted: Promise.withResolvers(),
        };
        input = current;
        const ref = { ...journal, message: current.message };
        await commitInputs(inputs);
        if (current.cause || disposed) {
          input = undefined;
          continue;
        }
        if (claimed.some(({ target, message }) => !pending(target).includes(message))) {
          // Re-evaluate edits made while the original claim was flushing.
          input = undefined;
          waking ||= agent.inbox.hasPending;
          continue;
        }
        let receipt;
        try {
          receipt = await native('turn', {
            ...journal, ...primary, ...(inputs.length > 1 && { inputs }),
          });
          turn++;
          agent.session.append('turn/start', { turn });
          for (const [index, { target, message }] of claimed.entries()) {
            restored.set(message.id, inputs[index].text);
            removeClaimed(target, message);
            dispatch.emit('agent/inbox/claimed', { message, turn });
            agent.session.append('user/message', message, append);
          }
          current.run = receipt.run;
        } finally {
          current.admitted.resolve();
        }
        let result;
        let stopped = false;
        let barrierError;
        do {
          if (agent.inbox.nextStep.length && !current.cause) {
            try {
              await submitSteering(current);
            } catch (error) {
              barrierError = error;
              stop({ kind: 'user' });
            }
          }
          const action = current.cause && !stopped ? 'stop' : 'status';
          stopped ||= action === 'stop';
          result = await native(action, { ...ref, steering: current.steering.size > 0 });
          for (const item of result.steering ?? []) {
            const accepted = current.steering.get(item.message);
            if (!accepted || item.state === 'pending' || item.state === 'delivering') continue;
            if (item.state === 'applied') agent.session.append('user/message', accepted, append);
            current.steering.delete(item.message);
            current.settled.add(item.message);
          }
          if (result.active) await wait(25);
        } while (result.active);
        if (!current.cause && agent.inbox.nextStep.length) {
          agent.inbox.splice('next-step', 0, agent.inbox.nextStep.length, []);
          dispatch.emit('agent/error', {
            agent, turn, step: 0, error: new Error('The native turn ended before pending steering was accepted.'),
          });
        }
        appendTurnEnd(agent.session.append.bind(agent.session), turn, receipt.run, result, current.cause);
        if (result.state === 'failed' && typeof result.error === 'string') {
          dispatch.emit('agent/error', { agent, turn, step: 0, error: new Error(result.error) });
        }
        if (barrierError) throw barrierError;
        await barrier();
        current.step?.dispose();
        input = undefined;
        waking ||= !current.cause && agent.inbox.nextTurn.length > 0;
      }
    }

    const wake = () => {
      if (!published || disposed || work || !waking) return;
      status('running');
      work = drive().catch(error => {
        dispatch.emit('agent/error', { agent, turn, step: 0, error });
        waking = false;
      }).finally(() => {
        input?.step?.dispose();
        input = undefined;
        work = undefined;
        status('idle');
        wake();
      });
    };
    agent.send = (message, target, wakeup) => {
      if (disposed) throw new Error('The native DSH agent was disposed.');
      const text = inputText(message);
      if (target !== 'next-turn' && target !== 'next-step') throw new Error('Invalid DSH inbox target.');
      const acceptedTarget = wakeup && input?.cause ? 'next-turn' : target;
      const activeStep = acceptedTarget === 'next-step' && input && !input.cause;
      if (restored.has(message.id)) {
        if (restored.get(message.id) !== text) throw new Error('This DSH message ID already owns different input.');
        return;
      }
      if (agent.session.seq - next >= 256) {
        throw new Error('DSH event tail is full. Flush the session before adding another input.');
      }
      agent.inbox.append(acceptedTarget, message);
      waking ||= wakeup && !activeStep;
      wake();
    };
    agent.followup = message => agent.send(message, 'next-turn', true);
    agent.steer = message => agent.send(message, 'next-step', true);
    agent.inject = message => agent.send(message, 'next-step', false);
    agent.cancel = stop;
    agent.whenIdle = async () => { while (work) await work; };
    agent.runMaintenance = () => unsupported('maintenance');
    Object.defineProperty(agent, 'model', { get: () => unsupported('model selection') });

    try {
      detachScope = this.runtime.ctx.effect(function* () {
        yield scope.rawDispose;
        yield () => teardown();
      });
      detachOwner = owner.effect(() => () => teardown());
      sessions.announce(agent.session);
      const setup = await options.setup?.(agent.ctx, agent);
      options.signal?.throwIfAborted();
      if (disposed) throw new Error('The native DSH owner was disposed during setup.');
      setup?.commit();
      detachAgent = agents.enter(agent);
      await agents.announce(agent, origin, options.signal);
      runs.set(journal.segment, { prompt: assemble, tool: execute });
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
  }

  await root.plugin(NativeFactory);
  root.get('agents').setFactory(root.get('doloresAgentFactory'));
  return { prompt: route('prompt'), tool: route('tool') };
}
