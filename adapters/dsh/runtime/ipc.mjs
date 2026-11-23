import { PassThrough, Writable } from 'node:stream';
import { LIMITS } from '../contracts.mjs';

const CHUNK_BYTES = LIMITS.frameBytes + 4;
const BUFFER_BYTES = 8 * CHUNK_BYTES;

// Each direction sends one buffer at a time. The receiver still bounds its
// own queue, including when the other process bypasses this stream adapter.
export function ipcStreams(endpoint) {
  const input = new PassThrough();
  const output = new Writable({
    write(chunk, _encoding, done) {
      if (!endpoint.connected || chunk.length > CHUNK_BYTES) {
        done(new Error('DSH internal pipe is closed or oversized.'));
        return;
      }
      try {
        endpoint.send(chunk, done);
      } catch (error) {
        done(error);
      }
    },
  });
  const ended = () => {
    input.destroy();
    output.destroy();
  };
  endpoint.once('disconnect', ended);
  endpoint.on('message', chunk => {
    if (input.destroyed) return;
    if (!Buffer.isBuffer(chunk) || chunk.length === 0 || chunk.length > CHUNK_BYTES
        || input.readableLength + input.writableLength + chunk.length > BUFFER_BYTES) {
      ended();
      return;
    }
    input.write(chunk);
  });
  return { input, output };
}
