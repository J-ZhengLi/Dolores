# Harness compatibility protocol and baseline

Version 1, frozen by HC00. This specifies the bridge to implement in HC01–HC07.
The executable fixture proves the storage/lifecycle boundary; it does not replace
native admission, authenticate IM accounts, or qualify a complete upstream Agent.
[Target](harness-compatibility.md) owns product invariants; the
[batch index](../plans/harness-compatibility/README.md) owns implementation status.

## Source and runtime selection

The [baseline](../../adapters/dsh/baseline.json) records versions, registry integrity,
source revision, licenses and Codex schema fingerprints. The
[lockfile](../../adapters/dsh/package-lock.json) reproduces the probe graph. No
install scripts ran.

| Component | Frozen candidate | Evidence and remaining boundary |
| --- | --- | --- |
| DSH services | `0.2.2-alpha.2`, source `f3803c9` | Real sessions, agent registry, scopes and projections compose in one JS world |
| Cordis | `4.0.6-alpha.1` | Single instance; dependency scopes and teardown exercised |
| Node | Windows x64 `24.22.1` | Official executable digest, Unicode/spaced bundle path and process tree tested |
| Superpowers | Author `7.0.1`, source `2ce8aa1` | Legacy Codex manifest; root precedence and explicit empty hooks remain HC02 gates |
| dsh-im | `5.7.0` | Node range matches; declared DSH compatibility is `0.2.1-rc.2`. Newer baseline remains a required HC05 runtime test |
| GenUI | `0.15.0` | Explicit peers include this baseline. Required agent-loop peer must resolve to supported API, never activate the stock driver |
| DS Bot | `0.2.3` | Wildcard host peers do not certify prerelease behavior; advanced runtime compatibility remains HC07 |
| Additional corpus | `dsh-tool-todo`, `dsh-session-title`, both `0.2.2-alpha.2` | Independent tool/projection and auxiliary-model/context families; exact peers match, behavior reserved for later batches |
| Codex | CLI `0.164.0-alpha.11.1` | Public v2 history/install parameter schema digests captured; no private chats read |

Codex plugin manifests have no universally required numeric schema version.
HC02 format identifiers are `codex-portable-2026-10` and
`codex-legacy-fallback-2026-10`: root `plugin.json`/`mcp.json` precedence with
documented legacy fallback. These are Dolores importer identifiers, not upstream
version fields. DSH session format is 4; unknown formats retain raw records and
fail unsupported decoding explicitly.

The installer must resolve host peers to one supported identity, not fetch another
Cordis/agent registry or activate an independent loop to satisfy metadata. A
wildcard or missing declaration requires runtime coverage, not automatic
prerelease certification. Unsupported required APIs block activation.

## Selected JS/native boundary

Keep real Cordis dispatch, Session and projections in JS. The native factory is a
Cordis service with its own dependency-bearing runtime context; the consumer
context is the lifecycle owner. Forwarding the consumer's `agents` injection does
not grant access to provider dependencies. The passing probe uses upstream's plain
runtime-context holder to avoid retracing it into the consumer. Scope disposal is
nested through the exact Cordis disposer; wrapping it can race the final callback.

Append is synchronous accepted state with an immutable snapshot and current
projection. Nested append during publication rejects. Observer failures cannot
undo acceptance or prevent later observers. Flush reads the accepted suffix,
not a potentially incomplete observer buffer. The pinned upstream inbox file is
reused **only in the probe**, with its MIT notice. It is an internal source file;
HC03 must explicitly version/package any retained shared implementation.

Creation hooks finish before queued work runs. Owner/provider teardown aborts and
drains the driver before detaching storage and registries. Recovery folds durable
events without calling followup, steer, tools, models, schedules or auto-resume.
Native admission decides whether recovered pending input may start new work.
Full model selection, maintenance, wake convergence and context APIs remain
HC03/HC07 work; the small fixture driver is not their oracle.

## Wire and durable records

[contracts.mjs](../../adapters/dsh/contracts.mjs) owns strict version-1 DTO schemas.
Native implementations must preserve these meanings and legacy storage. Parsing
a DTO does not authenticate its sender or confer authority.

