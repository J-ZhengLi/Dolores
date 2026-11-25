# Harness compatibility with native conversation ownership

Date: 2026-10-30. Status: HC00 feasibility and HC01 native conversation integration
pass their declared gates. The [HC batch index](../plans/harness-compatibility/README.md) owns task
status and dependencies. [Research and pinned sources](../research/2026-10-29-harness-history-plugin-compatibility.md)
own the upstream evidence. This document owns the target contracts; it does not
change current [acceptance](../ACCEPTANCE.md).

## Product outcome

Install existing and future Codex/DSH plugins within declared API/version coverage,
migrate chat histories, and use Dolores through desktop and IM as one coherent
assistant. Superpowers, dsh-im, dsh-genui and ds-bot are representative acceptance
cases, not an allowlist or a plan to rewrite only those plugins.

Dolores owns conversation identity, context and memory scope, learning, admission,
model/tool authority, durable outcomes and initiative. Plugins may contribute
tools, context, renderers and workflows through these services. Reusing upstream
JS components is compatible with that ownership; an independently running DSH
agent followed by transcript mirroring is not the selected architecture.

The user authorized implementation with a commit after each batch. HC00's isolated
probes pass; [protocol and baseline](harness-compatibility-protocol.md) freeze the
selected boundary. No production plugin activation or private-history migration
has been performed. Windows x64 remains the initial supported target.

## Non-negotiable invariants

1. Desktop, verified IM input and admitted plugin work share the native application
   lifecycle, including saved replies and eligible post-turn learning. Do not
   invoke a bare model loop as an alternative dispatcher.
2. One owner admits each conversation's work. Existing scope serialization,
   cumulative budgets, Stop and permission revisions remain effective. New
   transports do not increase concurrency defaults.
3. Native canonical records have one authoritative persistence path. JS session
   objects and plugin projections may accept mutations synchronously; durable
   acknowledgement is a separate, explicit boundary.
4. Original plugin packages remain unchanged for a supported compatibility claim.
   Adapters target API families. A patched plugin may be a separately identified
   experiment, never evidence that the unmodified package works.
5. Imported events, plugin recovery state and delivery retries never replay old
   model/tool operations. Unknown outcomes remain inspectable.
6. Persona and ordinary chat presentation remain Dolores's. Backend details and
   plugin provenance are available when relevant; identity customization must not
   fabricate capabilities or misdescribe the implementation.
7. Native memory scopes and explicit destination bindings govern what crosses
   channels. Group messages do not inherit a private user's memory or authority.
8. Plugin availability, installation, activation and tested compatibility are
   distinct. Unsupported behavior has a useful diagnostic and recovery path.

## Architecture and source boundaries

```mermaid
flowchart TB
    Desktop[Flutter desktop] --> Host[Native conversation application service]
    Channels[IM channels] <--> Plugins[Unmodified DSH packages]
    Plugins <--> JS[Node and Cordis host: objects, hooks and projections]
    JS <--> Bridge[Versioned service and persistence bridge]
    Bridge <--> Host
    Host --> Runs[Admission, execution and approvals]
    Host <--> Store[Conversation records, memory and learning]
    Initiative[Native schedules and companionship] --> Host
    Host --> Outbox[Durable delivery outbox]
    Outbox --> Bridge
    Desktop --> Web[WebView plugin surfaces]
    Web <--> JS
```

Extract the application service around current `Command::Start`/`execute`, not
only `dolores_core::run_agent`. Keep the C ABI as one frontend. Scheduling already
uses that entry path; transport identity and delivery must become explicit inputs.
Start within the existing host boundary; a new crate is justified only when it
clarifies dependency direction and preserves build behavior.

Reuse DSH's loader, Cordis, JS registries and projection machinery where contracts
match. Supply a Dolores-backed `AgentFactory` rather than loading the stock loop
alongside it. Keep synchronous object/hook semantics in JS; cross to native code
at designed asynchronous model, tool and persistence boundaries. HC00 must prove
event sequencing, reentrancy and flush behavior before committing to a production
bridge protocol. A service-name-only RPC facade is insufficient.

