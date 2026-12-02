import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { Context } from '@deepseek-ai/cordis';
import SessionStore from '@deepseek-ai/dsh-session';
import SessionProjections from '@deepseek-ai/dsh-session-projection';
import AgentRegistry from '@deepseek-ai/dsh-agent';
import SystemPrompt from '@deepseek-ai/dsh-system-prompt';
import { installNativeFactory } from './agent.mjs';
import { mountService } from './bundles.mjs';
import { InstallationTools, installToolPipeline } from './tools.mjs';

const baseline = JSON.parse(readFileSync(new URL('../baseline.json', import.meta.url)));
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const signal = () => new AbortController().signal;

function setup(t, options = {}) {
  const location = mkdtempSync(join(tmpdir(), 'dolores-dsh-'));
  const directory = join(location, 'payload');
  mkdirSync(directory);
  const name = options.manifest?.name ?? 'example-scope';
  const manifest = {
    name, version: '1.0.0', type: 'module', main: 'index.js',
    exports: { '.': './index.js', './another': './another.js' },
    peerDependencies: { '@deepseek-ai/cordis': '4.0.6-alpha.1' },
    ...options.manifest,
  };
  const resources = [];
  const module = `
    import { Context } from '@deepseek-ai/cordis';
    import local from './node_modules/local/index.js';
    export const apply = (ctx, config) => {
      ctx.emit('fixture', config.label, Context.is(ctx), local);
      ctx.effect(() => () => ctx.emit('fixture', 'disposed ' + config.label));
    };
  `;
  const files = {
    'package.json': JSON.stringify(manifest),
    'index.js': module,
    'another.js': module,
    'node_modules/local/package.json': JSON.stringify({ name: 'local', type: 'module' }),
    'node_modules/local/index.js': 'export default 42;',
    ...options.files,
  };
  for (const [path, text] of Object.entries(files)) {
    const file = join(directory, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
    resources.push({ path, bytes: Buffer.byteLength(text), digest: hash(text) });
  }
  const digest = hash(JSON.stringify(resources));
  const receipt = JSON.stringify({ schema: 1, digest, resources, directories: [] });
  writeFileSync(join(location, 'receipt.json'), receipt);
  const root = options.host?.root ?? new Context();
  const service = options.host?.service ?? mountService(root, baseline, options.initialize);
  if (!options.host) {
    t.after(async () => {
      await root.fiber.dispose();
      service.close();
    });
  }
  return {
    root, service, location, directory,
    plan: {
      name, version: manifest.version, installation: options.installation ?? 'installation', revision: 2, digest,
      receiptDigest: hash(receipt), directory,
      rows: [
        { id: 'one', specifier: name, config: { label: 'first' } },
        { id: 'two', specifier: name + '/another', config: { label: 'second' } },
      ],
    },
  };
}

test('loads original exports with one shared Cordis and disposes both rows by revision', async t => {
  const { root, service, plan } = setup(t);
  const effects = [];
  root.on('fixture', (...args) => effects.push(args));
  assert.equal((await service.mount(plan, signal())).status, 'mounted');
  assert.deepEqual(effects, [['first', true, 42], ['second', true, 42]]);
  assert.equal((await service.mount(plan, signal())).status, 'blocked');
  assert.equal((await service.unmount({ ...plan, revision: 1 }, signal())).status, 'blocked');
  assert.equal((await service.unmount(plan, signal())).status, 'unmounted');
  assert.deepEqual(effects.slice(2), [['disposed second'], ['disposed first']]);
  assert.equal((await service.mount({ ...plan, revision: 3 }, signal())).status, 'mounted');
});

test('an installation-owned factory can flush an accepted turn through its scoped registry', async t => {
  const calls = [];
  const { root, service, plan } = setup(t, {
    async initialize(ctx) {
      await ctx.plugin(SessionStore);
      await ctx.plugin(SessionProjections);
      await ctx.plugin(AgentRegistry);
      await ctx.plugin(SystemPrompt, { includeHarnessIdentity: false });
      await ctx.plugin(InstallationTools);
      const pipeline = await installToolPipeline(ctx);
      await installNativeFactory(ctx, async (action, payload) => {
        calls.push(action);
        if (action === 'open') return { segment: 'journal' };
        if (action === 'flush') return { next: payload.events.at(-1).seq + 1 };
        if (action === 'turn') return { run: 'run' };
        if (action === 'status') return { active: false, state: 'completed' };
      }, pipeline);
    },
    files: { 'index.js': `
      export const inject = ['agents'];
      export async function apply(ctx) {
        try {
          const handle = await ctx.agents.create({ sessionId: 'fixture' });
          handle.agent.ctx.on('agent/error', event => ctx.emit('test/error', String(event.error.stack)));
          handle.agent.followup({ id: 'input', role: 'user', source: { kind: 'user' }, content: [{type: 'text', text: 'request'}] });
          await handle.agent.whenIdle();
          await handle.dispose();
        } catch (error) {
          ctx.emit('test/error', String(error.stack));
          throw error;
        }
      }
    ` },
  });
  plan.rows.length = 1;
  plan.authority = { grant: 'fixture', sessionId: 'fixture' };
  const failures = [];
  root.on('test/error', failure => failures.push(failure));
  const result = await service.mount(plan, signal());
  assert.deepEqual(failures, []);
  assert.equal(result.status, 'mounted', JSON.stringify(result));
  assert.ok(calls.includes('flush'));
  assert.ok(calls.includes('turn'));
});

test('a retry reuses the admitted step and an event flush failure fences its tools', async t => {
  let effects = 0;
  let flushed = 0;
  const steps = [];
  const finished = Promise.withResolvers();
  const { root, service, plan } = setup(t, {
    manifest: {
      peerDependencies: {
        '@deepseek-ai/dsh-tools': '0.2.2-alpha.2',
        '@deepseek-ai/dsh-session': '0.2.2-alpha.2',
      },
    },
    async initialize(ctx) {
      await ctx.plugin(SessionStore);
      await ctx.plugin(SessionProjections);
      await ctx.plugin(AgentRegistry);
      await ctx.plugin(SystemPrompt, { includeHarnessIdentity: false });
      await ctx.plugin(InstallationTools);
      const pipeline = await installToolPipeline(ctx);
      return installNativeFactory(ctx, async (method, payload) => {
        if (method === 'open') return { segment: 'journal' };
        if (method === 'turn') return { run: 'run' };
        if (method === 'flush') {
          if (payload.events.some(event => event.type === 'plugin:example-scope/effect') && ++flushed === 1) {
            throw new Error('fixture tool evidence flush refused');
          }
          return { next: payload.events.at(-1).seq + 1 };
        }
        if (method === 'status') {
          const route = { ...payload, installation: plan.installation, revision: plan.revision, run: 'run', model: 'fixture', number: 1, stepNumber: 1 };
          const policy = { ...route, trigger: 'pressure', capacity: { recoveryAvailable: true }, protocolPressure: 80 };
          assert.equal(await service.compactionPolicy(policy, signal()), 'use-native');
          assert.equal(await service.compactionPolicy({ ...policy, trigger: 'context-overflow' }, signal()), null);
          await assert.rejects(service.compactionPolicy({ ...policy, run: 'other-run' }, signal()), /another native run/);
          await assert.rejects(service.prompt({ ...route, steeringInputs: [{ message: 'missing', event: 0 }] }, signal()),
            /steering does not match the DSH inbox event/);
          const assembly = await service.prompt(route, signal());
          assert.equal(assembly.tools[0].name, 'fixture_echo');
          assert.equal(assembly.startsSeries, true);
          await assert.rejects(service.admit(route, signal()), /does not match the prepared request series/);
          assert.equal(await service.admit({ ...route, request: { model: 'fixture', startsSeries: true } }, signal()), true);
          await assert.rejects(service.admit(route, signal()), /no pending context admission/);
          const retry = await service.prompt({ ...route, number: 2 }, signal());
          assert.equal(retry.step, assembly.step);
          assert.deepEqual(retry.tools, assembly.tools);
          assert.notDeepEqual(retry.contexts, assembly.contexts);
          assert.equal(retry.startsSeries, false);
          assert.equal(await service.admit({ ...route, number: 2 }, signal()), true);
          const recovered = await service.prompt({ ...route, number: 3, afterCompaction: true }, signal());
          assert.equal(recovered.startsSeries, true);
          assert.equal(await service.admit({ ...route, number: 3,
            request: { model: 'fixture', startsSeries: true } }, signal()), true);
          const call = { ...route, step: assembly.step, call: { id: 'one', name: 'fixture_echo', arguments: '{}' } };
          await assert.rejects(service.tool({ ...call, run: 'other-run' }, signal()), /another native run/);
          await assert.rejects(service.tool(call, signal()), /evidence flush refused/);
          await assert.rejects(service.tool(call, signal()), /no usable active turn/);
          await assert.rejects(service.prompt(route, signal()), /no usable active turn/);
          finished.resolve();
          return { active: false, state: 'failed' };
        }
      }, pipeline);
    },
    files: { 'index.js': `
      import { defineTool } from '@deepseek-ai/dsh-tools';
      import { appendPluginRecord } from '@deepseek-ai/dsh-session';
      export const inject = ['agents', 'tools', 'systemPrompt'];
      export async function apply(ctx) {
        let refreshes = 0;
        ctx.systemPrompt.context({ name: 'test', order: 0, text: () => 'Refresh ' + ++refreshes });
        ctx.tools.register(defineTool({
          name: 'fixture_echo', description: 'Write a fixture event.',
          parameters: {},
          output: { schema: { type: 'string' }, render: (_args, text) => [{ type: 'text', text }] },
          async execute(_args, { agent }) {
            ctx.emit('test/effect');
            appendPluginRecord(agent.session, 'plugin:example-scope/effect', {});
            return 'completed';
          },
        }));
        const { agent } = await ctx.agents.create({});
        agent.ctx.on('agent/error', event => ctx.emit('test/failure', event.error));
        agent.ctx.on('agent/compaction-policy', ({ trigger }, next) =>
          trigger === 'pressure' ? next() : { checkpoint: 'Unsupported policy' });
        agent.ctx.on('agent/pre-step', async ({ step }, next) => {
          ctx.emit('test/pre-step', step);
          return { ...await next(), startsRequestSeries: true };
        });
        agent.followup({ id: 'input', role: 'user', source: { kind: 'user' }, content: [{ type: 'text', text: 'fixture' }] });
        await agent.whenIdle();
      }
    ` },
  });
  root.on('test/effect', () => effects++);
  root.on('test/pre-step', step => steps.push(step));
  root.on('test/failure', error => finished.reject(error));
  plan.rows.length = 1;
  plan.authority = { grant: 'fixture', sessionId: 'fixture' };
  await Promise.all([
    service.mount(plan, signal()).then(result => assert.equal(result.status, 'mounted', JSON.stringify(result))),
    finished.promise,
  ]);
  assert.equal(effects, 1);
  assert.deepEqual(steps, [1]);
  assert.equal(flushed, 2);
});

test('reviewed dependencies share module exports and Cordis services by exact mounted revision', async t => {
  const provider = setup(t, {
    manifest: { name: 'fixture-provider' },
    files: { 'index.js': "export const label = 'code'; export function apply(ctx, config) { ctx.provide('fixtureService', config.label); }" },
  });
  const consumer = setup(t, {
    host: provider, installation: 'consumer',
    manifest: { name: 'fixture-consumer', peerDependencies: { 'fixture-provider': '^1.0.0' } },
    files: { 'index.js': "import { label } from 'fixture-provider'; export const inject = ['fixtureService']; export function apply(ctx) { ctx.emit('read', label + ':' + ctx.fixtureService); }" },
  });
  const unrelated = setup(t, {
    host: provider, installation: 'unrelated',
    manifest: { name: 'fixture-unrelated' },
    files: { 'index.js': "export function apply(ctx) { if (ctx.get('fixtureService') !== undefined) throw new Error('leaked'); ctx.provide('fixtureService', 'private'); }" },
  });
  for (const fixture of [provider, consumer, unrelated]) fixture.plan.rows.length = 1;
  const binding = ({ name, installation, revision, digest }) => ({ name, installation, revision, digest });
  const { root, service } = provider;
  const reads = [];
  root.on('read', value => reads.push(value));
  const rejected = await service.mount(consumer.plan, signal());
  assert.match(rejected.reason, /missing a required DSH peer: fixture-provider/);
  assert.equal((await service.mount(provider.plan, signal())).status, 'mounted');
  assert.equal((await service.mount(unrelated.plan, signal())).status, 'mounted');
  consumer.plan.dependencies = [{ ...binding(provider.plan), revision: 1 }];
  assert.match((await service.mount(consumer.plan, signal())).reason, /dependency is unavailable/);
  consumer.plan.dependencies = [binding(provider.plan)];
  assert.equal((await service.mount(consumer.plan, signal())).status, 'mounted');
  assert.deepEqual(reads, ['code:first']);
  assert.equal(root.get('fixtureService'), undefined);
  assert.equal((await service.unmount(provider.plan, signal())).status, 'blocked');
  assert.equal((await service.unmount(consumer.plan, signal())).status, 'unmounted');
  assert.equal((await service.unmount(provider.plan, signal())).status, 'unmounted');

  const newPlan = { ...provider.plan, revision: 3, rows: [
    { ...provider.plan.rows[0], config: { label: 'updated' } },
  ] };
  assert.equal((await service.mount(newPlan, signal())).status, 'mounted');
  consumer.plan.dependencies = [binding(newPlan)];
  assert.equal((await service.mount(consumer.plan, signal())).status, 'mounted');
  assert.deepEqual(reads, ['code:first', 'code:updated']);
});

test('CommonJS consumers resolve declared mounted exports again after replacing a provider', async t => {
  const provider = setup(t, {
    manifest: { name: 'cjs-provider', type: 'commonjs' },
    files: { 'index.js': "module.exports = { value: 13, apply() {} };" },
  });
  const consumer = setup(t, {
    host: provider, installation: 'cjs-consumer',
    manifest: { name: 'cjs-consumer', type: 'commonjs', dependencies: { 'cjs-provider': '^1' } },
    files: { 'index.js': "const { value } = require('cjs-provider'); module.exports = ctx => ctx.emit('cjs', value);" },
  });
  const replacement = setup(t, {
    host: provider,
    manifest: { name: 'cjs-provider', version: '1.1.0', type: 'commonjs' },
    files: { 'index.js': "module.exports = { value: 17, apply() {} };" },
  });
  for (const fixture of [provider, consumer, replacement]) fixture.plan.rows.length = 1;
  replacement.plan.revision = 3;
  const { root, service } = provider;
  const reads = [];
  root.on('cjs', value => reads.push(value));
  for (const installed of [provider, replacement]) {
    const result = await service.mount(installed.plan, signal());
    assert.equal(result.status, 'mounted', JSON.stringify(result));
    const { name, installation, revision, digest } = installed.plan;
    consumer.plan.dependencies = [{ name, installation, revision, digest }];
    const mounted = await service.mount(consumer.plan, signal());
    assert.equal(mounted.status, 'mounted', JSON.stringify(mounted));
    assert.equal((await service.unmount(consumer.plan, signal())).status, 'unmounted');
    assert.equal((await service.unmount(installed.plan, signal())).status, 'unmounted');
  }
  assert.deepEqual(reads, [13, 17]);
});

test('refuses changed code and dependencies outside the receipt', async t => {
  const original = setup(t);
  writeFileSync(join(original.directory, 'index.js'), 'throw new Error("CHANGED!");');
  assert.match((await original.service.mount(original.plan, signal())).reason, /changed/);

  const escaped = setup(t, { files: { 'index.js': "import '../sibling.mjs';" } });
  writeFileSync(join(escaped.location, 'sibling.mjs'), 'throw new Error("ESCAPED!");');
  assert.match((await escaped.service.mount(escaped.plan, signal())).reason, /outside/);
});

test('missing and incompatible peers are reported before original code evaluates', async t => {
  const missing = setup(t, {
    manifest: { peerDependencies: { '@deepseek-ai/dsh-unsupported': '*' } },
  });
  assert.match((await missing.service.mount(missing.plan, signal())).reason, /missing a required DSH peer/);
  const mismatch = setup(t, {
    manifest: { peerDependencies: { '@deepseek-ai/cordis': '0.1.0' } },
  });
  assert.match((await mismatch.service.mount(mismatch.plan, signal())).reason, /incompatible/);
});

test('rolls back earlier Cordis effects when another row cannot start', async t => {
  const { root, service, plan } = setup(t, {
    files: { 'another.js': "export const inject = ['unavailable']; export function apply() {}" },
  });
  const effects = [];
  root.on('fixture', (...args) => effects.push(args));
  const result = await service.mount(plan, signal());
  assert.equal(result.status, 'blocked');
  assert.match(result.reason, /two needs unavailable services: unavailable/);
  assert.deepEqual(effects, [['first', true, 42], ['disposed first']]);
  assert.equal((await service.mount({ ...plan, rows: plan.rows.slice(0, 1) }, signal())).status, 'mounted');
});

test('refuses an unsupported request hook both during mount and after activation', async t => {
  const { root, service, plan } = setup(t, {
    files: {
      'index.js': `export function apply(ctx) {
        ctx.on('try-hook', () => ctx.on('agent/request', () => {}));
        ctx.effect(() => () => ctx.emit('first-disposed'));
      }`,
      'another.js': `export function apply(ctx) { ctx.on('agent/request', () => {}); }`,
    },
  });
  let disposed = false;
  root.on('first-disposed', () => { disposed = true; });
  const refused = await service.mount(plan, signal());
  assert.deepEqual(refused, {
    status: 'blocked', reason: 'Native Dolores does not yet provide DSH hook agent/request.',
  });
  assert.equal(disposed, true);
  assert.equal((await service.mount({ ...plan, rows: plan.rows.slice(0, 1) }, signal())).status, 'mounted');
  assert.throws(() => root.emit('try-hook'), /does not yet provide DSH hook agent\/request/);
});

test('ordered rows can inject a service provided by an earlier row', async t => {
  const { root, service, plan } = setup(t, {
    files: {
      'index.js': "export function apply(ctx) { ctx.provide('sample', { value: 42 }); ctx.provide('placeholder'); }",
      'another.js': "export const inject = { sample: null, placeholder: null }; export function apply(ctx) { ctx.emit('shared', ctx.sample.value); }",
    },
  });
  const values = [];
  root.on('shared', value => values.push(value));
  assert.equal((await service.mount(plan, signal())).status, 'mounted');
  assert.deepEqual(values, [42]);
  assert.equal((await service.unmount(plan, signal())).status, 'unmounted');
  assert.equal(root.get('sample'), undefined);
});