| Record | Version-1 fields and interpretation |
| --- | --- |
| SourceIdentity | Tagged desktop/profile, schedule/revision, plugin/installation revision, IM binding/account/tenant/conversation/principal/audience/remote message, or inert import provenance |
| ExecutionBinding | Session/run/parent, installation+revision, epoch, permission revision, accounting owner and memory scope; group IM cannot borrow private scope |
| Installation | Ecosystem/source/version/digest, host range, dependency digests, capabilities, activation revision, retained versions and staged/installed/active/disabled/failed state |
| CompatibilityReport | Installation digest/host, required/available APIs, tested paths and unsupported reasons |
| CompatibilityEvent | Namespace, original JSON payload, session/epoch/sequence, provenance and accepted/durable watermarks |
| ChannelBinding | Verified principal/account/tenant/conversation, native session/workspace/memory scope, credential reference, revision and separate reply/initiative enablement |
| InboundReceipt | Stable remote identity, binding revision, payload digest, native input/session and durable/admitted/completed/cancelled/failed state |
| OutboxEntry | Saved result digest/run/session, destination revision, stable attempt/count, state, remote receipt/error |
| ImportBatch | Harness/version/session/digest, importer version, progress/publication state, raw archive/ID-map references, artifact status and linked continuation |

Production transport is bidirectional, correlated UTF-8 JSON frames over owned
pipes, with protocol separated from plugin stdout/stderr. Both sides exchange
Hello (protocol/schema 1, baseline digest, version, capabilities and limits) before
calls. Mismatch/missing required APIs fail closed; negotiate the lower bounds.
Independent pending-call tables/readers allow nested asynchronous service calls.
Synchronous JS hooks stay in JS; do not turn them into blocking native callbacks.
Unknown response IDs cannot complete a different request.

`host.prompt` routes by installation revision, grant, session alias, journal
segment, input message and admitted native run. Each assembly returns ordered
sections and runtime context. The receiver validates a combined maximum of 64
entries and 16 KiB of UTF-8 text. The worker flushes accepted events before
returning. Dolores checks admission and current permissions again before the
model call and records section names and digests in the run evidence. The
callback's cancellation signal belongs to that request.

The assembly may also carry a step token and up to 32 tool schemas, with a
combined schema limit of 32 KiB. Native tool dispatch records an intent before
calling `host.tool` with the same run identity, step token, and approved
arguments. The worker claims each call once, checks that its definition remains
registered, runs the pinned tool pipeline, and flushes accepted events before
returning the correlated result. A missing tool result leaves the operation
uncertain and stops dependent work in that run.

`native.storage.apply` loads or edits one DSH storage unit under the native
installation and mount grant. Prompt and tool callbacks also carry the
admitted run and input identity. SQLite checks the owner and commits the
mutation in one transaction. Each installation may retain 32 units of up to
128 KiB each. Removal leaves the saved units under the original installation
identity. A fresh install receives a new identity. A lost acknowledgement
quarantines the open domain until it is closed and reloaded from SQLite.

The `dolores` KV backend also exposes `inspectMigration(descriptor)` and
`migrate(descriptor, source, snapshot)`. Inspection returns the current unit
format, digest and snapshot for a same-or-newer format. Migration compares the
source version and digest and validates the entire replacement against the
target declaration. SQLite archives the source and commits the replacement in
one transaction. Each unit retains up to eight prior formats. A compatible
upgrade may also archive the old format on its first successful mutation.
Reading an older compatible format during upgrade leaves its version stamp
unchanged until a write commits.

On package rollback, units whose formats advanced open their retained older
snapshots. Writes to that format stay with it, and a later reactivation of the
newer format resumes its own saved state. Package versions using the same unit
format share that format's state. If a package fails between unit migrations,
the units that committed retain their prior snapshots for rollback. The next
mount can inspect each unit's current format before resuming. These migrations
commit per unit. Installation removal retains these snapshots under the same
retired identity as the current units.

`native.model.request` describes the selected provider route and starts,
polls or stops a text-generation job. The mount's native grant supplies the
chat and installation even when the caller omits a DSH session ID. A job
started inside a run-scoped callback also carries the admitted native run and
input identity. It inherits that parent's provider route, permission snapshot,
shared model budget and cancellation. A bounded child generation can lower the
output allowance and uses its own provider continuation state. The child spends
from the shared budget while retaining room for the parent. An idle maintenance
callback carries the active native maintenance ID and uses the grant, model
route and task budget captured at admission. Work outside a turn or maintenance
uses the installation's own native admission slot.

