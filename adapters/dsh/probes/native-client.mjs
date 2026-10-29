import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';

export class NativeClient {
  sequence = 0;
  pending = new Map();
  constructor(database) {
    const binary = process.env.HC00_NATIVE ?? fileURLToPath(new URL(`./native/target/debug/dolores-hc00-journal-probe${process.platform === 'win32' ? '.exe' : ''}`,import.meta.url));
    this.child = spawn(binary,[database],{stdio:['pipe','pipe','pipe'],windowsHide:true});
    this.errors = '';
    this.child.stderr.on('data',chunk => { this.errors = (this.errors + chunk).slice(-8192); });
    this.lines = createInterface({input:this.child.stdout});
    this.lines.on('line',line => {
      const reply = JSON.parse(line);
      const pending = this.pending.get(reply.id);
      if (!pending) return;
      this.pending.delete(reply.id);
      clearTimeout(pending.timer);
      if (reply.error) pending.reject(new Error(reply.error));
      else pending.resolve(reply.result);
    });
    const fail = error => {
      for (const pending of this.pending.values()) {
        clearTimeout(pending.timer);
        pending.reject(error);
      }
      this.pending.clear();
    };
    this.child.on('error',fail);
    this.child.on('exit',code => fail(new Error(`native exited ${code}: ${this.errors}`)));
  }
  request(payload, timeoutMs = 5000) {
    if (this.pending.size >= 32) return Promise.reject(new Error('pending_limit'));
    const id = ++this.sequence;
    const line = JSON.stringify({id,...payload})+'\n';
    if (Buffer.byteLength(line) > 1048576) return Promise.reject(new Error('frame_limit'));
    return new Promise((resolve,reject) => {
      const timer = setTimeout(() => { this.pending.delete(id); reject(new Error('reply_timeout')); },timeoutMs);
      this.pending.set(id,{resolve,reject,timer});
      this.child.stdin.write(line,error => {
        if (!error) return;
        clearTimeout(timer);
        this.pending.delete(id);
        reject(error);
      });
    });
  }
  async close(crash = false) {
    if (this.child.exitCode !== null || this.child.signalCode !== null) return;
    const exited = once(this.child,'exit');
    if (crash) this.child.kill();
    else this.child.stdin.end();
    const timer = setTimeout(() => this.child.kill(),2000);
    try { await exited; } finally { clearTimeout(timer); this.lines.close(); }
  }
}
