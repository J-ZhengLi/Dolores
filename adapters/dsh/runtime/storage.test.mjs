import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Context } from '@deepseek-ai/cordis';
import { defineDomain, domainTable } from '@deepseek-ai/dsh-storage-domain';
import { z } from 'zod';
import { installNativeStorage } from './storage.mjs';
import { nativeWork } from './authority.mjs';

test('an unconfirmed native write quarantines the domain until reopen', async t => {
  const root = new Context();
  t.after(() => root.fiber.dispose());
  const calls = [];
  const rows = {};
  const run = { id: 'run', message: 'input' };
  const signal = new AbortController().signal;
  await installNativeStorage(root, { grant: 'fixture', sessionId: 'chat' }, async payload => {
    calls.push(payload);
    if (payload.operation.kind === 'load') {
      return { value: { tables: { rows: { ...rows } }, global: null } };
    }
    rows[payload.operation.key] = payload.operation.value;
    throw new Error('Fixture lost the commit acknowledgement.');
  });
  const spec = defineDomain({ name: 'fixture', version: 1, tables: { rows: domainTable(z.string()) } });
  const facility = root.get('storageDomain');
  const domain = await facility.open(spec);
  const table = domain.table('rows');
  await assert.rejects(
    nativeWork.run({ run, signal }, () => table.put('first', 'saved')),
    error => error.code === 'unknown-state',
  );
  assert.deepEqual(calls.at(-1).run, run);
  assert.throws(() => table.get('first'), error => error.code === 'unknown-state');
  const before = calls.length;
  await assert.rejects(table.put('second', 'must not send'), error => error.code === 'unknown-state');
  assert.equal(calls.length, before);
  await domain.close();
  const reopened = await facility.open(spec);
  assert.equal(reopened.table('rows').get('first'), 'saved');
  assert.equal(reopened.table('rows').get('second'), undefined);
  await reopened.close();
});

test('explicit migration sends the inspected digest and fences open units', async t => {
  const root = new Context();
  t.after(() => root.fiber.dispose());
  const pending = Promise.withResolvers();
  const started = Promise.withResolvers();
  const unit = { name: 'fixture', version: 2, tables: ['rows'], hasGlobal: false };
  const basis = { version: 1, digest: 'sha256:fixture', snapshot: { tables: { rows: { key: 'old' } }, global: null } };
  const replacement = { tables: { rows: { key: { title: 'old' } } }, global: null };
  await installNativeStorage(root, { grant: 'fixture', sessionId: 'chat' }, async ({ operation }) => {
    if (operation.kind === 'inspectMigration') return { value: basis };
    if (operation.kind === 'load') return { value: basis.snapshot };
    started.resolve(operation);
    return pending.promise;
  });
  const backend = root.get('storage').backend.get('dolores').kv;
  const source = await backend.inspectMigration(unit);
  const open = await backend.open(unit);
  await assert.rejects(backend.migrate(unit, source, replacement), /Close the DSH unit/);
  await open.close();
  const migration = backend.migrate(unit, source, replacement);
  assert.deepEqual(await started.promise, {
    kind: 'migrate', fromVersion: 1, expectedDigest: basis.digest, snapshot: replacement,
  });
  await assert.rejects(backend.open(unit), /already open/);
  pending.resolve({ error: { code: 'version-mismatch', message: 'The unit changed.' } });
  await assert.rejects(migration, error => error.code === 'version-mismatch');
  await (await backend.open(unit)).close();
});
