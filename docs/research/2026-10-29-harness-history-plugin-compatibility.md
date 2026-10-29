# Codex and DeepSeek Harness compatibility for Dolores

Research date: 2026-10-29. Status: architectural recommendation, not implemented
compatibility or a qualification result. Requested targets are chat-history
migration and existing plugins, specifically Superpowers for Codex and dsh-im,
dsh-genui and ds-bot for DeepSeek Harness (DSH).

## Assessment

This is feasible as a layered compatibility product. JavaScript/TypeScript does
not require rewriting Dolores in that language: an external JavaScript runtime
can execute plugins while Rust owns the desktop integration. The expensive part
is reproducing the services, lifecycle, conversation semantics and UI environment
that a plugin expects from its original host.

Recommend three complementary surfaces:

1. Import conversations into a versioned, source-preserving archive and offer
   **Continue with Dolores** as a new branch using Dolores's own engine.
2. Install portable skill/plugin bundles into Dolores's own managed collection.
   Superpowers is the first concrete target.
3. Embed GenUI's public renderer directly, and host the real DSH runtime for
   dsh-im and ds-bot, which need its session and application services. Show those
   conversations and plugin surfaces inside Dolores, with the executing engine
   identified. Add other native DSH adapters when they provide a concrete benefit.

The user's Codex requirement primarily concerns skill management. A full Codex
engine backend is therefore an optional later capability, not a prerequisite for
the first useful release. DSH's selected plugins determine a broader runtime/UI
boundary than a generic tool plugin does.

## Dolores baseline

Inspected the main checkout at `4ae75a2` with an initially clean worktree. Older
notes about isolated Codex compatibility work are superseded by the integrated
implementation in this checkout.

| Existing surface | Reusable foundation | Remaining work for this request |
| --- | --- | --- |
| Codex setup compatibility | Profile/project discovery, instructions, skills, configured stdio MCP and a synchronous command-hook subset | Plugin package/catalog resolution and lifecycle; chat import; broader host APIs |
| Source and packaged skills | Source discovery, exact selected snapshots, resources, enable/disable, ZIP install and retained versions | Multi-skill bundle identity, repository/catalog sources, atomic bundle update/removal and tool-capability mapping |
| SQLite conversations | Messages, attachment references, per-turn metadata, branches and durable run evidence | Foreign identities/events, migration receipts, source snapshots and a normalized external timeline |
| Rust tools and registry | Typed preparation/invocation, cancellation, dependency metadata and pinned registrations | Executable JS plugin hosting and a backend interface for a whole foreign agent loop |
| Flutter UI | History, run controls, approvals, settings and native shell | External backend event projection and web rendering for foreign UI contributions |

Owning sources: [Codex setup](../design/codex-compatibility.md),
[skills](../design/project-skills.md),
[extension registry](../design/extension-registry.md),
[ToolPlugin](../../crates/dolores-core/src/agent.rs),
[registry implementation](../../crates/dolores-core/src/registry.rs),
[stored messages](../../crates/dolores-core/src/lib.rs), and
[conversation export](../../crates/dolores-store-sqlite/src/history.rs).

The current ZIP reader expects one `SKILL.md` at the archive root and an optional
`dolores-package.json`; a repository containing many skills is not that format.
The extension registry explicitly identifies itself as metadata/compiled
registration rather than an executable module loader. These are specific gaps,
not reasons to discard the existing implementation.
[ZIP reader](../../crates/dolores-flutter-bridge/src/skill_packages.rs)

## Upstream baselines and the requested plugins

These are inspected source versions, not a jointly tested compatibility matrix
or a claim about the user's installed versions. Documentation was checked on
the research date. Version-pinned links below own the implementation claims.

