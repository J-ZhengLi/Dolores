// HC00 versioned wire/storage contracts. Production admission is implemented in
// HC01/HC03; validating one of these records never confers authority by itself.
import { z } from 'zod';

export const LIMITS = Object.freeze({
  frameBytes:1048576, eventBytes:65536, flushEvents:128, pendingRequests:32,
  acceptedEvents:256, sessionJournalBytes:67108864, processCount:16,
  startupMs:10000, requestMs:5000, shutdownMs:2000, protocol:1, schema:1,
});
const id = z.string().min(1).max(256).refine(value=>Buffer.byteLength(value)<=256,'identity_limit');
const digest = z.string().regex(/^sha256:[0-9a-f]{64}$/);
const seq = z.number().int().min(-1).max(Number.MAX_SAFE_INTEGER);
const revision = z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER);
const json = z.json().refine(value=>Buffer.byteLength(JSON.stringify(value))<=LIMITS.eventBytes,'event_limit');
const version = {schema:z.literal(1)};

export const SourceIdentity = z.discriminatedUnion('kind',[
  z.strictObject({kind:z.literal('desktop'),profile:id}),
  z.strictObject({kind:z.literal('schedule'),schedule:id,revision}),
  z.strictObject({kind:z.literal('plugin'),installation:id,revision}),
  z.strictObject({kind:z.literal('im'),binding:id,account:id,tenant:id,conversation:id,
    principal:id,audience:z.enum(['private','group']),remoteMessage:id}),
  z.strictObject({kind:z.literal('import'),batch:id,harness:z.enum(['codex','dsh']),sourceSession:id}),
]);
export const ExecutionBinding = z.strictObject({
  ...version,source:SourceIdentity,session:id,run:id,parentRun:id.nullable(),
  installation:id.nullable(),installationRevision:revision.nullable(),epoch:revision,
  permissionRevision:revision,accountingOwner:id,memoryScope:z.strictObject({kind:z.enum(['private','group','workspace']),id}),
}).superRefine((binding,ctx)=>{
  if (binding.source.kind==='im' && binding.source.audience==='group' && binding.memoryScope.kind!=='group')
    ctx.addIssue({code:'custom',message:'group input requires a distinct group memory scope'});
  if ((binding.installation===null)!==(binding.installationRevision===null))
    ctx.addIssue({code:'custom',message:'installation and revision must be paired'});
});
export const Installation = z.strictObject({
  ...version,id,ecosystem:z.enum(['codex','dsh','dolores']),source:id,version:id,digest,
  hostRange:id,dependencyDigests:z.record(id,digest),capabilities:z.array(id).max(256),
  revision,state:z.enum(['staged','installed','active','disabled','failed']),
  retainedDigests:z.array(digest).max(16),
});
export const CompatibilityReport = z.strictObject({
  ...version,installation:id,digest,hostVersion:id,requiredApis:z.array(id).max(256),
  availableApis:z.array(id).max(256),testedPaths:z.array(id).max(256),
  unsupported:z.array(z.strictObject({api:id,reason:z.string().min(1).max(2048)})).max(256),
});
export const CompatibilityEvent = z.strictObject({
  ...version,namespace:id,session:id,epoch:revision,seq:revision,payload:json,
  source:SourceIdentity,acceptedThrough:seq,durableThrough:seq,
}).superRefine((event,ctx)=>{
  if(event.durableThrough>event.acceptedThrough || event.seq>event.acceptedThrough)
    ctx.addIssue({code:'custom',message:'invalid acceptance/durability watermark'});
});
export const ChannelBinding = z.strictObject({
  ...version,id,account:id,tenant:id,principal:id,conversation:id,audience:z.enum(['private','group']),
  session:id,workspace:id.nullable(),memoryScope:id,credentialReference:id,revision,
  verified:z.boolean(),replyEnabled:z.boolean(),initiativeEnabled:z.boolean(),
});
export const InboundReceipt = z.strictObject({
  ...version,id,binding:id,bindingRevision:revision,remoteMessage:id,payloadDigest:digest,
  session:id,nativeInput:id,state:z.enum(['durable','admitted','completed','cancelled','failed']),
});
export const OutboxEntry = z.strictObject({
  ...version,id,session:id,run:id,resultDigest:digest,binding:id,bindingRevision:revision,
  attempt:id,attemptCount:revision,state:z.enum(['pending','sending','sent','failed','uncertain','cancelled']),
  remoteReceipt:id.nullable(),error:z.string().max(2048).nullable(),
});
export const ImportBatch = z.strictObject({
  ...version,id,harness:z.enum(['codex','dsh']),sourceVersion:id,sourceSession:id,digest,
  importerVersion:id,parsedEvents:revision,publishedEvents:revision,
  state:z.enum(['staged','validating','ready','published','failed','rolled-back']),
  artifactState:z.enum(['complete','missing','partial']),idMapRef:id,rawArchiveRef:id,
  continuation:id.nullable(),
});
export const Hello = z.strictObject({
  protocol:z.literal(1),schema:z.literal(1),hostVersion:id,baselineDigest:digest,
  capabilities:z.array(id).max(256),limits:z.strictObject({
    frameBytes:z.number().int().positive().max(LIMITS.frameBytes),
    eventBytes:z.number().int().positive().max(LIMITS.eventBytes),
    pendingRequests:z.number().int().positive().max(LIMITS.pendingRequests),
  }),
}).refine(hello=>hello.limits.eventBytes<=hello.limits.frameBytes,'event budget exceeds frame budget');
export const Cancel = z.strictObject({
  protocol:z.literal(1),binding:ExecutionBinding,
  cause:z.enum(['user','owner-disposed','permission-revoked','deadline','host-shutdown']),
  keepInbox:z.boolean(),
});
