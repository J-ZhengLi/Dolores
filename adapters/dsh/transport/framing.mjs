import { TextDecoder } from 'node:util';

const utf8 = new TextDecoder('utf-8', { fatal: true });

export function encodeFrame(value, limit) {
  const json = JSON.stringify(value);
  const bytes = Buffer.byteLength(json);
  if (bytes === 0 || bytes > limit) {
    throw new Error('DSH frame exceeds the negotiated byte limit.');
  }
  const result = Buffer.allocUnsafe(4 + bytes);
  result.writeUInt32BE(bytes);
  result.write(json, 4, bytes, 'utf8');
  return result;
}

// Retain a single partial frame. The caller may lower the limit after
// receiving Hello, even when another frame follows in the same read.
export async function* readFrames(input, frameLimit) {
  const header = Buffer.alloc(4);
  let filled = 0;
  let body;
  for await (const chunk of input) {
    if (!Buffer.isBuffer(chunk)) throw new Error('DSH protocol requires a byte stream.');
    let offset = 0;
    while (offset < chunk.length) {
      const target = body ?? header;
      const count = Math.min(target.length - filled, chunk.length - offset);
      chunk.copy(target, filled, offset, offset + count);
      filled += count;
      offset += count;
      if (filled !== target.length) continue;
      filled = 0;
      if (!body) {
        const size = header.readUInt32BE();
        if (size === 0 || size > frameLimit()) {
          throw new Error('DSH frame exceeds the negotiated byte limit.');
        }
        body = Buffer.allocUnsafe(size);
      } else {
        const value = JSON.parse(utf8.decode(body));
        body = undefined;
        yield value;
      }
    }
  }
  if (body || filled !== 0) throw new Error('DSH protocol ended with a partial frame.');
}