The run record binds each job identity to its installation and native parent
when one exists. Bounded polls deliver text deltas, provider counters and the
settled outcome. The caller closes the job when it stops consuming the iterator.
Parent settlement, Stop or disconnect cancels linked jobs.

`native.session.read` checks the installation grant, chat alias, current
revision and any supplied native run. It returns committed events for that
installation and chat without opening an agent, starting a model request or
publishing events. The cursor uses the original segment and sequence.

The JS peer frames each message as a four-byte unsigned big-endian byte length
followed by a UTF-8 JSON envelope. The first envelope in each direction is
`hello`. Later envelopes are `call`, `result`, `error`, and `cancel`,
correlated by a monotonic positive request ID in each direction. An expired
request's response may arrive late. It cannot settle a newer request. A transport
cancel aborts the matching handler; services still enforce the execution binding
before effects. The byte budget for Hello is 128 KiB. The negotiated frame budget
must be at least 128 bytes to carry control messages. The peer closes the
connection if its queued writes exceed 8 MiB or 128 frames. The Windows Rust
supervisor owns a broker and its worker process tree. The Cordis worker talks to
the broker over Node IPC. Its stdout and stderr are diagnostic streams even when
Node code writes their raw descriptors. Ordinary wire calls expire after five
seconds. A native consumer that retains a call beyond that deadline closes the
connection and cancels outstanding work.

The fixture's `hello/open/flush/read/claim/settle/stop/release/receipt` operations
exercise the journal subset with synthetic IDs and fault injection. It is not a
production API. HC01 adds native input/completion ports; HC03 checks the complete
execution binding and permissions at each effect.

### Native conversation service

HC01 extracts the existing Start/execute lifecycle into the bridge's
`conversation` module. Desktop, scheduling and the internal typed channel client
use the same admission, context, approval, tool, save and learning path. The C ABI
keeps its existing command shapes. HC03 still owns the production pipe adapter;
the typed client is not an externally accessible identity-creation API.

SQLite schema 53 adds a native owner epoch, host-created channel bindings and
conversation receipts. A receipt is **accepted** once its native run and source
identity are committed, then **admitted** before execution. The ordinary message
pair and **completed** receipt commit together. Completed means a saved reply;
paused task/checkpoint status remains in the message metadata and run evidence.
Stop records **cancelled** before
further dispatch. Failures and owner restart settle unfinished input as **failed**
or **interrupted** without replay. Binding revision changes settle outstanding
receipts atomically and preserve already-saved replies.

The existing native input queue stores host-created provenance and a digest of
the original channel message. Identical retries find that input or its receipt;
changed content under the same remote identity is rejected. Steering names one
current run, and approvals/questions must match the same source, epoch and run.
Desktop draft text and attachments remain separate from channel input.

Learning is claimed only after a saved reply, at most once per receipt. A crash
during a claim leaves an interrupted learning attempt; reading or reconnecting
cannot retry it. A failed reply save retains the draft and exposes the complete
unsaved answer in the terminal event, but that buffer cannot survive loss of the
process when storage is unavailable.

HC01's native channel binding/receipt are internal service records, not the full
ChannelBinding/InboundReceipt wire DTOs above. Only a verified profile owner's
private text channel is enabled in the synthetic client. Group/other-principal
memory isolation, authenticated remote binding, attachments and durable delivery
remain HC05 gates. No external IM receipt or outbox guarantee follows from HC01.

The HC03 factory sends an identified text input under a host-issued grant for
one installation revision and native session. A revision change or removal
settles outstanding receipts in the same transaction as the installation edit.
Disconnect stops the exact live run, and native teardown releases its slot.
Resume reconstructs recent terminal text turns from native inputs and saved
replies for that grant. The projection is limited to the newest 16 turns and
512 KiB. It does not dispatch a turn or expose unrelated desktop messages.

Idle DSH injection updates the visible next-step inbox without waking it.
A waking call claims any pending next-step entries in order, followed by the
first pending follow-up. Up to 16 text messages fit in one claim, within the
normal 16 KiB native input limit. Dolores sends their ordered text as one native
turn and records each original message ID and inbox event in the same
admission transaction. A failed flush leaves the claim pending. Cancel can
retain the inbox for a later explicit wake.

