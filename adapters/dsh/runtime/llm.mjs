import LlmRuntime, { LlmAdapter, LlmError, createSystemMessage, markAgentLoopRequest } from '@deepseek-ai/dsh-llm';
import { randomUUID } from 'node:crypto';
import { setTimeout as wait } from 'node:timers/promises';
import { nativeWork } from './authority.mjs';

const unsupported = message => new LlmError(message, 'NATIVE_MODEL_UNSUPPORTED');

function messages(options, authority) {
  if (options.sessionId !== undefined && options.sessionId !== authority.sessionId) {
    throw unsupported('The DSH model request names another conversation.');
  }
  if (options.toolHistory !== undefined || options.temperature !== undefined
      || options.reasoningEffort !== undefined || options.stop?.length) {
    throw unsupported('Native DSH model jobs support text and an output token allowance.');
  }
  const result = options.system ? [{ role: 'system', content: options.system }] : [];
  for (const message of options.messages) {
    if (!['system', 'user', 'assistant'].includes(message.role)
        || !Array.isArray(message.content)
        || message.content.some(block => block.type !== 'text' || typeof block.text !== 'string')) {
      throw unsupported('Native DSH model jobs require text-only system, user or assistant messages.');
    }
    result.push({ role: message.role, content: message.content.map(block => block.text).join('\n') });
  }
  return result;
}

function usageChunk(usage) {
  if (!Number.isSafeInteger(usage?.inputTokens) || !Number.isSafeInteger(usage?.outputTokens)) return;
  const cached = Number.isSafeInteger(usage.cachedInputTokens)
    && usage.cachedInputTokens >= 0 && usage.cachedInputTokens <= usage.inputTokens
    ? usage.cachedInputTokens : undefined;
  return {
    type: 'usage',
    usage: {
      inputTokens: usage.inputTokens - (cached ?? 0), outputTokens: usage.outputTokens,
      totalTokens: usage.totalTokens ?? undefined, reasoningTokens: usage.reasoningTokens ?? undefined,
      cacheReadTokens: cached,
    },
  };
}

async function* primarySource(call, toPlugin, signal) {
  let text = '';
  while (true) {
    signal.throwIfAborted();
    const page = await call({ kind: 'pull' });
    if (page?.text) {
      if (!text) yield { type: 'block-start', index: 0, blockType: 'text' };
      text += page.text;
      yield { type: 'text-delta', index: 0, text: page.text };
    } else if (page?.finish) {
      if (page.finish.failed) {
        yield { type: 'finish', reason: { kind: 'error',
          failure: { code: 'NATIVE_MODEL_FAILED', message: 'The native model source failed.' } } };
        return;
      }
      if (text) yield { type: 'block-end', index: 0, block: { type: 'text', text } };
      for (const [offset, proposal] of page.finish.calls.entries()) {
        const index = offset + 1;
        const { id, arguments: args } = proposal;
        const name = toPlugin.get(proposal.name) ?? proposal.name;
        yield { type: 'block-start', index, blockType: 'tool-call' };
        yield { type: 'tool-call-delta', index, id, name, argumentsDelta: args };
        yield { type: 'block-end', index, block: { type: 'tool-call', id, name, arguments: args } };
      }
      const usage = usageChunk(page.finish.usage);
      if (usage) yield usage;
      yield { type: 'finish', reason: { kind: page.finish.outputLimit ? 'max-tokens'
        : page.finish.calls.length ? 'tool-calls' : 'stop' } };
      return;
    } else {
      await wait(25, undefined, { signal });
    }
  }
}

const invalidStream = () => new Error('The DSH middleware returned a malformed or unfinished stream.');

export async function runPrimaryStream(llm, request, call) {
  const { signal } = request;
  const scopedTools = request.tools.map(tool => [tool.name, 'dsh_' + tool.name]);
  const toNative = new Map(scopedTools);
  const toPlugin = new Map(scopedTools.map(([name, native]) => [native, name]));
  const source = primarySource(call, toPlugin, signal);
  const stream = llm.ctx.waterfall(llm, 'llm/stream', markAgentLoopRequest(Object.freeze(request)), () => source);
  const blocks = new Map();
  const calls = [];
  let finish;
  let bytes = 0;
  let count = 0;
  try {
    for await (const chunk of stream) {
      signal.throwIfAborted();
      if (finish || !chunk || ++count > 16384) throw invalidStream();
      if (chunk.type === 'finish') {
        finish = chunk.reason?.kind;
        if (!['stop', 'tool-calls', 'max-tokens'].includes(finish)) throw invalidStream();
        continue;
      }
      if (chunk.type === 'usage') continue;
      const { index } = chunk;
      if (!Number.isSafeInteger(index) || index < 0 || index >= 128) throw invalidStream();
      if (chunk.type === 'block-start') {
        if (blocks.has(index) || !['text', 'reasoning', 'tool-call'].includes(chunk.blockType)) throw invalidStream();
        blocks.set(index, { type: chunk.blockType, data: '', ended: false });
        continue;
      }
      const open = blocks.get(index);
      if (!open || open.ended) throw invalidStream();
      if (chunk.type === 'block-end') {
        const { block } = chunk;
        if (block?.type !== open.type) throw invalidStream();
        if (open.type === 'tool-call') {
          if (typeof block.id !== 'string' || typeof block.name !== 'string' || typeof block.arguments !== 'string'
              || (open.id !== undefined && (open.id !== block.id || open.data !== block.arguments
                || (open.name !== undefined && open.name !== block.name)))
              || Buffer.byteLength(block.arguments) > 65536 || calls.length >= 4) throw invalidStream();
          calls.push({ id: block.id, name: toNative.get(block.name) ?? block.name, arguments: block.arguments });
        } else if (open.type === 'text' && block.text !== open.data) {
          throw invalidStream();
        }
        open.ended = true;
        continue;
      }
      const delta = chunk.type === 'tool-call-delta' ? chunk.argumentsDelta : chunk.text;
      if (chunk.type !== open.type + '-delta' || typeof delta !== 'string'
          || (bytes += Buffer.byteLength(delta)) > 384 * 1024) throw invalidStream();
      if (open.type === 'tool-call') {
        if (typeof chunk.id !== 'string' || (open.id !== undefined && open.id !== chunk.id)
            || (chunk.name !== undefined && (typeof chunk.name !== 'string'
              || (open.name !== undefined && open.name !== chunk.name)))) throw invalidStream();
        open.id = chunk.id;
        open.name ??= chunk.name;
      }
      open.data += delta;
      if (open.type === 'text' && delta) await call({ kind: 'text', text: delta });
    }
    if (!finish || [...blocks.values()].some(block => !block.ended)
        || (finish === 'tool-calls') !== (calls.length > 0)) throw invalidStream();
    return { outputLimit: finish === 'max-tokens', calls };
  } finally {
    await source.return();
  }
}

