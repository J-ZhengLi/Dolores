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
| Active journal segment | 64 MiB/session | Fixture store has a finite cap; production rotates/checkpoints without discarding history |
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

Coverage still targets generic lifecycle/config, sessions/inboxes, tools,
prompts/models, state, IM, web slots, context, workflows/children and scheduling.
Named plugins are acceptance samples, not an allowlist. TODO/title are additional
corpus; HC07 must still pick two packages not used in earlier qualification.

Evidence preserves the batch order. HC01/HC02 are substantial lifecycle/package
changes; HC03/HC07 carry the largest service-integration risk. HC04 is separable
after HC01, and HC05/HC06 after HC03. Keep batch commits separate. Startup timings
cannot justify calendar estimates; remaining effort lies in service semantics
and actual plugin coverage rather than starting a JS runtime.