Active DSH steering and injection use the native task input queue. Each
accepted message has a stable identity and remains bound to its original run.
Dolores applies it at a native steering boundary and retains its receipt.
Stop, revocation and run completion cancel pending steering. Interrupted
delivery retains an uncertain receipt. Resume restores applied steering in its
original turn and queue order from the native receipts and original inbox events.
Cancelled and uncertain inputs remain available in native task history.

The HC03 factory joins the upstream SessionStore flush barrier. Native SQLite
stores the original JSON suffix under a segment owned by the current
installation revision, session and native epoch. Each turn or active steering
admission checks the committed inbox event against the exact message ID and text
and stores its segment and sequence with the native receipt. Flush alone starts
no work. The native host exposes scoped journal pages with the original event
sequences and segment IDs. SQLite rotates the underlying storage at 64 MiB
without changing the active journal ID, sequence or a saved input reference.
Pages are ordered newest first by storage partition and sequence, with at most
64 events and 192 KiB per page.

The pinned `ctx.sessionQuery` provides listing, filtering, exact event, surface
and trace reads over the installation's live DSH projection. For retained
records, call `readJournal(sessionId, { before, signal })` and pass the returned
`before` to get the next older page. Each entry carries its original
`{ segment, event }` pair. Live event sequence numbers belong to their current
projection and may be reused after restart. Ranked search returns an explicit
unsupported error.

Resume seeds recent turns from canonical receipts, preserving the separate
original messages in each initial inbox claim, and up to 128 compatible
ignorable plugin records within a separate 512 KiB budget. These records retain
their timestamps and payloads in the projection. They receive new projection
sequence numbers and do not publish live events or wake the inbox. References
between restored plugin records from the same journal are remapped to those
projection sequences. Records with references outside that retained set, and
other event families, remain available with their original sequences in the
journal.

Resume also reconstructs the committed next-step and next-turn queues for the
same installation revision and native chat. SQLite commits each splice and its
inbox snapshot together. It filters messages that already have a native turn or
steering receipt, including interrupted work whose inbox removal never reached
the journal. The worker checkpoints the surviving messages under the new
journal before publishing the agent. They remain idle until an explicit wake.
The pending checkpoint has a 512 KiB budget. A failed checkpoint leaves the last
committed inbox available for another resume.

### Installed dependencies

The Windows supervisor uses one worker for the chat selected when services
start. Every installation starts through its own reviewed action. The mount
binds declared package dependencies that already provide services in that chat
to their exact installation revision and digest. The loader checks the requested
version range, limits module resolution to verified files, and scopes Cordis
service labels to the installation and its direct dependencies. Mounted
installations have separate AgentRegistry and SessionStore instances. Normal
agent and session events follow the dependency scope.

Cordis calls the scoped `agent/pre-step` waterfall after assembling the prompt
and before refreshing request context. It offers the initial inbox claim on
the first proposal and the installation's original next-step messages as the
native run applies them. Dolores supplies the committed inbox event references
at that boundary, and the worker resolves the original messages in the active
journal. Desktop and channel steering stays in native context. `next()` offers
the current runtime-context snapshot when its text changes, including a clear
marker when the prior snapshot is no longer active. A hook can
append up to 16 identified text messages with plugin context sources while
preserving the offered batch exactly. Dolores incorporates the additions as
request-local context attributed to the installation revision. Prompt receipts
retain native attempt and hook step numbers, offered steering references,
context names, byte counts and digests. The combined prompt contribution limit
is 16 KiB across 64 entries, and the composed request must fit the native model
allowance. After these checks, the native owner records the projected context
and confirms its DSH journal flush before starting provider work. Scoped resume
reconstructs context, source, timestamp and steering order from native receipts.
Canonical chat and inbox history continue to hold the original inputs. Expected
hook refusals return bounded reason codes for the native run receipt. Arbitrary
worker exceptions use the generic transport error.

An automatic retry with the same input batch retains the hook step, decision
and tool set while refreshing dynamic context. Native attempt numbering and
budgets continue across the retry. Accepted hook messages project once per
proposal. Steering applied during retry preparation makes a new proposal.
`startsRequestSeries: true` is admitted once for that proposal. Native context
recovery also starts a series when the recovered request passes admission.
DSH request header and route events project the native model, known capacity,
output limit and mounted DSH tools. Resume reconstructs those events in the
same order relative to admitted context and steering. The OpenAI-compatible
adapter continues to send the complete native request and honor tool pairing.
Replacement of admitted input remains subject to the native ownership rules.
Cordis
refuses registration of the request, request-error, assistant-stream and
turn-stopping hooks while those lifecycle points are unavailable. A required
registration blocks activation and rolls back earlier mount effects. A later
registration raises the same diagnostic to the caller.

