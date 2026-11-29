import LlmRuntime, { LlmAdapter, LlmError } from '@deepseek-ai/dsh-llm';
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

export async function installNativeLlm(ctx, authority, native) {
  const lifetime = new AbortController();
  const call = (request, signal = lifetime.signal) => {
    const work = nativeWork.getStore();
    return native({ ...authority, request, ...(work && { run: work.run }) }, signal);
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
      messages(options, authority);
      return super.stream(options);
    }
  }
  await ctx.plugin(NativeLlm);
}
