import { createHash, randomUUID } from 'node:crypto';
import { closeSync, fstatSync, openSync, readSync, realpathSync } from 'node:fs';
import { createRequire, isBuiltin, registerHooks } from 'node:module';
import { dirname, isAbsolute, join, relative, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Context } from '@deepseek-ai/cordis';
import semver from 'semver';
import { bindAgentOwner } from './agent.mjs';

class Refusal extends Error {}
const refuse = message => { throw new Refusal(message); };
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const digest = /^[0-9a-f]{64}$/;
const mountScope = Symbol('DSH installation');
const installationServices = new Set([
  'sessions', 'sessionProjections', 'agents', 'doloresAgentFactory', 'systemPrompt', 'tools',
  'storage', 'storageDomain', 'storage.backend.dolores',
  'llm', 'sessionQuery',
  'connection', 'credentials', 'typertGateway', 'sessionController', 'workspaceController',
]);
const unsupportedAgentHooks = new Set([
  'agent/request', 'agent/request-error',
  'agent/assistant-stream', 'agent/turn-stopping',
]);
const own = (root, path) => {
  const reference = relative(root, path);
  return reference !== '..' && !reference.startsWith('..' + sep) && !isAbsolute(reference);
};
const packageName = specifier => specifier.split('/').slice(0, specifier.startsWith('@') ? 2 : 1).join('/');

function readBounded(path, limit) {
  const file = openSync(path, 'r');
  try {
    const metadata = fstatSync(file);
    if (!metadata.isFile() || metadata.size > limit) {
      refuse('A DSH resource changed type or exceeds its recorded byte limit.');
    }
    const bytes = Buffer.allocUnsafe(metadata.size + 1);
    let filled = 0;
    while (filled < bytes.length) {
      const count = readSync(file, bytes, filled, bytes.length - filled, null);
      if (count === 0) break;
      filled += count;
    }
    if (filled !== metadata.size) refuse('A DSH resource changed during review.');
    return bytes.subarray(0, filled);
  } finally {
    closeSync(file);
  }
}

function verified(source, path) {
  const rel = relativeResource(source, path);
  const entry = source.resources.get(rel);
  if (!entry || !own(source.directory, realpathSync.native(path))) {
    refuse('A DSH module is outside the verified bundle resources.');
  }
  const bytes = readBounded(path, entry.bytes);
  if (bytes.length !== entry.bytes || sha256(bytes) !== entry.digest) {
    refuse('An installed DSH resource changed. Reinstall the reviewed bundle.');
  }
  return bytes;
}

function relativeResource(source, path) {
  return relative(source.directory, path).split(sep).join('/');
}

function legacyEntry(source) {
  const main = source.manifest.main ?? 'index.js';
  const root = join(source.directory, main);
  const candidates = [root, root + '.js', root + '.json', root + '.node',
    join(root, 'index.js'), join(root, 'index.json'), join(source.directory, 'index.js')];
  const selected = candidates.find(path => source.resources.has(relativeResource(source, path)));
  if (!selected) refuse('The DSH package is missing its built entrypoint.');
  return pathToFileURL(selected).href;
}

function sourceFrom(plan, baseline) {
  if (typeof plan.installation !== 'string' || !plan.installation
      || !Number.isSafeInteger(plan.revision) || plan.revision < 1
      || typeof plan.directory !== 'string' || !isAbsolute(plan.directory)
      || !digest.test(plan.digest) || !digest.test(plan.receiptDigest)
      || !Array.isArray(plan.rows) || plan.rows.length === 0 || plan.rows.length > 32) {
    refuse('Invalid DSH installation mount plan.');
  }
  const directory = realpathSync.native(plan.directory);
  const receipt = join(dirname(directory), 'receipt.json');
  const bytes = readBounded(receipt, 2 * 1024 * 1024);
  if (sha256(bytes) !== plan.receiptDigest) refuse('DSH receipt changed after review.');
  const parsed = JSON.parse(bytes);
  if (parsed.schema !== 1 || parsed.digest !== plan.digest || parsed.resources.length > 4096) {
    refuse('DSH receipt identity differs from the reviewed mount.');
  }
  const source = { directory, resources: new Map(parsed.resources.map(entry => [entry.path, entry])) };
  const manifestPath = join(directory, 'package.json');
  const manifest = JSON.parse(verified(source, manifestPath));
  if (manifest.name !== plan.name || manifest.version !== plan.version) {
    refuse('DSH package identity differs from its reviewed mount.');
  }
  source.manifest = manifest;
  source.anchor = pathToFileURL(manifestPath).href;
  const engine = manifest.engines?.dsh;
  if (engine !== undefined && !semver.satisfies(baseline.dshSource.version, engine)) {
    refuse('The package requires a different DSH engine version.');
  }
  return source;
}

