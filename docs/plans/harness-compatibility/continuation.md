# Harness compatibility continuation

Checkpoint requested 2026-11-18 for moving development to another computer.
This is a partial HC02 checkpoint, not a completed batch or release.
The [batch index](README.md) owns status and dependencies; [HC02](hc02.md) owns
its complete acceptance checklist. Start there before implementation resumes.

## Product decisions

Support history migration and reusable Codex/DSH plugin API families, including
future packages. Superpowers, dsh-im, GenUI and DS Bot are representative tests.
Dolores retains its own conversation identity, persona, context, memory, learning,
model/tool authority, scheduling and companionship. IM must enter that same native
lifecycle. The architecture uses a versioned JS/Cordis host and a Dolores-backed
AgentFactory; foreign-loop execution plus transcript mirroring does not satisfy
the selected target. Ordinary navigation/chat remain Dolores's; compatible web
plugin surfaces are embedded when needed. See the
[target contracts](../../design/harness-compatibility.md) and
[protocol](../../design/harness-compatibility-protocol.md).

Use minimal UI following [UI.md](../../UI.md). Resume one completed batch per
English commit. This transfer checkpoint is the explicit exception requested
before HC02 completion. Push only when requested. Preserve unrelated work.

## Delivered and current work

- HC00, `6298eb2`: pinned DSH/Node composition, JS/native feasibility and Windows
  lifecycle probes. Production integration remains separate.
- HC01, `a6fa3e6`: channel-neutral native conversation ownership, durable receipts,
  duplicate protection, Stop/approval ownership and post-turn learning boundaries.
  Also fixes restored Stop drafts disappearing after reopening. Its qualification
  is native/synthetic; real IM and group delivery remain later work.
- HC02 is in progress. This checkpoint adds bundle metadata and immutable storage,
  Codex portable/legacy manifest precedence, inert DSH metadata inspection,
  local/pinned remote acquisition, schema 54 installation records and run pins,
  version/per-skill management and staging recovery. A native read-only
  `read_plugin_skill` tool resolves namespaced skills and relative/sibling resources,
  with an explicit Dolores tool mapping. Desktop/native channel admission,
  planning and child access are wired; schedules/computer-use bundle activation
  remain outside this slice. Settings → Plugins has compact install/details and
  enable/disable/version controls, a fixed action footer and retry-preserved input.
- HC03–HC08 remain planned: production DSH host, history import, IM delivery and
  shared companionship, web/GenUI, advanced workflows/DS Bot and release validation.
  Existing EH10 integrated qualification also remains pending.

Primary owning modules are `plugin_bundles.rs` in core/store/bridge, the bridge's
`plugin_bundles/` directory and Flutter `lib/plugin_bundles.dart`. Integration is in
bridge `conversation.rs`, `registry.rs`, `subagents.rs` and `lib.rs`. Ordinary source
skills and single-skill ZIPs keep their contracts. Bundle declared skill names can
differ from folder names. Global/project bundle namespace collisions refuse
silent shadowing. Active runs hold their original resources across update/disable.
Installation and reading do not execute package scripts or DSH services.

## Resume HC02

1. Inspect status and the affected code. Use CodeGraph first when an index and
   working CLI/tool are available; the previous MCP tool is no longer available
   in this chat. Verify any continuation assumptions against the current source.
2. Complete the visible bounded build plan, owned execution and interrupted-build
   recovery, plus dependency-conflict handling/qualification.
3. Complete explicit cleanup of retained unreferenced content and archives.
   Changed/unknown files and resources pinned by another scope/run must survive.
   Existing staging removal is reviewed and refuses changed inventories.
4. Qualify normal and inline fallback workflows for unchanged Superpowers and the
   independent Build Web Apps bundle. Successful file reads prove resource
   plumbing, not that a model followed those workflows. Qualify optional scripts
   and delegation separately, preserving upstream bytes and native authority.
5. Finish all HC02 failure cases, native management recovery and UI evidence.
   Update owning contracts, changelog and acceptance limits when the batch passes,
   then commit HC02. Continue HC03–HC08 under their existing gates.

Review shutdown/cancellation and lock behavior, bounded reads/result pagination,
run-pin release and dormant resources during this completion work. The checkpoint
contains passing focused checks, not a comprehensive correctness review.

## Reproduce on the new computer

Clone/fetch the repository and use the pushed `master` checkpoint. Install the
Windows x64 prerequisites in [CONTRIBUTING.md](../../../CONTRIBUTING.md). Recorded
baselines are Rust 1.99.1, Flutter 3.47.5 / Dart 3.13.4 and Node 24.22.1 for DSH
probes. Use the normal desktop helper, preserving real profiles and credentials.
The root AGENTS instructions can reference machine-specific optional helpers;
resolve their availability on the new host before use.

The [public corpus](../../../adapters/plugins/corpus.json) freezes source revisions,
archive/content hashes and licenses. Recreate archives rather than copying private
profiles. The fetch helper downloads public bytes only and verifies their SHA-256;
Build Web Apps is assembled from the pinned Git subtree with verified blob IDs.

```powershell
python scripts/fetch-plugin-corpus.py --directory output/hc02/sources
cargo test -p dolores-core -p dolores-store-sqlite -p dolores-flutter-bridge plugin_bundles --lib
cargo clippy -p dolores-core -p dolores-store-sqlite -p dolores-flutter-bridge -p dolores-tools-fs --all-targets -- -D warnings
python scripts/desktop.py build --flutter-sdk C:/path/to/flutter
python scripts/test-plugin-bundles.py --directory output/hc02/native-fresh --sources output/hc02/sources
python scripts/qualify-native-ui.py --case plugin-bundles --plugin-corpus output/hc02/sources --directory output/hc02/ui-fresh
```

Run Flutter `analyze --no-pub` and `test --no-pub test/plugin_bundles_test.dart`
from `apps/dolores_flutter/`. The opt-in Rust public-distribution test uses an
absolute `DOLORES_PLUGIN_CORPUS` path and
`cargo test -p dolores-flutter-bridge plugin_bundles::tests::pinned_public --lib -- --ignored --nocapture`.
Native test destinations must be fresh directories under ignored `output/`.

## Evidence boundary at transfer

Before transfer, focused checks passed: 29 Rust bundle tests (one explicit corpus
test ignored in ordinary runs), six Flutter management tests, Clippy and full
Flutter analysis. The normal Windows build passed. The public-distribution check
inspected all five pinned packages. A native C ABI fixture installed Superpowers
and Build Web Apps, made four skill/resource reads using six loopback provider
requests, preserved the run snapshot across disable and released its pins.
A rendered Flutter journey with the normal Rust DLL passed Superpowers install,
enable and disable; Light/Dark/compact widget renders were inspected. This is
fixture/native-bridge evidence, not live-model, physical-input or real-IM acceptance.

Local raw receipts/renders were retained under `output/hc02/` (not part of Git).
The authoritative scripts and corpus pins are tracked so the new computer can
reproduce them. SDKs, compiled binaries, caches, test profiles, credentials and
other ignored artifacts are not transferred by the push. Rebuild on the new host.