| Target | Inspected source | Recommended integration |
| --- | --- | --- |
| Superpowers | Author version 7.0.1, `2ce8aa15d05bd57213e6f746f953aafb7ded7a8b`; official marketplace copy independently reports 6.3.0 | Native multi-skill bundle support |
| dsh-genui | `@changfenhuang/dsh-genui` 0.15.0, `815e2e5701f5b6eb4ebcc072ec20ed76ed5b2073` | Native Dolores engine with embedded GenUI renderer; full DSH plugin mode optional |
| dsh-im | `@xmanrui/dsh-im` 5.7.0, `e278ac7da82384e6e21d907c606db6545fdc1d1e` | Managed DSH runtime with its existing channel and management services |
| ds-bot | `ds-bot` 0.2.3, `4a7b55069ad300eae8be42a74f31bc170b40ead7` | Same DSH profile as IM, initially retaining its web UI |
| DSH runtime | Development revision `f3803c96974ad4a94195fb97e5c637e9c2a3afe3`, root version 0.2.2-alpha.2 | Candidate runtime baseline; select a version supported by the actual plugin set |
| Codex | Local CLI 0.164.0-alpha.11.1, generated App Server schemas plus current official docs | History APIs now; full engine backend optional later |

Manifest sources: [Superpowers author](https://github.com/obra/superpowers/blob/2ce8aa15d05bd57213e6f746f953aafb7ded7a8b/.codex-plugin/plugin.json),
[marketplace copy, mutable](https://github.com/openai/plugins/blob/main/plugins/superpowers/.codex-plugin/plugin.json),
[GenUI](https://github.com/omdsh-dev/dsh-genui/blob/815e2e5701f5b6eb4ebcc072ec20ed76ed5b2073/package.json),
[IM](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/package.json),
[Bot](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/package.json),
[DSH](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/package.json).
GenUI's older package name was `@omdsh-dev/dsh-genui`. The three inspected plugin
manifests declare MIT, MIT and Apache-2.0 respectively; redistribution still
requires checking the actual shipped dependencies and notices.

### Superpowers: the smallest useful plugin-management target

The Codex manifest selects `./skills/`, explicitly sets `hooks: {}`, and declares
no MCP or app dependency. The current author README documents marketplace
installation through Codex's plugin UI; older clone/symlink instructions are not
the current documented route. Bundle management can therefore deliver this target
without an embedded Codex engine or JavaScript host.
[Manifest](https://github.com/obra/superpowers/blob/2ce8aa15d05bd57213e6f746f953aafb7ded7a8b/.codex-plugin/plugin.json),
[installation](https://github.com/obra/superpowers/blob/2ce8aa15d05bd57213e6f746f953aafb7ded7a8b/README.md)

Loading the files is only the first acceptance step. Superpowers uses namespaced
skill references, relative resources, workflow selection and bundled scripts.
Its Codex adaptation expects actual tool capabilities; its subagent workflow
provides an inline execution route when subagents are unavailable. Dolores should
provide its own capability mapping, preserve package-relative paths and resolve
names such as `superpowers:brainstorming` to a pinned skill. Test the ordinary
workflow separately from optional subagent/script features, including Windows
shell availability. Do not enable the repository's generic Claude-oriented hooks
when the selected Codex manifest explicitly declares none.
[Entry skill](https://github.com/obra/superpowers/blob/2ce8aa15d05bd57213e6f746f953aafb7ded7a8b/skills/using-superpowers/SKILL.md),
[tool mapping](https://github.com/obra/superpowers/blob/2ce8aa15d05bd57213e6f746f953aafb7ded7a8b/skills/using-superpowers/references/codex-tools.md),
[subagent workflow](https://github.com/obra/superpowers/blob/2ce8aa15d05bd57213e6f746f953aafb7ded7a8b/skills/subagent-driven-development/SKILL.md)

General Codex package support must account for both current portable root
`plugin.json`/`mcp.json` packages and the `.codex-plugin/plugin.json` fallback,
including documented precedence and OpenAI-specific extensions. Skills may
depend on external tools; registered app connectors need independently supported
services/authentication. For example, OpenAI's own cross-harness developer plugin
retains portable skills/MCP while omitting its Codex-specific Platform connector.
That is evidence for component-level compatibility, not universal portability.
[Package contract](https://developers.openai.com/plugins/build/plugins),
[skill contract](https://developers.openai.com/plugins/build/skills),
[first-party adaptation](https://developers.openai.com/learn/developers-codex-plugin)

### GenUI: an existing independent rendering seam

The current package exports `./embed` specifically for hosts without the DSH
plugin runtime. It exposes `GenuiBlock`, an action context, validation, asset
configuration and standalone artifact helpers. This is a much smaller boundary
than reproducing the whole DSH client.
[Public embed entry](https://github.com/omdsh-dev/dsh-genui/blob/815e2e5701f5b6eb4ebcc072ec20ed76ed5b2073/src/client/embed.ts),
[action context](https://github.com/omdsh-dev/dsh-genui/blob/815e2e5701f5b6eb4ebcc072ec20ed76ed5b2073/src/client/action-context.ts)

A native Dolores integration can bundle that React renderer inside a WebView,
store the original UI specification and interaction state as an artifact, and
route an action to its owning chat. The full DSH plugin additionally contributes
prompt/tool/skill and asset services; those need a Dolores adapter if used without
DSH. Rendering alone does not supply them. Preserve interactive artifacts when
importing history, with a readable fallback for unsupported versions.
[Host contribution](https://github.com/omdsh-dev/dsh-genui/blob/815e2e5701f5b6eb4ebcc072ec20ed76ed5b2073/src/plugin/index.ts#L216),
[client integration](https://github.com/omdsh-dev/dsh-genui/blob/815e2e5701f5b6eb4ebcc072ec20ed76ed5b2073/src/client/index.tsx)

### IM and DS Bot: preserve the original service environment

dsh-im requires connection, credential and gateway services, then session and
workspace controllers. Its public host service covers inbound messages, checked
history, delivery and targets. Its documented `dshImClient` v1 lets a custom React
shell render the management panel, but still requires its host RPC and lifetime.
It already integrates DS Bot through the same host's `/api/bot` route. Running
both in one compatible DSH profile preserves that existing composition.
[Host](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/plugin-src/host/index.mjs#L32),
[panel integration](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/docs/client-integration.md),
[DS Bot adapter](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/plugin-src/host/ds-bot-client.mjs#L20)

The installable `ds-bot` plugin depends on DSH model, tool, prompt, session,
workspace and connection services. Its web client expects the session and
conversation UI, slots, theme and layout. Bot identities, groups and memory also
have state beyond a chat transcript. The same repository contains a separate
desktop app which already boots pinned DSH 0.2.1-rc.2 through `profile-boot`, with
its own data/profile and web frontend. That is a concrete precedent for hosting
DSH, not a verified Dolores integration or proof that all newer versions match.
[Plugin host](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/index.js#L43),
[plugin client](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/src/client/index.js#L46),
[desktop architecture](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/app/README.md),
[runtime boot](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/app/src/host.mjs)

DS Bot can automatically resume interrupted turns when its host starts. Read an
archive through an inert importer; do not boot this plugin over copied live state
just to browse old messages. Operational team migration is a separate step that
must account for bot/team state, workspaces and connection setup.
[Restart behavior](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/src/host/resume.js#L386)

## Verified history and runtime entry points

**Codex:** current App Server documentation provides `thread/list`, metadata
reads, `thread/turns/list` and `thread/items/list` pagination, native resume and
fork. New local threads use paginated history by default, so a parser targeting
only old rollout JSONL files is not a sufficient long-term strategy. Generated
schemas from the inspected local binary mark `thread/resume.history` unstable
and intended for Codex Cloud; it is not a general reverse-import contract.
Prefer the documented read APIs and versioned offline readers for supported
legacy formats. App Server operation should be explicit and separated from
plugin activation; no server was started against private history in this research.
[App Server](https://learn.chatgpt.com/docs/app-server)

**DSH:** its session log is versioned, append-only and projected into model
history; the inspected source uses format 4 and compressed `.jsonl.zstd`
persistence. Compaction and plugin records have semantics beyond message text.
The existing session ZIP export is the best initial input: canonical JSONL plus
descendant logs and declared media/files. Markdown export omits substantial
content. Even the ZIP is not a complete backup of arbitrary plugin state.
[Session event types](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/session/src/types.ts#L438),
[persistence](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/docs/subsystems/persistence.md),
[export contents and omissions](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/session-query/session-log-export/README.md)

DSH's official SDK offers a stdio JSON-RPC runtime bridge, prompt admission,
events/status, native resume and forwarded questions/approvals. It does not
provide per-session cancellation/close in the inspected version. A custom driver
can expose the core agent's cancellation and idle/disposal lifecycle. Killing a
shared runtime is too coarse for Stop when IM and other sessions remain active.
[SDK contract and limitation](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/sdk/server/README.md),
[request map](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/sdk/protocol/src/types.ts#L167),
[agent cancellation](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/agent/src/runtime-types.ts#L205)

DSH uses Cordis service/plugin lifetimes and React client slots. Its source
runtime declares Node >=24.9.0; a packaged CLI runtime is also documented for
Windows x64. Decide distribution after checking actual package requirements,
native dependencies and the custom driver's needs; packaged runtime availability
alone does not establish compatibility of these three plugins.
[Architecture](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/docs/architecture.md),
[slots](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/docs/subsystems/slots.md),
[packaged runtime](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/python/sdk-runtime/README.md)

## Conversation migration contract

Three user-visible operations should have distinct meanings:

| Operation | What the user gets | What it does not establish |
| --- | --- | --- |
| Import history | Searchable/renderable archived conversation with original identity and available artifacts | A running foreign task or a recreated environment |
| Continue with Dolores | A new Dolores branch initialized from selected historical context and a handoff record | The same model state, hidden reasoning, old permissions, processes or exact agent behavior |
| Open with original engine | A link to a supported native session, continued through that harness's runtime | Portability of proprietary account services or equivalence to Dolores's own engine |

Start with inbound migration from both harnesses and a documented neutral export.
Outbound creation of fully native Codex/DSH sessions requires a supported importer
or a separately tested adapter. A neutral export is not a promise of lossless
round trips into every upstream version. Incremental import can follow; two-way
live synchronization should be a separate feature because edits, deletion,
branching and two concurrent writers introduce conflict semantics.

### Storage and normalization

Add records beside existing tables instead of changing every native message:

- An import batch binds source harness/version, source instance, session ID,
  snapshot digest, importer version, progress and outcome.
- A foreign-session map binds that identity to a Dolores archive/branch. Source
  IDs are namespaced; importing the same stable snapshot twice is idempotent.
- Ordered foreign events retain the source payload and event identity. Unknown
  event types remain available as opaque data with an unsupported-render notice.
- A normalized timeline projects messages, public reasoning summaries, tool
  calls/results, artifacts, branches, interruptions and compaction boundaries.
  Keep source timestamps distinct from local import/commit timestamps.
- Artifacts retain hashes, media types, original references and availability.
  Copy selected available bytes into owned storage; a missing file or remote
  reference stays explicitly unavailable instead of disappearing from the record.
- A continuation record binds the chosen branch/head, selected source range,
  context omissions, handoff summary and the new engine/model/workspace choice.

Keep the source snapshot separate from its display and model-context projections.
Archive opaque provider state without trying to decode it or feed it to an
unrelated provider. Preserve only reasoning that was actually exported and
visible; migration cannot recover hidden state.

Import must not replay old tool calls, scheduled tasks, hooks or inbound messages.
Historical approvals and system/developer messages are historical evidence, not
new Dolores authority. A source transcript may describe effects that need fresh
inspection before continuation. Plugin installation and authentication remain
separate from importing the conversation that happened to use them.

Prefer an upstream read API or a quiescent export. For filesystem imports,
snapshot a stable log prefix; do not treat a partially written tail as a completed
event. For a source using SQLite/WAL, use its supported backup/export path rather
than copying only the database file. Stage parse/artifacts before transactionally
publishing a batch. Rollback removes only that batch's unreferenced imported
objects and preserves both the original source and later Dolores work.

The existing `StoredMessage` has a local integer ID, role/content, attachments,
optional local save time and typed turn metadata. Do not force arbitrary foreign
events into fabricated native run receipts. Preserve raw foreign events and add
their normalized projection alongside the existing native history model.
[StoredMessage](../../crates/dolores-core/src/lib.rs)

## Proposed host structure

```mermaid
flowchart TB
    UI[Dolores Flutter desktop] --> History[Unified history and import archive]
    UI --> Host[Rust host: ownership, events and controls]
    Host --> Native[Dolores engine]
    Native --> Skills[Managed portable skills and MCP]
    Native --> GenUI[GenUI action and artifact adapter]
    GenUI --> Web
    Host --> DSH[Versioned DSH runtime process]
    DSH --> Plugins[DSH plugins and services]
    UI --> Web[WebView for DSH UI contributions]
    Web --> DSH
    Host -. optional later .-> Codex[Codex App Server]
```

Keep Flutter and Rust. Introduce a whole-engine boundary above `ToolPlugin`:
conceptually `HarnessBackend` with capabilities, create/open session, start turn,
event stream, respond to a pending request, interrupt, history access and close.
It must express unsupported operations instead of assuming every backend has
identical controls. A DSH runtime is not a single tool call wrapped around a
second invisible agent loop.

Each chat has one execution backend at a time. Changing engines creates a linked
branch with a migration receipt; do not swap the agent midway through a turn.
Rust routes native approval/request events to the UI and records their outcomes.
Foreign-runtime policy remains explicitly identified: a bridge cannot promise
Dolores's file/approval enforcement for arbitrary plugin code that bypasses it.

The DSH host should use a versioned runtime and a Dolores-owned profile, plugin
directory and data directory. Native DSH session logs remain its runtime's
authoritative state; Dolores stores identifiers, cursors and display/search
projections. Avoid two independent writers to a live session. A full local
runtime copy or embedded distribution needs dependency/license review; a process
using an installed compatible runtime can be an earlier development route.

### Plugin lifetimes and rendering

Portable skills need no resident JavaScript service. Ordinary tool plugins can
be lazy. Messaging connectors need an explicitly enabled service lifetime that
outlives one model turn, with inbound queueing, channel/session identity and
reconnect state. A task-scoped worker killed at the end of every reply cannot
provide reliable messaging integration.

Define chat Stop, connector disable, backend crash and app Quit separately.
Stopping a reply should not silently disable all messaging; disabling a connector
must prevent new work; uncertain outbound sends must not be blindly retried.
Use source message IDs to deduplicate receipt and maintain an outgoing receipt
state. A local log alone cannot guarantee exactly-once effects at a remote service.

For web UI contributions, reuse a supported web host/renderer in a Windows
WebView2 surface. GenUI's explicit embed API supports a small native adapter;
DS Bot initially warrants its original web surface. Loading JavaScript in a Node process does not render a browser
component, and a WebView alone does not implement the DSH client services that
component imports. Keep the initial integration close to the real DSH client
contract; inspect its actual requirements before attempting a small emulation.

### Package management

Represent an installation as a bundle with origin, ecosystem, exact version,
content identity, license, supported host API range, child skills/services/UI,
dependencies and capability status. Pin active runs to an immutable installed
version. New installs and updates publish atomically; failed updates keep the
last usable version. Removal respects active references and other scopes.

Resolve the selected ecosystem manifest and its precedence rules. Do not activate
every manifest found in a cross-harness repository. Preserve relative resources,
namespaces and bundle ownership; report name collisions instead of silently
shadowing one plugin's skills. Keep installation status distinct from working
capabilities: installed, active, degraded and unsupported mean different things.

Node/Bun/TypeScript execution must match the package's actual requirements;
transpiling TypeScript alone does not implement its host APIs. An out-of-process
host provides crash/lifecycle separation, not a complete filesystem/network
sandbox. Installation scripts and direct native/Node access need an explicit
execution policy. A QuickJS/Wasm replacement is a poor first choice for plugins
that expect Node packages, native dependencies or the browser DOM.

## Recommended sequence and decision gates

These are proposed batches, not elapsed-time estimates or changes to the current
roadmap. The work is a bounded integration program; universal arbitrary-plugin
emulation would instead become a continuing platform-compatibility commitment.

| Order | Deliverable | Evidence required to proceed |
| --- | --- | --- |
| 1 | Superpowers bundle installation and management | Install a pinned source, resolve namespaced skills/resources, exercise a simple workflow, update/rollback, disable/remove without affecting another bundle; distinguish fixture mechanics from model behavior |
| 2 | Source-preserving conversation archive | Import DSH ZIP and Codex paginated fixtures; preserve branches, unknown records and attachments; repeated import is idempotent; continue as a new Dolores branch without replay |
| 3 | GenUI native rendering integration | Real Flutter/WebView rendering of saved UI; one action goes to the correct chat; reopen preserves state; malformed/stale artifacts have a usable fallback |
| 4 | Managed DSH runtime and control bridge | Pin a jointly compatible version set; initialize, stream, questions/approvals, queued input, per-chat Stop, crash and restart; one runtime owns each foreign session |
| 5 | dsh-im plus ds-bot inside that runtime | Simulated inbound route -> bot/group -> captured reply, deduplication and reconnect; two-bot handoff, persistent team state, channel disable, Stop and app Quit; later an explicitly authorized real-channel check |

For batch 1, reuse existing single-skill resource/version machinery behind a
new bundle owner; do not squeeze a whole repository into the current one-skill ZIP
contract or raise limits without measuring the selected package. The existing
skill selection limit and capability inventory also need checking against the
actual Superpowers workflow. Preserve upstream skill content and supply a
separate versioned Dolores adaptation where names or tool semantics differ.

For batch 4, prefer upstream DSH components plus a small maintained driver over
a permanent DSH fork. Its current SDK is a starting point, not a complete control
API. Use capability/version negotiation, conformance fixtures and deliberate
updates. Test this exact IM/Bot/GenUI combination; independently selecting the
newest version of each does not establish that they work together.

Do not start by rewriting Dolores in Electron, recompiling arbitrary plugins to
Wasm, emulating every DSH service, or promising lossless bidirectional session
resume. None is necessary for these concrete targets. Retaining native Rust and
Flutter while adding package management, a richer history model, a web surface
and an optional foreign runtime is the recommended structural change.

## Validation and delivery boundary

This research changes documentation only. It does not install plugins, import
private histories, run model requests or demonstrate rendered/native plugin
compatibility. Implementation should use public or synthetic fixtures first.

Migration acceptance needs repeated import without duplicates; truncated logs;
unknown events; tool pairs; failed/interrupted turns; compaction; branch ancestry;
missing attachments; import failure/rollback; and continuation that does not
execute recorded actions. Full archive retention and context omissions should be
separately inspectable.

Plugin acceptance needs exact-package installation and update rollback, resource
resolution, unsupported capability reporting, permission/request forwarding,
Stop/crash/restart behavior and removal without losing unrelated data. Runtime
startup alone does not establish successful plugin behavior. UI compatibility
requires a real rendered plugin journey; an SDK fixture is insufficient.