The Dolores `agent/compaction-policy` waterfall runs before native automatic
compaction. It receives the scoped agent, a read-only native capacity estimate,
provider continuation pressure and a cancellation signal. In-run triggers are
`pressure` and `context-overflow`. The `history-omission` trigger runs before
the first request when native fitting leaves out saved turns and automatic
compaction is enabled. It adds `omittedTurns`, and its capacity describes the
retained request. `use-native` is the default. `defer` skips the automatic
summary and its budget reservation. After a provider rejection or at the
native allowance, deferral produces a saved checkpoint for review. An initial
history deferral settles the input with an actionable error and preserves the
saved history and draft. Invalid decisions fail the boundary. Native receipts
record the trigger, decision, pressures and any omitted turn count.

Pinned DSH `compactIfNeeded` also performs compaction and returns the exact
surface replacement receipt. Its explicit `compactNow` and `compactRegion`
methods require idle maintenance or a balanced, pinned range. The Dolores
policy waterfall governs the decision to invoke native recovery. The upstream
methods and their surface receipts remain open in HC07.

The admitted primary attempt enters the installation's `llm/stream` waterfall
with its DSH surface messages and tool declarations. Native history outside
that surface, credentials and native system guidance stay with Dolores. The
waterfall's default stream starts the existing native provider attempt on first
consumption. Middleware can return synthetic text or a finished tool proposal
without starting the provider. Each attempt still uses a native model-step
budget slot. Native provider usage comes from the provider result and is
recorded even if the middleware discards it. A tool proposal reaches the
ordinary budget, registered-tool checks and approval path only after the entire
middleware stream finishes successfully. Stop or dependency revocation expires
the stream capability and cancels its provider source.

Provider tool arguments enter the waterfall as completed calls. Dolores
supports transformation of the output stream and reports redispatch of the
same primary request with rewritten input as unsupported. The `agent/pre-step`
contract governs request context contributions.

`Agent.runMaintenance` claims the idle DSH agent synchronously and then
requests an immediate native conversation and workspace slot. The callback
starts only after native admission. Maintenance keeps the DSH status idle,
and `whenIdle` waits for its settlement. Waking inbox input stays queued until
the native receipt releases the slot. Stop aborts the callback and settles its
native record as cancelled. The slot competes with existing native work under
the ordinary workspace and concurrency limits. Auxiliary model jobs inherit
that claim and record it as their parent. Settlement or Stop cancels those jobs.

Stopping or changing a provider cancels dependent native work before disposing
the provider. Native callbacks, model admission and tool dispatch recheck the
pinned dependency revisions. A provider change requires an explicit start of
affected services. A worker crash or unconfirmed teardown ends all its mounts.

## Acceptance, persistence and recovery

1. Acquire an exclusive native store-owner lock. Another live dispatcher cannot
   recover that store. Mint a monotonic epoch on opening a conversation. Reconnect
   cannot steal a live lease; the supervisor first revokes the old process owner.
2. JS accepts immutable contiguous events. This volatile state can disappear on
   crash; it is never an external IM receipt.
3. Native flush commits the suffix with SQLite `synchronous=FULL`. Identical
   `(session,seq,payload)` repeats are no-ops; changed duplicates/gaps roll back.
   Commit the inbound receipt identity/digest in the same transaction. Failed
   flush acknowledges neither input nor receipt.
4. Reply after commit. A lost reply allows retrying the exact batch or querying
   receipt/watermark. Changed receipt digest/session conflicts. Recovery reads
   bounded pages under the same epoch.
5. Before model/tool work, save stable native intent identity and required event
   watermark. Claim once; repeated claims cannot execute again. Native host checks
   current permission, accounting and cancellation before the actual effect.
6. Save outcome separately. A crash after claim is **uncertain**, even when the
   effect may not have started. Reconcile or require a fresh explicit action;
   missing settlement never authorizes replay.
