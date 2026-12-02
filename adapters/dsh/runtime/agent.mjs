import { Context, Service } from '@deepseek-ai/cordis';
import { agentEvents } from '@deepseek-ai/dsh-agent';
import { createUserMessage } from '@deepseek-ai/dsh-llm';
import { canonicalHeader, headerEquals, pluginRecordOf } from '@deepseek-ai/dsh-session';
import { createScope } from '@deepseek-ai/dsh-scope';
import { joinContextSections, renderContextSections, renderPrompt } from '@deepseek-ai/dsh-system-prompt';
import { setTimeout as wait } from 'node:timers/promises';
import { randomUUID } from 'node:crypto';
import { isDeepStrictEqual } from 'node:util';
import { LIMITS } from '../contracts.mjs';
import { ReactLoopInbox, inboxProjectionDefinition } from './vendor/inbox.mjs';
import { invokeTool, toolStep } from './tools.mjs';
import { nativeWork } from './authority.mjs';
import { primaryMessages, runPrimaryStream } from './llm.mjs';

const owners = new WeakMap();
const append = { surfaceOp: 'append' };
const RESTORE_RECORDS = 128;
const RESTORE_RECORD_BYTES = 512 * 1024;
const RUNTIME_CONTEXT = 'runtime-context';
const CLEARED_CONTEXT = 'Current runtime context: none. Earlier runtime-context snapshots no longer apply.';
const scopeServices = {
  inject: ['sessions', 'agents', 'sessionProjections', 'systemPrompt', 'tools'],
  apply() {},
};
const unsupported = feature => { throw new Error('Native Dolores does not yet provide DSH ' + feature + '.'); };

function projectRequest(projection, request, emit, resumed = false) {
  const { model, maxTokens, contextWindow, tools, startsSeries } = request;
  const config = { provider: 'dolores', model, ...(maxTokens !== undefined && { maxTokens }) };
  const header = canonicalHeader({ config, tools });
  const context = { provider: config.provider, model, ...(contextWindow !== undefined && { contextWindow }) };
  const reason = projection.header === undefined ? 'initial'
    : resumed ? 'resume' : !headerEquals(projection.header, header) ? 'change'
    : startsSeries ? 'series' : undefined;
  if (reason) emit('request/header', { header, reason, ...(startsSeries && reason !== 'series' && { startsSeries: true }) });
  if (!isDeepStrictEqual(projection.context, context)) emit('request/context', context);
  projection.header = header;
  projection.context = context;
}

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

function runtimeSnapshot(sections, retained) {
  const text = joinContextSections(sections);
  if (!text && retained === undefined) return;
  const value = text || CLEARED_CONTEXT;
  if (value === retained) return;
  return createUserMessage({
    content: [{ type: 'text', text: value }],
    source: sections.length ? { kind: RUNTIME_CONTEXT, form: 'snapshot', sections } : { kind: RUNTIME_CONTEXT },
  });
}