function bindDependencies(plan, source, mounts, shared) {
  const bindings = new Map();
  const peers = source.manifest.peerDependencies ?? {};
  for (const dependency of plan.dependencies ?? []) {
    const { name, installation, revision, digest } = dependency;
    const requirements = ['dependencies', 'optionalDependencies', 'peerDependencies']
      .flatMap(kind => Object.hasOwn(source.manifest[kind] ?? {}, name) ? [source.manifest[kind][name]] : []);
    const provider = mounts.get(installation);
    if (!requirements.length || bindings.has(name) || (shared.has(name) && Object.hasOwn(peers, name))
        || provider?.state !== 'mounted' || provider.revision !== revision
        || provider.digest !== digest || provider.source.manifest.name !== name) {
      refuse('A reviewed DSH dependency is unavailable: ' + name + '. Start its services in this chat.');
    }
    if (requirements.some(range => range !== '*' && !semver.satisfies(provider.source.manifest.version, range))) {
      refuse('The started DSH dependency has an incompatible version: ' + name + '.');
    }
    bindings.set(name, provider);
  }
  for (const [name, range] of Object.entries(peers)) {
    const local = join(source.directory, 'node_modules', name, 'package.json');
    let version = shared.get(name) ?? bindings.get(name)?.source.manifest.version;
    if (!version && source.resources.has(relativeResource(source, local))) {
      version = JSON.parse(verified(source, local)).version;
    }
    if (!version && source.manifest.peerDependenciesMeta?.[name]?.optional !== true) {
      refuse('The runtime is missing a required DSH peer: ' + name + '. Start any reviewed provider in this chat first.');
    }
    if (version && range !== '*' && !semver.satisfies(version, range)) {
      refuse('A DSH peer has an incompatible version: ' + name);
    }
  }
  return bindings;
}

function installationContext(root, owned, hostLabels) {
  const imported = new Map();
  const labels = new Proxy(Object.create(null), {
    get(_target, name) {
      if (typeof name !== 'string') return undefined;
      if (installationServices.has(name)) {
        if (!owned.labels.has(name)) owned.labels.set(name, Symbol(name));
        return owned.labels.get(name);
      }
      if (hostLabels.has(name)) return hostLabels.get(name);
      if (imported.has(name)) return imported.get(name);
      // Only labels owned by a direct dependency are visible. A label pinned
      // while that dependency was live stays pinned through Cordis teardown.
      const candidates = Array.from(owned.source.dependencies.values())
        .filter(provider => provider.state === 'mounted')
        .map(provider => provider.labels.get(name))
        .filter(label => label && root.reflect.store[label]);
      if (candidates.length > 1) refuse('More than one DSH dependency provides service ' + name + '.');
      if (candidates.length === 1 && !root.reflect.store[owned.labels.get(name)]) {
        imported.set(name, candidates[0]);
        return candidates[0];
      }
      if (!owned.labels.has(name)) owned.labels.set(name, Symbol(name));
      return owned.labels.get(name);
    },
  });
  const dependencies = new Set(owned.source.dependencies.values());
  return root.extend({
    [Context.isolate]: labels,
    [mountScope]: owned,
    [Context.filter](receiver) {
      const other = receiver[mountScope];
      return !other || other === owned || dependencies.has(other)
        || [...other.source.dependencies.values()].includes(owned);
    },
  });
}