| Source area | Planned responsibility |
| --- | --- |
| `crates/dolores-flutter-bridge/src/lib.rs`, `run_admission.rs`, `scheduling.rs`, `automatic_memory.rs`, `companionship.rs` | Extract/reuse native orchestration, preserve completion and learning, add channel-facing application ports |
| `crates/dolores-core` | Typed source, compatibility, event, import and delivery contracts; no Node/Flutter dependency |
| `crates/dolores-store-sqlite` | Additive records, atomic claims/commits, migrations, recovery and scoped deletion |
| `crates/dolores-flutter-bridge/src/skill_packages*`, `codex_compat*` | Reuse package/resource identity and existing setup compatibility without changing source profiles |
| Proposed `adapters/dsh/` | Pinned JS host, upstream component assembly, AgentFactory, service adapters and conformance fixtures |
| `apps/dolores_flutter` | Native settings/history/chat controls, plugin details and embedded web surfaces |
| `scripts`, existing Windows packaging helpers | Deterministic probes, native qualification, runtime/dependency packaging and notices |

Exact new modules and schema versions are assigned in their implementation batch
after checking current source. These are ownership boundaries, not instructions
to edit every listed file in every batch.

## Durable contracts

HC00's [protocol](harness-compatibility-protocol.md) freezes version-1 field/state
schemas and initial capacities for these records. Native conversation ownership
and the initial Windows DSH services are implemented. Additional DSH APIs,
history import and delivery wiring are planned. Existing native tables remain
backward readable.

| Record | Required meaning |
| --- | --- |
| Installation | Ecosystem/source, exact bundle version and digest, supported host range, dependencies, child capabilities, activation revision and retained versions |
| Compatibility report | Required/available APIs and versions, tested paths, unsupported reasons and source identities; no inferred ecosystem-wide coverage |
| Execution binding | Installation revision, native session/run/parent, lease epoch, capability scope, cancellation and accounting owner |
| Compatibility event | Namespace/schema, session/epoch/sequence, accepted payload, durable watermark and provenance; original plugin event retained alongside native projections |
| Channel binding | Account/tenant, verified principal, remote conversation, native session/workspace and memory scope, destination policy revision; credentials referenced separately |
| Inbound receipt | Stable remote identity, normalized source, status and native acceptance reference; duplicate delivery cannot create a second turn |
| Outbox entry | Saved native result, destination/revision, stable attempt identity and pending/sending/sent/failed/uncertain/cancelled state |
| Import batch | Source harness/version/session, digest, importer version, progress, artifact status, ID map, publication/rollback and linked continuation |

Commit a native result and its delivery intent atomically or through an explicitly
reconciled durable transaction protocol. A failed send retries delivery only.
Remote exactly-once delivery is not assumed. A provider timeout with an unknown
effect becomes uncertain; reconciliation precedes resending.

An IM acknowledgement requires durable inbound acceptance. Plugin
`Session.append` compatibility may acknowledge synchronous in-memory acceptance;
the bridge must preserve that distinction without allowing an external effect
to outrun its required native intent/flush barrier. Reconnect rejects stale
epochs and reconstructs projections from durable state, without replaying effects.

## Compatibility surfaces

### Packages and skills

Support current portable Codex manifests and the documented legacy fallback with
correct precedence. Preserve multi-skill namespaces, relative resources and
explicit empty component declarations. DSH package installation retains original
bundle/profile metadata and dependencies; activation resolves only supported
services. Source discovery must not copy account credentials or modify a real
Codex/DSH profile.

Stage and validate installs/updates before publishing them. Bind build/install
steps to the chosen package, runtime, owned staging directory and bounded
execution plan; those steps are executable code, not metadata inspection.
Activation pins immutable versions for admitted runs. Failed updates preserve the
last usable version; disable affects new work and coordinates active service
shutdown; removal preserves shared references, user changes and retained history.