async function preStepContexts(dispatch, offered, runtime, step, turn, modelSelection, signal) {
  const messages = structuredClone(offered);
  const decision = await dispatch.waterfall('agent/pre-step', {
    messages, step, turn, modelSelection, signal,
  }, () => Promise.resolve({ kind: 'enter', messages: runtime ? [...messages, runtime] : messages }));
  signal.throwIfAborted();
  if (decision?.kind === 'reject') return { blocked: 'preStepRejected' };
  if (decision?.kind !== 'enter' || !Array.isArray(decision.messages)
      || (decision.startsRequestSeries !== undefined && decision.startsRequestSeries !== true)) {
    return { blocked: 'preStepTransformation' };
  }
  if (!isDeepStrictEqual(decision.messages.slice(0, offered.length), offered)) {
    return { blocked: 'preStepInputChanged' };
  }
  const additions = decision.messages.slice(offered.length);
  if (runtime && isDeepStrictEqual(additions[0], runtime)) additions.shift();
  if (additions.length > 16) return { blocked: 'preStepLimit' };
  const ids = new Set(offered.map(message => message.id));
  const contexts = [];
  const projected = [];
  for (const message of additions) {
    const kind = message?.source?.kind;
    if (typeof kind !== 'string' || !/^[a-zA-Z0-9_.:/-]{1,96}$/.test(kind)
        || kind === 'user' || kind === RUNTIME_CONTEXT || ids.has(message?.id)) {
      return { blocked: 'preStepInvalidContext' };
    }
    let text;
    try {
      text = inputText(message);
    } catch {
      return { blocked: 'preStepInvalidContext' };
    }
    ids.add(message.id);
    contexts.push({ name: 'agent/pre-step/' + kind, text });
    projected.push({ id: message.id, role: 'user', source: structuredClone(message.source),
      content: message.content.map(part => ({ type: 'text', text: part.text })) });
  }
  return { contexts, projected, startsSeries: decision.startsRequestSeries === true };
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

export async function installNativeFactory(root, native, pipeline, primary) {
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
    const contextIds = new Set();
    let retainedRuntime;
    const seed = [];
    const requestProjection = {};
    let turn = 0;
    for (const item of opened.history ?? []) {
      let time = item.createdAt * 1000;
      const emit = (type, data, surface) => seed.push({ type, seq: seed.length, time, data, ...surface });
      emit('turn/start', { turn: ++turn });
      const messages = item.messages ?? [{
        id: item.message, role: 'user', source: { kind: 'user' },
        content: [{ type: 'text', text: item.text }],
      }];
      const requests = item.requests ?? [];
      let requestIndex = 0;
      for (let position = 0; position <= messages.length; ++position) {
        while (requests[requestIndex]?.position === position) {
          const boundary = requests[requestIndex++];
          time = Math.max(time, boundary.time);
          projectRequest(requestProjection, boundary.request, emit);
        }
        if (position === messages.length) break;
        const message = messages[position];
        const timestamp = Object.hasOwn(item.messageTimes ?? {}, message.id) ? item.messageTimes[message.id] : undefined;
        if (timestamp === undefined) restored.set(message.id, inputText(message));
        else {
          contextIds.add(message.id);
          time = Math.max(time, timestamp);
          if (message.source.kind === RUNTIME_CONTEXT) retainedRuntime = inputText(message);
        }
        emit('user/message', message, append);
      }
      appendTurnEnd(emit, turn, item.run, item);
    }
    let resumedRequest = requestProjection.header !== undefined;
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
    let detachAgent, detachOwner, detachScope, disposing, work, input, maintenance;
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
      if (!Number.isSafeInteger(request.number) || request.number < 1
          || !Number.isSafeInteger(request.stepNumber) || request.stepNumber < 1) {
        throw new Error('Invalid native DSH step number.');
      }
      const steering = request.steeringInputs ?? [];
      if (!Array.isArray(steering) || steering.length > 16) {
        throw new Error('Invalid native DSH steering batch.');
      }
      const service = root.get('systemPrompt');
      const respond = async (prepared, steerMessages) => {
        const { assembly, context, preStep, id } = prepared;
        const refreshed = service.refreshContext(assembly, { ...context, signal });
        const sections = refreshed.sections.map(section => ({
          name: section.name,
          text: renderPrompt({ ...refreshed, sections: [section] }),
        })).filter(section => section.text.length > 0);
        const runtime = renderContextSections(refreshed);
        const contexts = [...runtime, ...preStep.contexts];
        const entries = [...sections, ...contexts];
        if (entries.length > 64 || entries.some(entry => typeof entry.name !== 'string'
            || !entry.name.trim() || Buffer.byteLength(entry.name) > 128)
            || entries.reduce((bytes, entry) => bytes + Buffer.byteLength(entry.text), 0) > 16 * 1024) {
          return { blocked: 'contributionLimit' };
        }
        await barrier();
        check();
        const snapshot = runtimeSnapshot(runtime, retainedRuntime);
        const history = [...(snapshot ? [snapshot] : []), ...(prepared.admitted ? [] : preStep.projected)];
        if (history.some(message => contextIds.has(message.id) || restored.has(message.id)
            || agent.inbox.nextStep.some(input => input.id === message.id)
            || agent.inbox.nextTurn.some(input => input.id === message.id))) {
          return { blocked: 'preStepInvalidContext' };
        }
        const startsSeries = request.afterCompaction === true || (preStep.startsSeries && !prepared.admitted);
        prepared.pending = { number: request.number, history, steerMessages, startsSeries,
          system: sections.map(section => section.text).join('\n\n') };
        return { sections, contexts, tools: assembly.tools, step: id, history, startsSeries };
      };
      if (current.step?.number === request.stepNumber) {
        if (steering.length || request.number <= current.step.requestNumber
            || current.step.context.modelSelection.model !== request.model) {
          throw new Error('A native DSH retry must preserve the admitted step.');
        }
        const result = await respond(current.step, []);
        current.step.requestNumber = request.number;
        return result;
      }
      if (request.stepNumber !== (current.step?.number ?? 0) + 1) {
        throw new Error('Native DSH steps must be proposed in order.');
      }
      const offered = request.number === 1 ? [...current.offered] : [];
      const steerMessages = [];
      for (const { message, event } of steering) {
        if (!Number.isSafeInteger(event) || event < base || event >= next) {
          throw new Error('Native steering requires a committed DSH inbox event.');
        }
        const entry = agent.session.eventAt(event);
        const accepted = entry.type === 'agent/inbox/spliced'
          && entry.data.target === 'next-step'
          && entry.data.inserted.find(item => item.id === message);
        if (!accepted) throw new Error('Native steering does not match the DSH inbox event.');
        offered.push(accepted);
        steerMessages.push(accepted);
      }
      current.step?.dispose();
      current.step = undefined;
      const registry = agent.ctx.tools;
      const modelSelection = Object.freeze({ provider: 'dolores', model: request.model });
      const toolSet = await registry.resolve({ agent, modelSelection, signal });
      try {
        check();
        const step = toolStep(registry, toolSet, agent);
        const context = { agent, scope: agent, modelSelection, toolSet };
        const assembly = await service.assemble({ ...context, signal });
        check();
        if (JSON.stringify(assembly.tools) !== JSON.stringify([...step.schemas].sort(
          (a, b) => a.name < b.name ? -1 : Number(a.name > b.name)
        ))) unsupported('tool schemas registered directly through systemPrompt');
        const runtime = runtimeSnapshot(renderContextSections(assembly), retainedRuntime);
        const preStep = await preStepContexts(dispatch, offered, runtime, request.stepNumber, turn, modelSelection, signal);
        check();
        if (preStep.blocked) return preStep;
        const prepared = { ...step, number: request.stepNumber, requestNumber: request.number, assembly, context, preStep };
        const result = await respond(prepared, steerMessages);
        if (!result.blocked) current.step = prepared;
        return result;
      } finally {
        if (!current.step) toolSet.dispose();
      }
    });

    const admit = (request, signal) => inTurn(request, signal, async (current, check) => {
      const step = current.step;
      if (request.number !== step?.pending?.number) {
        throw new Error('The native DSH request has no pending context admission.');
      }
      const { history, steerMessages, startsSeries, system } = step.pending;
      const route = request.request;
      if (Boolean(route?.startsSeries) !== startsSeries
          || (route && route.model !== step.context.modelSelection.model)) {
        throw new Error('The native DSH route does not match the prepared request series.');
      }
      step.pending = undefined;
      try {
        for (const message of steerMessages) {
          if (current.projectedSteering.has(message.id)) continue;
          agent.session.append('user/message', message, append);
          current.projectedSteering.add(message.id);
        }
        if (route) {
          projectRequest(requestProjection, route, (type, data) => agent.session.append(type, data), resumedRequest);
          resumedRequest = false;
        }
        for (const message of history) {
          agent.session.append('user/message', message, append);
          contextIds.add(message.id);
          if (message.source.kind === RUNTIME_CONTEXT) retainedRuntime = inputText(message);
        }
        await barrier();
        check();
        step.admitted = true;
        step.admittedNumber = request.number;
        step.system = system;
        return true;
      } catch (error) {
        current.broken = true;
        throw error;
      }
    });

    const compactionPolicy = (request, signal) => inTurn(request, signal, async (_current, check) => {
      const { trigger, capacity, protocolPressure, omittedTurns } = request;
      const history = trigger === 'history-omission';
      if (!['pressure', 'context-overflow', 'history-omission'].includes(trigger) || !capacity
          || !Number.isSafeInteger(protocolPressure) || protocolPressure < 0
          || (history ? !Number.isSafeInteger(omittedTurns) || omittedTurns < 1 : omittedTurns != null)) {
        throw new Error('Invalid native DSH compaction proposal.');
      }
      const policy = await dispatch.waterfall('agent/compaction-policy', {
        trigger, capacity: Object.freeze({ ...capacity }), protocolPressure, signal,
        ...(history && { omittedTurns }),
      }, () => Promise.resolve('use-native'));
      check();
      if (policy !== 'use-native' && policy !== 'defer') return null;
      await barrier();
      check();
      return policy;
    });

    const modelStream = (request, signal) => inTurn(request, signal, async (current, check) => {
      const step = current.step;
      if (!primary || request.number !== step?.admittedNumber || step.streamedNumber === request.number) {
        throw new Error('The primary model stream does not name an unused admitted request.');
      }
      step.streamedNumber = request.number;
      const { provider, model } = step.context.modelSelection;
      const call = operation => {
        check();
        return primary({ grant: journal.grant, sessionId: agent.id,
          run: { id: request.run, message: request.message }, id: request.id, operation }, signal);
      };
      const options = {
        provider, model, sessionId: agent.id, signal, tools: step.schemas,
        messages: primaryMessages(agent.session, step.system),
        ...(request.maxTokens !== null && { maxTokens: request.maxTokens }),
      };
      const reply = await nativeWork.run({ ...nativeWork.getStore(), primary: options },
        () => runPrimaryStream(agent.ctx.get('llm'), options, call));
      await barrier();
      check();
      return reply;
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
      await maintenance?.done.promise;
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
      maintenance?.abort.abort(cause);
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
          projectedSteering: new Set(),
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
            if (item.state === 'applied' && !current.projectedSteering.has(item.message)) {
              agent.session.append('user/message', accepted, append);
              current.projectedSteering.add(item.message);
            }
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
      if (!published || disposed || work || maintenance || !waking) return;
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
      if (contextIds.has(message.id)) throw new Error('This DSH message ID already owns request context.');
      if (target !== 'next-turn' && target !== 'next-step') throw new Error('Invalid DSH inbox target.');
      const acceptedTarget = wakeup && (input?.cause || maintenance?.abort.signal.aborted)
        ? 'next-turn' : target;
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
    agent.whenIdle = async () => {
      while (work || maintenance) await (work ?? maintenance.done.promise);
    };
    agent.runMaintenance = task => {
      if (disposed || maintenance || work || agent.status !== 'idle') {
        throw new Error('This DSH agent already has active work or is disposed.');
      }
      if (typeof task !== 'function') throw new TypeError('DSH maintenance needs a callback.');
      const claim = { abort: new AbortController(), done: Promise.withResolvers() };
      maintenance = claim;
      const signal = claim.abort.signal;
      const proof = { ...journal, id: randomUUID() };
      const call = (operation, signal) => native('maintenance', { ...proof, operation }, signal);
      const watch = new AbortController();
      return (async () => {
        let admitted = false;
        let success = false;
        let released = true;
        let watching;
        try {
          admitted = await call({ kind: 'begin' }, signal) === true;
          if (!admitted) throw new Error('Dolores did not admit DSH maintenance.');
          signal.throwIfAborted();
          watching = (async () => {
            try {
              while (!signal.aborted) {
                await wait(100, undefined, { signal: watch.signal });
                if (await call({ kind: 'status' }, watch.signal) !== true) {
                  throw new Error('Dolores ended DSH maintenance.');
                }
              }
            } catch (cause) {
              if (!watch.signal.aborted) claim.abort.abort(cause);
            }
          })();
          const result = await nativeWork.run({ signal, maintenance: proof.id }, () => task(signal));
          signal.throwIfAborted();
          await barrier();
          signal.throwIfAborted();
          success = true;
          return result;
        } finally {
          watch.abort();
          await watching;
          try {
            const result = await call({ kind: 'finish', success, cancelled: signal.aborted });
            released = result?.released === true;
            if (result?.cancelled) claim.abort.abort(new Error('Dolores ended DSH maintenance.'));
          } catch {
            // A canceled begin could have committed before its response.
            // The same claim ID makes cleanup safe without replaying the task.
            released = !admitted && !signal.aborted;
          } finally {
            maintenance = undefined;
            claim.done.resolve();
            if (released && agent.inbox.hasPending) wake();
          }
          if (!released) throw new Error('Dolores could not confirm DSH maintenance settlement. Inspect the saved run before retrying.');
          if (success) signal.throwIfAborted();
        }
      })();
    };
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
      runs.set(journal.segment, { prompt: assemble, admit, compactionPolicy, modelStream, tool: execute });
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
  return { prompt: route('prompt'), admit: route('admit'), compactionPolicy: route('compactionPolicy'),
    modelStream: route('modelStream'), tool: route('tool') };
}
