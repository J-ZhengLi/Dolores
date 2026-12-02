import { nativeWork } from './authority.mjs';
import { Context } from '@deepseek-ai/cordis';
import Storage, { StorageError, storageBackendServiceKey, UNIT_NAME_RE } from '@deepseek-ai/dsh-storage';
import { DomainFacility } from '@deepseek-ai/dsh-storage-domain';
import { snapshotJsonValue } from '@deepseek-ai/dsh-util-values';

const unavailable = () => new StorageError('closed', 'The native plugin storage owner is closed.');

class NativeUnit {
  #pending = Promise.resolve();
  #closing;
  #failure;
  #descriptor;
  #call;
  #release;

  constructor(descriptor, call, release) {
    this.#descriptor = descriptor;
    this.#call = call;
    this.#release = release;
  }

  #apply(operation) {
    if (this.#closing) return Promise.reject(unavailable());
    const work = this.#pending.then(async () => {
      if (this.#failure) throw this.#failure;
      try {
        return await this.#call(this.#descriptor, operation);
      } catch (error) {
        if (error.code === 'unknown-state') this.#failure = error;
        throw error;
      }
    });
    this.#pending = work.catch(() => {});
    return work;
  }

  loadAll() { return this.#apply({ kind: 'load' }); }

  putRecord(table, key, value) {
    const json = snapshotJsonValue(value);
    if (json === undefined) return Promise.reject(new TypeError('DSH storage requires lossless JSON.'));
    return this.#apply({ kind: 'put', table, key, value: json });
  }

  deleteRecord(table, key) { return this.deleteRecords(table, [key]); }
  deleteRecords(table, keys) { return this.#apply({ kind: 'delete', table, keys: [...keys] }); }

  setGlobal(value) {
    const json = snapshotJsonValue(value);
    if (json === undefined) return Promise.reject(new TypeError('DSH storage requires lossless JSON.'));
    return this.#apply({ kind: 'setGlobal', value: json });
  }

  close() { return this.#closing ??= this.#pending.then(this.#release); }
}

class NativeBackend {
  #units = new Map();
  #migrations = new Map();
  #closing;
  #lifetime = new AbortController();
  #authority;
  #native;
  kv = {
    open: descriptor => this.#open(descriptor),
    inspectMigration: descriptor => this.#apply(this.#descriptor(descriptor), { kind: 'inspectMigration' }),
    migrate: (descriptor, from, snapshot) => this.#migrate(descriptor, from, snapshot),
  };

  constructor(authority, native) {
    this.#authority = { grant: authority.grant, sessionId: authority.sessionId };
    this.#native = native;
  }

  #descriptor({ name, version, tables, hasGlobal, compatibleVersions }) {
    if (this.#closing) throw unavailable();
    if (typeof name !== 'string' || !UNIT_NAME_RE.test(name)) throw new TypeError('Invalid DSH storage unit.');
    return { name, version, tables: [...tables], hasGlobal, compatibleVersions: [...compatibleVersions ?? []] };
  }

  async #open(descriptor) {
    const declared = this.#descriptor(descriptor);
    const { name } = declared;
    if (this.#units.has(name) || this.#migrations.has(name)) {
      throw new Error('Invalid or already open DSH storage unit.');
    }
    if (this.#units.size >= 32) throw new Error('Close a DSH storage unit before opening another.');
    const unit = new NativeUnit(
      declared,
      (unit, operation) => this.#apply(unit, operation),
      () => { this.#units.delete(name); },
    );
    this.#units.set(name, unit);
    try {
      await unit.loadAll();
      return unit;
    } catch (error) {
      await unit.close();
      throw error;
    }
  }

  async #migrate(descriptor, from, snapshot) {
    const declared = this.#descriptor(descriptor);
    const { name } = declared;
    if (this.#units.has(name) || this.#migrations.has(name)) {
      throw new Error('Close the DSH unit before migrating it.');
    }
    const value = snapshotJsonValue(snapshot);
    if (value === undefined) throw new TypeError('DSH migration requires lossless JSON.');
    const work = this.#apply(declared, {
      kind: 'migrate', fromVersion: from.version, expectedDigest: from.digest, snapshot: value,
    });
    this.#migrations.set(name, work);
    try {
      return await work;
    } finally {
      this.#migrations.delete(name);
    }
  }

  async #apply(unit, operation) {
    const lifetime = this.#lifetime.signal;
    if (lifetime.aborted) throw unavailable();
    const work = nativeWork.getStore();
    const signal = work ? AbortSignal.any([lifetime, work.signal]) : lifetime;
    if (signal.aborted) throw unavailable();
    const payload = { ...this.#authority, ...(work && { run: work.run }), unit, operation };
    if (Buffer.byteLength(JSON.stringify(payload)) > 256 * 1024) {
      throw new RangeError('DSH storage request exceeds 256 KiB.');
    }
    let reply;
    try {
      reply = await this.#native(payload, signal);
      if (!reply || (reply.error ? !reply.error.code : !Object.hasOwn(reply, 'value'))) {
        throw new Error('Invalid native storage receipt.');
      }
    } catch (cause) {
      throw new StorageError('unknown-state', 'Native storage did not confirm the operation. Close and reopen before retrying.', { cause });
    }
    if (reply.error) throw new StorageError(reply.error.code, reply.error.message);
    return reply.value;
  }

  close() {
    if (!this.#closing) {
      this.#lifetime.abort();
      this.#closing = Promise.all([
        ...[...this.#units.values()].map(unit => unit.close()),
        ...[...this.#migrations.values()].map(work => work.catch(() => {})),
      ]).then(() => {});
    }
    return this.#closing;
  }
}

export async function installNativeStorage(ctx, authority, native) {
  await ctx.plugin(Storage);
  await ctx.plugin({
    inject: ['storage'],
    apply(owner) {
      const backend = new NativeBackend(authority, native);
      owner.effect(() => {
        const unregister = owner.storage.backend.register('dolores', backend);
        return async () => { unregister(); await backend.close(); };
      });
      owner.provide(storageBackendServiceKey('dolores'), backend);
    },
  });
  await ctx.plugin({
    inject: ['storage', storageBackendServiceKey('dolores')],
    apply(owner) {
      const label = owner[Context.isolate].storage;
      const subject = { [Context.filter]: receiver => receiver[Context.isolate].storage === label };
      // The upstream domain publishes through its context. Route its change
      // event through the same installation boundary as the storage service.
      const scoped = owner.extend({
        emit: (name, ...args) => name === 'domain/changed'
          ? owner.emit(subject, name, ...args)
          : owner.emit(name, ...args),
      });
      const facility = new DomainFacility(scoped, { backend: 'dolores', routes: {} });
      owner.effect(() => {
        const unmount = owner.storage.mount('domain', facility);
        return async () => {
          try { await facility.closeAll(); }
          finally { unmount(); }
        };
      });
      owner.provide('storageDomain', facility);
    },
  });
}