### DSH services

Initial families are plugin lifecycle/configuration, tools, prompt/context
contributions, agents/sessions/inboxes, events/projections, model requests and
durable state. Later families add context interception, auxiliary model jobs,
workflow/child execution, scheduling, memory contributions and client services.
Every supported operation must identify its owner even without a session ID.
Child and plugin workflows inherit native accounting and cancellation ancestry.

Plugin state can be namespaced and durable without becoming independent native
memory authority. Context changes pass native capacity and source checks;
synthetic tool calls still pass ordinary dispatch policy. Hooks must preserve
ordering, cancellation and rejection semantics, not just notification names.

Publish support by DSH version/API family and observed package paths. Private
internals, incompatible runtime dependencies and policy-conflicting replacement
behavior remain explicit gaps. Node processes provide lifecycle separation;
arbitrary Node filesystem/network code is not sandboxed by RPC. Any stronger OS
isolation claim requires separate native evidence and compatible capability limits.

### IM, learning and companionship

Use dsh-im's documented Feishu/Lark text external-consumer mode as the first
native-control fixture. It is a public integration seam, not the final channel
coverage boundary. The JS companion holds the consumer lease and exchanges
events/delivery with native services. It must establish exclusive consumer mode
before enabling ingress and must not fall back to a DSH loop on bridge failure.

Verified private-channel bindings may share explicitly selected memory scope
with desktop; group contexts are distinct by default. Remote Stop/approval events
bind the acting principal and exact request/run revision. Missing remote controls
fall back to a durable desktop decision, never automatic approval.

Native scheduling and companionship decide when to initiate contact. Destination
enablement is separate from ordinary inbound replies. Existing Off/mute choices
remain; define per-destination hours, frequency, snooze and stale-source checks.
Replace desktop-foreground assumptions only in the channel-aware policy, not by
disabling presence checks globally. Learning follows eligible committed input,
with source provenance and no duplicate extraction on transport retries.

The initial always-listening scope is an enabled local host while open or in its
supported tray mode. Quit ends owned listeners; startup recovery is inert until
policy permits service resumption. No OS service, cloud relay, wake-from-sleep or
operation while the machine is off is implied.

The first Windows connector mounts the reviewed global dsh-im 5.7.0 host with a
profile-owned Feishu or Lark configuration and a vault-backed app secret. The
profile is configured for exclusive intake before the worker mounts the plugin.
The companion uses the package's public same-host text service. The service
negotiates capabilities for each authenticated bot. Management routes stay
local to the installation until a reviewed client surface can use them.

Schema 62 persists original normalized ingress with the native queue, and the
checked reply intent with a final saved response. Stable message IDs conflict
on changed text or route. Platform acknowledgement is recorded separately from
the native reply. A confirmed pre-send unavailability can retry transport with
bounded backoff. Interrupted or ambiguous attempts wait for review.

Explicit private text Stop binds the acting principal, the quoted original
message and the exact run. Pending questions remain answerable in Dolores.
The first connector accepts text and declines unsupported rich decisions.
Group or unknown principals use isolated chats and memory. A later private
memory link change cuts off the earlier model context while retaining evidence.
The checked proactive route is explicitly selected for one active check-in
destination or an individual schedule. The store rechecks that selection and
its source before dispatch.

### History and UI

Prefer DSH session ZIPs and documented Codex paginated reads. Keep raw records,
unknown events, branches, compaction boundaries and missing-resource markers.
Import is inert and idempotent. Continue with Dolores creates a linked native
branch with inspectable context omissions; it does not recreate old processes,
permissions, credentials or hidden provider state. Neutral export is in scope;
lossless reverse-native import and live bidirectional sync are not first-release
claims.

SQLite schema 61 stores immutable snapshots keyed by reader format and source
digest. Each snapshot retains original bytes, normalized per-stream item IDs,
links and resource availability. Preview commits the copy without adding it to
search. Publish indexes user, assistant and tool text in the same transaction
that makes the copy visible. The native session store only receives a draft when
the user creates a continuation. The branch link protects its snapshot from
removal.

