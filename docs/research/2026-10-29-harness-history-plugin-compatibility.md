# Codex and DeepSeek Harness compatibility for Dolores

Research date: 2026-10-29. Status: architectural recommendation, not implemented
compatibility or a qualification result. Requested targets are chat-history
migration and existing/future plugins. Superpowers for Codex and dsh-im,
dsh-genui and ds-bot for DeepSeek Harness (DSH) are representative acceptance
cases, not a closed list of plugins to rewrite.

Planning now follows the [selected target contracts](../design/harness-compatibility.md)
and [HC batch index](../plans/harness-compatibility/README.md). This note retains
source evidence and rationale; its proposed sequence below is not the current
implementation checklist or an acceptance claim.

## Assessment

This is feasible as a layered compatibility product. JavaScript/TypeScript does
not require rewriting Dolores in that language: an external JavaScript runtime
can execute plugins while Rust owns the desktop integration. The expensive part
is reproducing the services, lifecycle, conversation semantics and UI environment
that a plugin expects from its original host.

The product requirement is native conversation ownership: Dolores controls
identity, context, memory and learning, turn admission, tools, scheduling and
companionship across desktop and IM. A polished Dolores UI over a foreign agent
loop does not satisfy that requirement. UI reuse and execution ownership are
independent decisions.

Ownership does not require every subsystem to be reimplemented in Rust. Dolores
can adopt upstream JS session, projection, tool and lifecycle components as part
of its own implementation. The boundary is one governed conversation system,
not the source language or authorship of each component.

Recommend three complementary surfaces:

1. Import conversations into a versioned, source-preserving archive and offer
   **Continue with Dolores** as a new branch using Dolores's own engine.
2. Install portable skill/plugin bundles into Dolores's own managed collection.
   Superpowers is the first concrete target.
3. Build a reusable DSH-compatible extension host: retain real JavaScript/Cordis
   loading and lifecycle machinery, implement supported DSH services over Dolores
   ownership, and allow unchanged plugin packages within that API/version scope.
   Embed plugin web surfaces where useful. Add missing service families once for
   all their consumers rather than rewriting each newly desired plugin.

The user's Codex requirement primarily concerns skill management. A full Codex
engine backend is therefore optional interoperability, not part of the native
companion path. A complete DSH engine backend is also a possible separate feature,
but is not the recommended solution to native plugin compatibility. General
compatibility is an ongoing versioned API commitment; the first named plugins
exercise that design without defining its eventual scope.

## Dolores baseline

Inspected the main checkout at `4ae75a2` with an initially clean worktree. Older
notes about isolated Codex compatibility work are superseded by the integrated
implementation in this checkout.

| Existing surface | Reusable foundation | Remaining work for this request |
| --- | --- | --- |
| Codex setup compatibility | Profile/project discovery, instructions, skills, configured stdio MCP and a synchronous command-hook subset | Plugin package/catalog resolution and lifecycle; chat import; broader host APIs |
| Source and packaged skills | Source discovery, exact selected snapshots, resources, enable/disable, ZIP install and retained versions | Multi-skill bundle identity, repository/catalog sources, atomic bundle update/removal and tool-capability mapping |
| SQLite conversations | Messages, attachment references, per-turn metadata, branches and durable run evidence | Foreign identities/events, migration receipts, source snapshots and a normalized external timeline |
| Rust tools and registry | Typed preparation/invocation, cancellation, dependency metadata and pinned registrations | Executable JS hosting and DSH-facing services connected to native conversation ownership |
| Flutter UI | History, run controls, approvals, settings and native shell | Shared native event presentation and web rendering for plugin UI contributions |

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
| dsh-im | `@xmanrui/dsh-im` 5.7.0, `e278ac7da82384e6e21d907c606db6545fdc1d1e` | First prove native control through its external-consumer API; broaden generic session/channel services for other modes |
| ds-bot | `ds-bot` 0.2.3, `4a7b55069ad300eae8be42a74f31bc170b40ead7` | Advanced compatibility test for multi-session workflows, state and UI under Dolores ownership |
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

### IM and DS Bot: services to preserve under native ownership

