import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { createWorld } from './host.mjs';
const [ready, mode] = process.argv.slice(2);
if (mode === 'leaf') {
  writeFileSync(ready,JSON.stringify({pid:process.pid}));
} else {
  const world = await createWorld();
  const child = spawn(process.execPath,[...process.execArgv,import.meta.filename,ready+'.child','leaf'],{stdio:'ignore',windowsHide:true});
  writeFileSync(ready,JSON.stringify({pid:process.pid,child:child.pid,rss:process.memoryUsage().rss,version:process.version}));
  process.on('SIGTERM',async () => { await world.close(); child.kill(); process.exit(0); });
}
setInterval(()=>{},1000);
