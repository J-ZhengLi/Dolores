// The test parent owns the native journal. Killing this process loses only JS state.
import { createWorld, fixtureFactory, message } from './host.mjs';
const pending = new Map();
let next = 0;
process.on('message',reply => {
  const waiter = pending.get(reply.id);
  if (!waiter) return;
  pending.delete(reply.id);
  if (reply.error) waiter.reject(new Error(reply.error));
  else waiter.resolve(reply.result);
});
const request = payload => new Promise((resolve,reject) => {
  const id = ++next; pending.set(id,{resolve,reject}); process.send({id,payload});
});
const world = await createWorld();
const {epoch} = await request({op:'open',session:'sidecar'});
world.root.agents.setFactory(await fixtureFactory(world.root,world.inboxProjection));
const handle = await world.root.agents.create({sessionId:'sidecar'});
handle.agent.inject(message('durable'));
await request({op:'flush',session:'sidecar',epoch,events:handle.agent.session.snapshotEvents(),receipt:{key:'remote-sidecar-input',digest:'fixture'}});
handle.agent.inject(message('accepted-only'));
process.send({ready:true,epoch,pending:handle.agent.inbox.nextStep.map(x=>x.id)});
