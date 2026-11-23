// Rust owns this process tree. The worker's stdio transports diagnostics
// only, including direct descriptor writes and subprocess output.
import { fork } from 'node:child_process';
import { pipeline } from 'node:stream/promises';
import { fileURLToPath } from 'node:url';
import { ipcStreams } from './ipc.mjs';

const env = Object.fromEntries(['SystemRoot', 'WINDIR']
  .filter(name => process.env[name] !== undefined)
  .map(name => [name, process.env[name]]));
const worker = fork(fileURLToPath(new URL('./host.mjs', import.meta.url)), [], {
  env, execArgv: [], serialization: 'advanced',
  windowsHide: true, stdio: ['ignore', 'pipe', 'pipe', 'ipc'],
});
const lifetime = new AbortController();
const { input, output } = ipcStreams(worker);
worker.stdout.pipe(process.stderr, { end: false });
worker.stderr.pipe(process.stderr, { end: false });
worker.once('exit', (code, signal) => {
  if (code !== 0 || signal) process.exitCode = 1;
  lifetime.abort();
});
worker.once('error', () => {
  process.exitCode = 1;
  lifetime.abort();
});

try {
  await Promise.race([
    pipeline(process.stdin, output, { signal: lifetime.signal }),
    pipeline(input, process.stdout, { signal: lifetime.signal }),
  ]);
} catch {
  if (!lifetime.signal.aborted) process.exitCode = 1;
} finally {
  lifetime.abort();
  if (worker.connected) {
    try {
      worker.disconnect();
    } catch {
      process.exitCode = 1;
    }
  }
  if (worker.exitCode === null && worker.signalCode === null) worker.kill();
}
