import { z } from 'zod';
import { Hello, LIMITS } from '../contracts.mjs';
import { encodeFrame, readFrames } from './framing.mjs';

const id = z.number().int().min(1).max(Number.MAX_SAFE_INTEGER);
const method = z.string().min(1).max(128).regex(/^[a-zA-Z][a-zA-Z0-9_.-]*$/);
const frame = z.discriminatedUnion('kind', [
  z.strictObject({ kind: z.literal('hello'), hello: Hello }),
  z.strictObject({ kind: z.literal('call'), id, method, payload: z.unknown() }),
  z.strictObject({ kind: z.literal('result'), id, payload: z.unknown() }),
  z.strictObject({
    kind: z.literal('error'), id,
    code: z.enum(['unknownMethod', 'handlerFailed', 'responseTooLarge']),
  }),
  z.strictObject({ kind: z.literal('cancel'), id }),
]);
const HELLO_BYTES = 128 * 1024;
const MIN_FRAME_BYTES = 128;
const MAX_QUEUED_BYTES = 8 * LIMITS.frameBytes;

export function connect(input, output, options) {
  const local = Hello.parse(options.hello);
  const signal = options.signal;
  if (local.limits.frameBytes < MIN_FRAME_BYTES) {
    return Promise.reject(new Error('DSH frame budget cannot carry control messages.'));
  }
  const handlers = options.handlers ?? new Map();
  const required = options.requiredCapabilities ?? [];
  const ready = Promise.withResolvers();
  const closed = Promise.withResolvers();
  const pending = new Map();
  const incoming = new Map();
  let next = 0;
  let lastReceived = 0;
  let queuedFrames = 0;
  let queuedBytes = 0;
  let limits;
  let terminal;

  const startup = setTimeout(() => close(new Error('DSH Hello timed out.')), LIMITS.startupMs);
  const abort = () => close(new Error('DSH connection canceled.'));
  signal?.addEventListener('abort', abort, { once: true });
  input.on('error', close);
  output.on('error', close);
  output.on('close', () => close(new Error('DSH output pipe closed.')));

  function close(error = new Error('DSH connection closed.')) {
    if (terminal) return;
    terminal = error;
    clearTimeout(startup);
    signal?.removeEventListener('abort', abort);
    ready.reject(error);
    closed.resolve(error);
    for (const request of pending.values()) request.finish(error);
    for (const controller of incoming.values()) controller.abort(error);
    incoming.clear();
    input.destroy();
    output.destroy();
  }

  function send(message) {
    if (terminal) throw terminal;
    const data = encodeFrame(message, limits?.frameBytes ?? HELLO_BYTES);
    if (queuedFrames >= 4 * LIMITS.pendingRequests || queuedBytes + data.length > MAX_QUEUED_BYTES) {
      const error = new Error('DSH pipe backpressure exceeded the connection budget.');
      close(error);
      throw error;
    }
    queuedFrames++;
    queuedBytes += data.length;
    output.write(data, error => {
      queuedFrames--;
      queuedBytes -= data.length;
      if (error) close(error);
    });
  }

  function acceptHello(remote) {
    if (remote.baselineDigest !== local.baselineDigest) {
      throw new Error('DSH baseline digest mismatch.');
    }
    if (remote.limits.frameBytes < MIN_FRAME_BYTES) {
      throw new Error('DSH frame budget cannot carry control messages.');
    }
    const offered = new Set(remote.capabilities);
    if (offered.size !== remote.capabilities.length || required.some(item => !offered.has(item))) {
      throw new Error('DSH capability negotiation failed.');
    }
    limits = Object.freeze({
      frameBytes: Math.min(local.limits.frameBytes, remote.limits.frameBytes),
      eventBytes: Math.min(local.limits.eventBytes, remote.limits.eventBytes),
      pendingRequests: Math.min(local.limits.pendingRequests, remote.limits.pendingRequests),
    });
    clearTimeout(startup);
    ready.resolve({ limits, capabilities: Object.freeze([...offered]), call, close, closed: closed.promise });
  }

  function call(name, payload, { signal, timeoutMs = LIMITS.requestMs } = {}) {
    if (terminal) return Promise.reject(terminal);
    if (!method.safeParse(name).success || payload === undefined) {
      return Promise.reject(new Error('Invalid DSH request.'));
    }
    if (signal?.aborted) return Promise.reject(new Error('DSH request canceled.'));
    if (!Number.isInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > LIMITS.requestMs) {
      return Promise.reject(new Error('Invalid DSH request deadline.'));
    }
    if (pending.size >= limits.pendingRequests || next === Number.MAX_SAFE_INTEGER) {
      return Promise.reject(new Error('DSH pending request limit reached.'));
    }
    const requestId = ++next;
    return new Promise((resolve, reject) => {
      const finish = (error, result) => {
        pending.delete(requestId);
        clearTimeout(timer);
        signal?.removeEventListener('abort', abort);
        if (error) reject(error);
        else resolve(result);
      };
      const cancel = error => {
        finish(error);
        try {
          send({ kind: 'cancel', id: requestId });
        } catch (failure) {
          close(failure);
        }
      };
      const abort = () => cancel(new Error('DSH request canceled.'));
      const timer = setTimeout(() => cancel(new Error('DSH request timed out.')), timeoutMs);
      pending.set(requestId, { finish });
      signal?.addEventListener('abort', abort, { once: true });
      try {
        send({ kind: 'call', id: requestId, method: name, payload });
      } catch (error) {
        finish(error);
      }
    });
  }

  async function handle(request, controller) {
    let response;
    try {
      const handler = handlers.get(request.method);
      if (!handler) {
        response = { kind: 'error', id: request.id, code: 'unknownMethod' };
      } else {
        const payload = await handler(request.payload, controller.signal);
        response = { kind: 'result', id: request.id, payload: payload ?? null };
      }
    } catch {
      response = { kind: 'error', id: request.id, code: 'handlerFailed' };
    }
    incoming.delete(request.id);
    if (controller.signal.aborted || terminal) return;
    try {
      send(response);
    } catch {
      if (!terminal) send({ kind: 'error', id: request.id, code: 'responseTooLarge' });
    }
  }

  async function receive() {
    for await (const raw of readFrames(input, () => limits?.frameBytes ?? HELLO_BYTES)) {
      const decoded = frame.safeParse(raw);
      if (!decoded.success) throw new Error('Invalid DSH protocol frame.');
      const item = decoded.data;
      if (!limits) {
        if (item.kind !== 'hello') throw new Error('DSH Hello must precede calls.');
        acceptHello(item.hello);
        continue;
      }
      switch (item.kind) {
        case 'hello':
          throw new Error('Duplicate DSH Hello.');
        case 'call': {
          if (item.id <= lastReceived || incoming.size >= limits.pendingRequests || item.payload === undefined) {
            throw new Error('DSH request sequence or pending limit violated.');
          }
          lastReceived = item.id;
          const controller = new AbortController();
          incoming.set(item.id, controller);
          void handle(item, controller).catch(close);
          break;
        }
        case 'result':
        case 'error': {
          if (item.id > next || (item.kind === 'result' && item.payload === undefined)) {
            throw new Error('Unmatched DSH result.');
          }
          const request = pending.get(item.id);
          if (request) {
            const error = item.kind === 'error' ? new Error('DSH service: ' + item.code) : null;
            request.finish(error, item.payload);
          }
          break;
        }
        case 'cancel':
          if (item.id > lastReceived) throw new Error('Unmatched DSH cancellation.');
          incoming.get(item.id)?.abort(new Error('DSH caller canceled the request.'));
          break;
      }
    }
    close(new Error('DSH input pipe closed.'));
  }

  try {
    if (signal?.aborted) {
      abort();
      return ready.promise;
    }
    send({ kind: 'hello', hello: local });
    void receive().catch(close);
  } catch (error) {
    close(error);
  }
  return ready.promise;
}
