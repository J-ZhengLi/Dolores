import Tools, { projectToolSchema } from '@deepseek-ai/dsh-tools';
import { executeToolBatch, ToolExecutionPipeline } from '@deepseek-ai/dsh-tools/pipeline';
import { randomUUID } from 'node:crypto';

export class InstallationTools extends Tools {
  constructor(ctx) {
    super(ctx);
    super.setExecutor({
      describe: definitions => ({
        schemas: definitions.map(definition => projectToolSchema(definition, false)),
      }),
      execute: () => this.execute(),
    });
  }

  setExecutor() {
    throw new Error('Dolores owns the DSH tool executor.');
  }

  async execute() {
    throw new Error('DSH tool execution requires a Dolores model call and native approval.');
  }
}

export async function installToolPipeline(root) {
  let pipeline;
  await root.plugin({
    inject: ['tools'],
    apply(ctx) { pipeline = new ToolExecutionPipeline(ctx); },
  });
  return pipeline;
}

export const toolStep = (registry, toolSet, agent) => {
  const id = randomUUID();
  const calls = new Set();
  const definitions = toolSet.view(agent);
  const schemas = [...definitions.values()].map(definition => projectToolSchema(definition, true));
  const byName = new Map(schemas.map(schema => [schema.name, JSON.stringify(schema)]));
  return {
    id, schemas, dispose: () => toolSet.dispose(),
    claim(call) {
      const definition = registry.executable(call.name, agent, toolSet);
      if (calls.has(call.id) || !definitions.has(call.name)
          || definition !== definitions.get(call.name)
          || JSON.stringify(projectToolSchema(definition, false)) !== byName.get(call.name)) {
        throw new Error('The approved DSH tool is stale or already dispatched.');
      }
      calls.add(call.id);
      return toolSet;
    },
  };
};

export async function invokeTool(pipeline, agent, toolSet, call, signal) {
  const result = await executeToolBatch({
    agent, toolSet, signal, maxParallelToolCalls: 1,
    calls: [{ type: 'tool-call', ...call }],
  }, pipeline, () => 1);
  const settled = result.results[0];
  if (settled?.callId !== call.id || result.results.length !== 1) {
    throw new Error('DSH tool outcome could not be matched to its native call.');
  }
  if (result.concluded || result.additionalContexts.length
      || settled.result.content.some(block => block.type !== 'text')) {
    return { ok: false, text: 'DSH tool returned unsupported context, completion control or non-text content. Inspect its saved effects.' };
  }
  const text = settled.result.content.map(block => block.text).join('\n');
  if (Buffer.byteLength(text) > 64 * 1024) {
    return { ok: false, text: 'DSH tool output exceeds 64 KiB. Inspect its saved effects.' };
  }
  return { ok: !settled.result.isError, text };
}