7. Stop invalidates new effects for its exact binding, leaving unrelated runs
   live. Release/restart fence old callbacks by epoch. Restore only durable input;
   accepted-only input stays unacknowledged and needs source resend or an
   interrupted-state explanation. Never invent recovery.

Outbox transitions are pending → sending → sent/failed/uncertain. Known no-effect
failure may create a bounded new delivery attempt; uncertain must reconcile.
Cancellation before sending is terminal. HC05 saves native result and outbox
intent atomically; transport retry never regenerates the model reply. Import is
staged separately from publication, with digest/idempotency and raw unknown events.
Rollback removes only its batch's publication references, never recreates old
approvals or authority, and preserves shared resources.

## Finite budgets

These are bridge budgets, not changes to native model limits or the current
two-active/four-waiting admission policy. Large artifacts use references/chunks;
exceeding a bound produces actionable recovery, never silent truncation.

| Boundary | Version-1 budget | Basis |
| --- | --- | --- |
| Frame | 1 MiB UTF-8 | Bounded native reader and replay; 1.2 MiB journal tested across pages |
| Event | 64 KiB JSON | Oversize fails before commit; attachment data uses references |
| Flush | 128 events and frame budget | Transaction rollback exercised; sender also splits by bytes |
| Pending calls | 32 per direction, ordinary RPC 5 s | Finite table; long actions return handles/progress |
| Accepted tail | 256 events | HC03 reserves capacity before acceptance; an observer cannot retroactively reject append. Saturation freezes effects until flush/recovery |
| Journal storage partition | 64 MiB | SQLite rotates atomically under the same scoped journal ID and preserves old event references |
| Sidecar tree | 16 processes | Real Windows Job Object limit and kill-on-close; lifecycle containment, not a security sandbox |
| Startup/shutdown | 10 s / 2 s | Fresh-process observations: 366–697 ms startup, 17–26 ms shutdown; filesystem caches not cleared |

The minimal Cordis world used about 80 MB working set and measured zero process
CPU seconds during a one-second idle sample. This is feasibility evidence, not a
full-plugin performance guarantee or precise idle benchmark. HC03/HC08 measure
loaded-plugin cost; no universal memory cap is inferred.

## Distribution, coverage and UI

Select private versioned Node plus built JS modules, lockfile and upstream
notices. Do not depend on system Node or a single-executable packager. Start
suspended, assign a Windows Job Object, then resume. Assignment failure tears
down only the owned process. The bundle probe used spaces/Chinese characters,
killed descendants, and preserved an unrelated Node worker.

The core graph has no native install scripts. Plugins can add native addons,
downloaded binaries and optional dependencies: HC02/HC03 check ABI/architecture,
build/runtime prerequisites and notices. dsh-im includes optional sharp and
channel-specific dependencies; the text consumer does not qualify all channels.
Experimental TypeScript transformation is probe tooling; production must ship JS.

WebView2 `156.0.4314.50` was discovered in the Windows registry; no surface was
rendered. HC06 must verify Flutter embedding, local assets, authenticated actions,
keyboard/IME and stale-page isolation. HC08 tests clean/missing-runtime setup.

Minimal journeys follow [UI.md](../UI.md): install from one source field → compact
package review → install, with API/version detail behind disclosure; history
preview → import → open, with missing files visible; channel setup separates
ordinary replies from proactive contact. Optional plugin panels keep native chat
and Stop reachable. No protocol terminology belongs in ordinary controls.

The probe corpus covers registries/projections, real upstream inbox semantics,
ordered/nested hooks, setup rollback, provider drain, flush failure, lost replies,
duplicates, epoch fencing, crash uncertainty, actual sidecar death and Windows
ownership. No model, private migration or external message was used. Commands are
in the [adapter readme](../../adapters/dsh/README.md).

HC03 covers the declared lifecycle/config, session/inbox, tool, prompt, model,
state and read APIs. The unchanged todo, title and persona packages exercise
tool results, lifecycle events and scoped prompt composition. HC07 must still
pick two packages unused in earlier qualification.

Evidence preserves the batch order. HC01/HC02 are substantial lifecycle/package
changes; HC03/HC07 carry the largest service-integration risk. HC04 is separable
after HC01, and HC05/HC06 after HC03. Keep batch commits separate. Startup timings
cannot justify calendar estimates; remaining effort lies in service semantics
and actual plugin coverage rather than starting a JS runtime.
