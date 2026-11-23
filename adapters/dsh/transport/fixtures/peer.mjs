import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { connect } from '../peer.mjs';

const baseline = readFileSync(new URL('../../baseline.json', import.meta.url));
let canceled = false;
let peer;
const handlers = new Map([
  ['probe.nested', async item => (await peer.call('native.double', item)) + 1],
  ['probe.hold', (_, signal) => new Promise((resolve, reject) => {
    signal.addEventListener('abort', () => {
      canceled = true;
      resolve('late result');
    }, { once: true });
    void peer.call('native.holdStarted', null, { signal }).catch(reject);
  })],
  ['probe.status', () => ({ canceled, inheritedOptions: process.env.NODE_OPTIONS ?? null })],
  ['probe.child', async () => {
    const child = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], {
      stdio: 'ignore', windowsHide: true,
    });
    await once(child, 'spawn');
    return child.pid;
  }],
  ['probe.crash', () => process.exit(7)],
]);

process.stderr.write('fixture diagnostic\n');
peer = await connect(process.stdin, process.stdout, {
  hello: {
    protocol: 1, schema: 1, hostVersion: process.versions.node,
    baselineDigest: 'sha256:' + createHash('sha256').update(baseline).digest('hex'),
    capabilities: ['fixture'],
    limits: { frameBytes: 4096, eventBytes: 2048, pendingRequests: 2 },
  },
  requiredCapabilities: ['native.fixture'],
  handlers,
});