export function mountService(root, baseline, initialize = async () => {}, finishMount = async () => {}) {
  const shared = new Map(baseline.corePackages.map(entry => [entry.name, entry.version]));
  const mounts = new Map();
  const origins = new Map();
  const importing = new Map();
  const hostLabels = new Map(Object.entries(root[Context.isolate]));
  const unguard = root.on('internal/listener', function (name) {
    const owned = this[mountScope];
    if (!owned || !unsupportedAgentHooks.has(name)) return;
    // The exclusive channel package registers this observation for its
    // standalone bridge. The connector never emits DSH assistant frames.
    if (owned.externalChannel && name === 'agent/assistant-stream') return;
    const message = 'Native Dolores does not yet provide DSH hook ' + name + '.';
    if (owned.state === 'mounting') owned.unavailableHook ??= message;
    refuse(message);
  }, { prepend: true });
  const requireFromHost = createRequire(import.meta.url);
  const cjs = requireFromHost.cache;
  const sourceOf = url => {
    if (!url?.startsWith('file:')) return;
    const path = fileURLToPath(url);
    for (const [directory, mounted] of origins) {
      if (!own(directory, path)) continue;
      const generation = new URL(url).searchParams.get('dshMount');
      if (!mounted || (generation !== null && generation !== mounted.source.generation)) {
        refuse('This DSH module belongs to a stopped installation revision.');
      }
      return mounted.source;
    }
  };
  const forget = owned => {
    origins.set(owned.source.directory, null);
    for (const path of Object.keys(cjs)) {
      if (own(owned.source.directory, path)) delete cjs[path];
    }
  };

  const hook = registerHooks({
    resolve(specifier, context, nextResolve) {
      const row = context.parentURL === import.meta.url && importing.get(specifier);
      const source = row ? row.source : sourceOf(context.parentURL);
      if (!source || isBuiltin(specifier)) return nextResolve(specifier, context);
      let name = row ? row.specifier : specifier;
      const target = packageName(name);
      const requiring = [...(context.conditions ?? [])].includes('require');
      const programImport = !row && !relativeResource(source, fileURLToPath(context.parentURL)).startsWith('node_modules/');
      const dependency = programImport && source.dependencies.get(target);
      const declaredRange = source.manifest.dependencies?.[target];
      const sharedDependency = programImport && !dependency && typeof declaredRange === 'string'
        && !source.resources.has('node_modules/' + target + '/package.json')
        && shared.has(target) && semver.satisfies(shared.get(target), declaredRange);
      if (!row && shared.has(target)
          && (Object.hasOwn(source.manifest.peerDependencies ?? {}, target) || sharedDependency)) {
        if (requiring) return nextResolve(requireFromHost.resolve(name), context);
        return nextResolve(name, { ...context, parentURL: import.meta.url });
      }
      if (dependency && dependency.state !== 'mounted') {
        refuse('The reviewed DSH dependency stopped: ' + target + '.');
      }
      const resolvedSource = dependency?.source ?? source;
      const parentURL = row || dependency ? resolvedSource.anchor : context.parentURL;
      if ((row || dependency) && name === resolvedSource.manifest.name && resolvedSource.manifest.exports == null) {
        name = legacyEntry(resolvedSource);
      }
      let found;
      try {
        // A synchronous require hook also retains the original CJS parent.
        // Resolve package exports with a require rooted in the selected
        // provider before returning the concrete entry to the caller.
        if (dependency && requiring && !name.startsWith('file:')) {
          name = createRequire(resolvedSource.anchor).resolve(name);
        }
        found = nextResolve(name, { ...context, parentURL });
      } catch (error) {
        if (error.code === 'ERR_MODULE_NOT_FOUND' || error.code === 'MODULE_NOT_FOUND') {
          const label = /^(@[a-z0-9._-]+\/)?[a-z0-9._-]+$/i.test(target) ? ': ' + target : '';
          refuse('A DSH entrypoint or required dependency is unavailable' + label + '.');
        }
        throw error;
      }
      if (!found.url?.startsWith('file:')) refuse('A DSH module has an unsupported origin.');
      const path = realpathSync.native(fileURLToPath(found.url));
      const rel = relativeResource(resolvedSource, path);
      if (!own(resolvedSource.directory, path) || !resolvedSource.resources.has(rel)) {
        refuse('A DSH dependency resolves outside the verified bundle or shared peers.');
      }
      // Node can reuse a module on remount. Check the selected entrypoint
      // even if the loader will return it from its module cache.
      if (row || dependency) verified(resolvedSource, path);
      const url = pathToFileURL(path);
      url.searchParams.set('dshMount', resolvedSource.generation);
      return { ...found, url: url.href };
    },
    load(url, context, nextLoad) {
      const source = sourceOf(url);
      if (!source) return nextLoad(url, context);
      const path = fileURLToPath(url);
      const bytes = verified(source, path);
      const loaded = nextLoad(url, context);
      if (!['module', 'commonjs', 'json'].includes(loaded.format)) {
        refuse('This DSH module format requires a separately supported runtime.');
      }
      return { ...loaded, source: bytes };
    },
  });

  const active = root.fiber.state; // Same pinned Cordis FiberState as a running plugin.
  const mount = async (plan, signal) => {
    let owned;
    try {
      if (mounts.has(plan.installation)) refuse('This DSH installation already owns a mount.');
      const source = sourceFrom(plan, baseline);
      if ([...mounts.values()].some(other => other.source.directory === source.directory)) {
        refuse('Another installation already owns this DSH snapshot.');
      }
      source.dependencies = bindDependencies(plan, source, mounts, shared);
      source.generation = randomUUID();
      owned = { source, revision: plan.revision, digest: plan.digest, labels: new Map(), state: 'mounting' };
      owned.externalChannel = Boolean(plan.channel);
      mounts.set(plan.installation, owned);
      origins.set(source.directory, owned);
      const modules = [];
      for (const row of plan.rows) {
        signal.throwIfAborted();
        const specifier = row.specifier;
        if (typeof row.id !== 'string' || typeof specifier !== 'string'
            || !(specifier.startsWith('./') || packageName(specifier) === source.manifest.name)) {
          refuse('Invalid DSH entrypoint in the reviewed mount.');
        }
        const key = 'dolores-dsh:' + randomUUID();
        importing.set(key, { source, specifier });
        try {
          const namespace = await import(key);
          modules.push([row, namespace.default ?? namespace]);
        } finally {
          importing.delete(key);
        }
      }
      let failedRow;
      owned.fiber = installationContext(root, owned, hostLabels).plugin(async ctx => {
        if (plan.authority !== undefined) bindAgentOwner(ctx, plan.authority);
        owned.services = await initialize(ctx, plan.authority, plan.channel);
        for (const [row, plugin] of modules) {
          signal.throwIfAborted();
          failedRow = row.id;
          owned.unavailableHook = undefined;
          const config = plan.channel ? { dshHome: plan.channel.home, rpcAuthority: 'loopback' } : row.config ?? undefined;
          const fiber = ctx.plugin(plugin, config);
          await fiber;
          if (fiber.state !== active) {
            if (owned.unavailableHook) refuse(owned.unavailableHook);
            const unavailable = Object.keys(fiber.inject)
              .filter(name => ctx.get(name) === undefined)
              .slice(0, 8).map(name =>
                /^[a-zA-Z0-9_.:/-]{1,80}$/.test(name) ? name : '(invalid service name)');
            if (unavailable.length) {
              refuse('DSH entrypoint ' + row.id + ' needs unavailable services: ' + unavailable.join(', ') + '.');
            }
            refuse('DSH entrypoint ' + row.id + ' could not activate.');
          }
          failedRow = undefined;
        }
        await finishMount(ctx, owned.services, plan, signal);
      });
      await owned.fiber;
      signal.throwIfAborted();
      if (owned.fiber.state !== active) {
        refuse('A DSH entrypoint failed or needs an unavailable service: ' + (failedRow ?? 'bundle'));
      }
      owned.state = 'mounted';
      return { status: 'mounted', installation: plan.installation, revision: plan.revision, rows: plan.rows.map(row => row.id) };
    } catch (error) {
      if (owned) {
        await owned.fiber?.dispose();
        forget(owned);
        mounts.delete(plan.installation);
      }
      return { status: 'blocked', reason: error instanceof Refusal ? error.message : owned?.unavailableHook ?? 'DSH entrypoint initialization failed.' };
    }
  };
  const unmount = async (plan, signal) => {
    const owned = mounts.get(plan.installation);
    if (!owned || owned.revision !== plan.revision || owned.state !== 'mounted') {
      return { status: 'blocked', reason: 'The selected installation revision does not own a live DSH mount.' };
    }
    signal.throwIfAborted();
    if ([...mounts.values()].some(mount => [...mount.source.dependencies.values()].includes(owned))) {
      return { status: 'blocked', reason: 'Stop services that depend on this DSH installation first.' };
    }
    owned.state = 'unmounting';
    await owned.fiber.dispose();
    forget(owned);
    mounts.delete(plan.installation);
    return { status: 'unmounted' };
  };
  const route = method => (request, signal) => {
    const owned = mounts.get(request.installation);
    if (!owned?.services?.[method] || owned.state === 'unmounting' || owned.revision !== request.revision) {
      refuse('The native DSH callback owner is unavailable.');
    }
    return owned.services[method](request, signal);
  };
  const close = () => {
    unguard();
    hook.deregister();
  };
  return { mount, unmount, prompt: route('prompt'), admit: route('admit'), tool: route('tool'), deliver: route('deliver'),
    compactionPolicy: route('compactionPolicy'), modelStream: route('modelStream'),
    channelStatus: route('channelStatus'), channelTarget: route('channelTarget'), close };
}