The file readers accept canonical DSH v4 session ZIPs and Codex rollout JSONL
with session metadata. A DSH archive can expand to at most 128 MiB and may
contain up to 4,096 entries. Files are inspected in memory and never extracted
to their source paths. Source snapshots are capped at 64 MiB and 50,000
projected records. An unsupported DSH schema retains the original archive
with a diagnostic.

The Codex v2 client connects to an existing local app-server over a loopback
WebSocket. The client lists threads from the state DB, reads source metadata,
then pages turns and items for the selected thread. Legacy turns require the
full item view. The client stores complete response pages as checkpoints and
resumes only after verifying the source anchor. Partial captures stay outside
the searchable archive. Pause, restart and process exit preserve prior saved
snapshots. The source API supplies opaque cursors, and the reader stops at
repeated cursors, changed metadata, request limits or the capture deadline.

Dolores retains ordinary navigation/chat/composer/history and reachable Stop.
Embedded React panels/renderers use a versioned authenticated bridge bound to
their installation/session; stale pages cannot act on a newly selected chat.
Support GenUI's public embed path and generic DSH slots/client services, rather
than special-casing only one renderer. Browser grants, filesystem/account access
and model actions remain distinct from merely displaying an artifact.
Follow [UI.md](../UI.md), including light/dark/compact layout, IME, keyboard focus,
draft preservation and concise recovery messages.

The Windows runner hosts one private WebView2 controller at a time. It maps an
HTTPS virtual host to the verified local runtime assets and checks the source
page on each message. Navigation, new windows, external resources, permission
prompts and downloads are blocked at the browser boundary. Closing the panel
releases the controller and revokes the native binding. [WebView2 security guidance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security)

The published GenUI 0.15.0 embed renders closed `dsh-ui` fences from saved assistant
replies. SQLite schema 63 stores supported interaction state against the owning
message, fence index and content digest. The original reply retains its exact
specification and resource references. Secret fields are excluded from the
saved state. An explicit native confirmation submits a declared action through
the bounded native queue. A repeated interaction ID resolves to the existing queue
record. Installation and thread-policy changes invalidate the corresponding
panel binding.

The shared client runtime exposes a `settings.section` slot, locale and
read-only RPC. The unchanged dsh-im 5.7.0 settings entry consumes this slot
through the staged client bundle. The host projects only the owning installation's
Feishu/Lark status. Native settings own connector changes. Other client services
return unavailable, and GenUI business actions use native turns subject to the
normal tool policy.

## Gates and coverage

No additional broad research is needed before HC00. Its executable probes must
resolve JS/native consistency, actual component/version composition, protocol
reentrancy and Windows lifecycle/packaging feasibility. A failed probe revises the
design and blocks dependent batches; it does not justify substituting a full
foreign engine or dropping the difficult behavior from acceptance.

The first useful release covers native ownership, portable skill bundles,
source-preserving import, generic DSH service families, one real IM path and web
rendering. Broader ecosystem qualification includes DS Bot's difficult APIs and
previously unused independent plugins. An open required sample/API gate keeps its
batch and the full umbrella incomplete; earlier slices may be delivered with
their narrower support matrix.

Existing [EH10](../plans/everyday-harness/eh10.md) remains pending. HC qualification
must preserve relevant existing gates and cannot certify the old umbrella by
inference. New feature contracts/qualification are updated when implementation
changes behavior; planning does not rewrite them as already delivered.

The requested IM scope reopens channel-bound conversation input and decisions
under HC05. H21 remains excluded from the existing EH plan; a general remote
supervision application/control plane is not added to this track.

Out of initial scope: a hosted plugin marketplace, proprietary Codex account/app
parity, replacing Dolores with a foreign UI/loop, universal future-plugin claims,
non-Windows qualification, unattended self-modification, model-weight training
and guaranteed subjective companionship improvement. Repository/package-source
installation is included without operating a marketplace.