dsh-im requires connection, credential and gateway services, then session and
workspace controllers. Its public host service covers inbound messages, checked
history, delivery and targets. Its documented `dshImClient` v1 lets a custom React
shell render the management panel, but still requires its host RPC and lifetime.
It already integrates DS Bot through the same host's `/api/bot` route. A faithful
compatibility host must preserve such plugin-to-plugin composition. Running the
full original DSH profile preserves it more directly, but also delegates native
conversation control and therefore does not meet the companion requirement.
[Host](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/plugin-src/host/index.mjs#L32),
[panel integration](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/docs/client-integration.md),
[DS Bot adapter](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/plugin-src/host/ds-bot-client.mjs#L20)

There is a narrower public path for a first native-control proof. dsh-im documents
`consumerMode: external-consumer` and the host-only `dshIm.consumeInbound`
service for Feishu/Lark text. The consumer owns its durable store and decides
when to wake its agent. Native DSH session handling, cards and slash commands
are disabled in that mode; loss of the consumer fails closed. Checked reply/send
operations provide outgoing delivery. The runtime sets its native bridge to
null and forwards incoming events exclusively to the external consumer.
[External-consumer contract](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/PROACTIVE_DELIVERY.en.md#L399),
[runtime implementation](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/src/channels/feishu/feishu-runtime.mjs#L369)

This service is in-process Cordis, so a small companion JS bridge must forward
events to Dolores and invoke delivery methods. Returning `accepted: true` requires
durable application acceptance, not a volatile IPC queue. Qualify startup before
enabling a channel so it cannot temporarily use standalone conversation handling.
The current public slice is Feishu/Lark text only; media and other channels need
additional APIs. It is an early proof of native ownership and service reuse, not
a substitute for general plugin compatibility or an assertion that every channel
already exposes this mode.
[Consumer implementation](https://github.com/xmanrui/dsh-im/blob/e278ac7da82384e6e21d907c606db6545fdc1d1e/plugin-src/host/delivery-service.mjs#L498)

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

For native compatibility, bot workflows may request child sessions, handoffs,
memory operations and future turns through implemented host services. Dolores
must admit and record those operations. Mirroring the completed transcripts of
an independently running DS Bot loop would not provide that control. Supporting
unchanged DS Bot is consequently a demanding test of generic host services, not
an early promise or a recommendation to rewrite only this plugin.

Its difficult requirements are concrete: DS Bot replaces compaction methods,
issues auxiliary model streams, synthesizes tool calls for group routing, and
stores its own bot/memory files. A generic host needs context-policy hooks,
attributed auxiliary model jobs, stream middleware and namespaced plugin storage.
Synthetic tool calls still pass native dispatch checks; plugin memory can propose
context without silently replacing the host's memory policy. Its optional
`schedule` service can be implemented over Dolores schedules and native admission.
These are shared API families to implement and test, not evidence that unchanged
DS Bot already works with a different driver.
[Context interception](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/src/host/parts.js#L280),
[auxiliary model work](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/src/host/memory.js#L1242),
[group stream middleware](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/src/host/groups.js#L987),
[scheduling service](https://github.com/Fei2411/DS-Bot/blob/4a7b55069ad300eae8be42a74f31bc170b40ead7/ds-bot/src/host/schedules.js#L71)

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

These SDK findings describe the alternative foreign-engine route. The native
compatibility host must implement cancellation through Dolores's own run owner;
it should not start the DSH agent loop merely to obtain SDK controls.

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
    UI[Dolores Flutter desktop] --> Host[Dolores conversation host]
    IM[IM channels] <--> Plugins[Installed DSH plugins]
    Plugins <--> Compat[JavaScript and Cordis compatibility host]
    Compat <--> Services[DSH service adapters]
    Services <--> Host
    Host --> Native[Native turn lifecycle and tools]
    Host <--> State[History, memory and learning]
    Initiative[Dolores scheduling and companionship] --> Host
    Host --> Outbox[Durable delivery outbox]
    Outbox --> Services
    UI --> Web[Embedded plugin web surfaces]
    Web <--> Compat
```

Keep Flutter and Rust. Extract a channel-neutral conversation application service
from the existing host turn lifecycle. Desktop, IM, scheduled work and plugin
requests enter that service with explicit source identity and authority. They
share durable conversation state and the appropriate memory scope. Plugin-owned
configuration/state may remain in its own namespace, but cannot become a second
authoritative conversation or memory system without an explicit host contract.

The existing `Command::Start` boundary reserves a run and performs native setup,
execution, durable save, cleanup and post-turn learning. Scheduling already
dispatches through it. Calling `dolores_core::run_agent` directly from an IM bridge
would bypass important surrounding behavior. Existing companionship is a separate
bounded host path with in-app/foreground presence assumptions; channel-aware
initiative needs an explicit policy and delivery extension.
[Native host](../../crates/dolores-flutter-bridge/src/lib.rs),
[scheduled dispatch](../../crates/dolores-flutter-bridge/src/scheduling.rs),
[automatic memory](../../crates/dolores-flutter-bridge/src/automatic_memory.rs),
[companionship](../design/companionship.md)

### Generic compatibility rather than a collection of ports

Use actual JavaScript module execution, Cordis dependency injection, plugin
configuration and disposal machinery. Supply versioned DSH-facing services backed
by Dolores. A new plugin using already implemented services should install without
new Dolores code. A new service requirement should produce a precise unsupported
capability report and, when adopted, one generic adapter useful to other plugins.

DSH exposes an explicit `AgentFactory` in its agent service so consumers need not
depend on the stock agent-loop package. `AgentRegistry.setFactory` registers one
factory and rejects a second. A Dolores-backed factory is therefore a concrete
generic integration seam: it must implement creation/resume, inbox, streaming,
cancel/idle, ownership and teardown behavior while routing admitted work through
the native coordinator. Reusing the plugin host need not start the stock loop.
[Factory contract](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/agent/src/index.ts#L169),
[registration](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/agent/src/index.ts#L372)

A thin asynchronous proxy cannot replace the whole host. Synchronous session and
agent operations, event ordering and immediately updated projections are part of
the behavior plugins observe. `Session.append` accepts and publishes an event
synchronously while persistence completes through flush barriers; observer
failure cannot roll that accepted append back. Keep original JS objects,
registries, reducers and event dispatch where possible. Cross to Rust at deliberate
asynchronous execution/persistence boundaries and retain one accepted event
sequence. Do not confuse synchronous acceptance with durable acknowledgement to
an external channel.
[Agent runtime APIs](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/agent/src/runtime-types.ts#L190),
[append semantics](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/session/src/index.ts#L764),
[projections](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/session/session-projection/README.md#L32)

Cordis distinguishes synchronous, ordered, concurrent and waterfall hook modes.
Emitting a similar-looking notification after a native operation has finished is
not equivalent to running a hook that can alter or reject that operation. The
official tool and model registries offer useful routing seams, but preserving
their behavior requires conformance tests, including failure and reentrancy.
[Event modes](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/docs/cordis-api/events.md#L193),
[tool guard](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/tools/src/index.ts#L369),
[model service](https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/llm/llm/README.md#L28)

| API family | Compatibility behavior | Dolores ownership |
| --- | --- | --- |
| Plugins, configuration and lifecycle | Original entrypoints, dependencies, activation and disposal | Installation identity, version and service lifetime |
| Tools and contextual contributions | Original schemas, registration and supported hooks | Validation, context assembly, approvals, budgets and dispatch |
| Sessions, agents and events | DSH-facing identities, inbox operations, notifications and projections | Canonical events, turn admission, cancellation and durable completion |
| Model and workflow services | Explicit model requests, child tasks and handoffs where supported | Account/model access, usage accounting, context policy and run ancestry |
| Memory and scheduled work | Compatible operations or explicit unsupported status | Native scopes, provenance, learning policy and initiative admission |
| Channels and delivery | Incoming events, account capabilities and checked outgoing operations | Verified user/chat mapping, deduplication, saved intent and delivery recovery |
| Client slots and rendering | Supported React/web host contracts | Dolores navigation and authenticated bridge; embedded UI does not own turns |

Full control means host authority and continuity, not that extensions are forbidden
from contributing context or workflows. An extension may propose or carry out an
admitted workflow through the host interfaces. Unrestricted replacement of the
owning loop, direct provider calls outside accounting, or independent automatic
turn replay is not equivalent to native support. A plugin that requires behavior
in conflict with those invariants must remain unsupported or run in a separately
disclosed foreign-engine mode. Do not silently weaken the invariants to label it
compatible.

Compatibility must be stated by supported DSH versions and API families, with
real plugin fixtures. Dependency declarations help inspection but cannot reveal
every dynamic access in arbitrary JS. Detect missing services at activation and
unsupported operations at runtime; preserve errors and partial results. Plugins
using private internals, native dependencies or assumptions outside the declared
surface need separate qualification. No source survey supports a percentage of
the whole ecosystem working unchanged.

Build differential contract fixtures against a pinned upstream host and the
Dolores compatibility host: compare registration/disposal, synchronous visible
state, hook ordering, tool/model events, flush failures, cancellation and restart.
Use deterministic providers and synthetic histories. Keep shared upstream
components close to their versions, test upgrades deliberately, and qualify new
plugins through the same capability inventory. A successful test of one plugin
is evidence for its tested paths, not proof of an entire API family.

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
more complex plugin panels can use supported client slots over the same native
host. Loading JavaScript in a Node process does not render a browser component,
and a WebView alone does not implement the DSH client services it imports. A
moderate UI-reuse approach can still preserve full native conversation ownership.

Desktop and verified private IM identities can share relevant memories while
retaining channel/conversation boundaries. Group destinations need their own
sharing scope. Incoming events must be durably stored before acknowledgement;
native replies must be committed before delivery. Failed sends retry delivery,
not the model turn. Proactive messages originate from Dolores's own scheduler or
companionship policy, including user-selected destination, frequency and quiet
periods. A connector transports the decision; it does not decide independently
when Dolores should contact someone.

Learning here means retained memories, preferences, skills and evaluated behavior
changes through native mechanisms, not automatic model-weight training or a
guarantee of improvement. IM events must reach the same relevant post-turn
learning path as desktop events. Always-available IM also needs an active local
host or a separately designed background/remote deployment; a messaging account
alone cannot execute Dolores while its host is stopped.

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
roadmap. A useful first subset can be bounded, while future ecosystem support is
a continuing platform-compatibility commitment. The examples are conformance
cases for shared interfaces, not an allowlist defining the final product.

| Order | Deliverable | Evidence required to proceed |
| --- | --- | --- |
| 1 | Channel-neutral native conversation host | Desktop and synthetic IM enter the same turn lifecycle; shared scoped memory, durable replies, Stop, learning and outbox recovery remain native |
| 2 | Versioned JS/Cordis host and first generic service families | Load unchanged packages with tools/context/lifecycle needs; validate ordering, cancellation, missing services and dependency removal with several independent plugins |
| 3 | dsh-im external-consumer proof plus native initiative | Feishu/Lark text fixture reaches native memory and reply; durable acceptance, duplicate events, consumer loss, startup and delivery recovery; later explicit real-channel validation |
| 4 | Sessions, projections, workflows and client services | Broaden unchanged-plugin coverage; use DS Bot as a demanding test of admitted child turns, groups, state, memory, restart and UI, without independent DSH-loop execution |
| Parallel | Superpowers bundle management, history import and GenUI | Pin bundle updates/resources; retain foreign archive evidence without replay; render and interact with GenUI through native chat ownership |

For Superpowers, reuse existing single-skill resource/version machinery behind a
new bundle owner; do not squeeze a whole repository into the current one-skill ZIP
contract or raise limits without measuring the selected package. The existing
skill selection limit and capability inventory also need checking against the
actual Superpowers workflow. Preserve upstream skill content and supply a
separate versioned Dolores adaptation where names or tool semantics differ.

Prefer reusable upstream DSH infrastructure and explicit service replacements
over plugin-specific forks. Use capability/version negotiation, conformance
fixtures and deliberate updates. Test both the representative plugin combination
and unrelated plugins that consume the same API families. That is the evidence
that the layer is reusable. Independently selecting the newest version of every
package does not establish interoperability.

Do not start by rewriting Dolores in Electron, recompiling arbitrary plugins to
Wasm, or promising lossless bidirectional session resume. Retain native Rust and
Flutter while adding a channel-neutral conversation host, a richer event/state
contract, package management, and a versioned DSH-compatible JS/web extension
environment. Implement service coverage progressively without redefining the
goal as only the first few plugins.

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