export function primaryMessages(session, system) {
  const messages = [];
  let bytes = 0;
  const nodes = session.surface.nodes;
  for (let index = nodes.length - 1; index >= 0 && messages.length < 128; index--) {
    const event = session.eventAt(nodes[index]);
    const message = event.type === 'user/message' || event.type === 'system/message'
      ? event.data : event.data?.message;
    if (!message?.role) continue;
    bytes += Buffer.byteLength(JSON.stringify(message));
    if (bytes > 128 * 1024) break;
    messages.push(message);
  }
  if (system) messages.push(createSystemMessage(system));
  return Object.freeze(messages.reverse());
}

export async function installNativeLlm(ctx, authority, native) {
  const lifetime = new AbortController();
  const call = (request, signal) => {
    const work = nativeWork.getStore();
    const cancellation = AbortSignal.any([lifetime.signal, signal,
      request.kind !== 'stop' && work?.signal].filter(Boolean));
    return native({ ...authority, request, ...(work?.run && { run: work.run }),
      ...(work?.maintenance && { maintenance: work.maintenance }) }, cancellation);
  };

  class NativeAdapter extends LlmAdapter {
    providerInfo() { return { id: 'dolores', name: 'Dolores' }; }
    async listModels() { return [await call({ kind: 'describe' })]; }
    async resolveModel(_provider, model, signal) {
      const info = await call({ kind: 'describe' }, signal);
      if (info.id !== model) throw unsupported('Choose the model currently selected in Dolores.');
      return info;
    }
    async *stream(options) {
      const work = nativeWork.getStore();
      const signal = AbortSignal.any([lifetime.signal, options.signal, work?.signal].filter(Boolean));
      const text = messages(options, authority);
      const id = randomUUID();
      let content = '';
      try {
        await call({
          kind: 'start', id, model: options.model, maxTokens: options.maxTokens,
          purpose: options.purpose, messages: text, tools: options.tools ?? [],
        }, signal);
        while (true) {
          signal.throwIfAborted();
          const page = await call({ kind: 'poll', id }, signal);
          for (const delta of page.deltas) {
            if (!content) yield { type: 'block-start', index: 0, blockType: 'text' };
            content += delta;
            yield { type: 'text-delta', index: 0, text: delta };
          }
          for (const call of page.calls ?? []) {
            if (typeof call?.id !== 'string' || typeof call?.name !== 'string'
                || typeof call?.arguments !== 'string') {
              throw unsupported('Native DSH returned an invalid completed tool call.');
            }
            yield {
              type: 'block-start', index: 1, blockType: 'tool-call',
            };
            yield {
              type: 'block-end', index: 1,
              block: { type: 'tool-call', id: call.id, name: call.name, arguments: call.arguments },
            };
          }
          if (page.outcome) {
            if (content) yield { type: 'block-end', index: 0, block: { type: 'text', text: content } };
            if (page.outcome.error) {
              throw new LlmError(page.outcome.error, page.outcome.cancelled ? 'ABORTED' : 'NATIVE_MODEL_FAILED');
            }
            const chunk = usageChunk(page.outcome.usage);
            if (chunk) yield chunk;
            yield { type: 'finish', reason: { kind: page.outcome.outputLimit ? 'max-tokens' : 'stop' } };
            return;
          }
          await wait(25, undefined, { signal });
        }
      } finally {
        await call({ kind: 'stop', id }).catch(() => {});
      }
    }
  }

  class NativeLlm extends LlmRuntime {
    constructor(owner) {
      super(owner);
      super.registerAdapter(['dolores'], new NativeAdapter());
      owner.effect(() => () => lifetime.abort());
    }
    registerAdapter() { throw unsupported('Dolores owns the model provider route.'); }
    stream(options) {
      const primary = nativeWork.getStore()?.primary;
      if (primary && options.signal === primary.signal && options.sessionId === primary.sessionId
          && options.purpose === undefined) {
        throw unsupported('A DSH middleware cannot redispatch the pinned native request with different input.');
      }
      messages(options, authority);
      return super.stream(options);
    }
  }
  await ctx.plugin(NativeLlm);
}
