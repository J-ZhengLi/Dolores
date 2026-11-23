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

## Resume the compatibility plan

The development location remains this Windows checkout. Use the
[batch index](README.md) for current status. Existing public fixture archives,
SDKs and ignored evidence can be reused after checking their hashes and build
identity. Recreate missing sources with the tracked fetch helper.

## Reproduce the checkpoint fixtures

Clone/fetch the repository and use the pushed `master` checkpoint. Install the
Windows x64 prerequisites in [CONTRIBUTING.md](../../../CONTRIBUTING.md). Recorded
baselines are Rust 1.99.1, Flutter 3.47.5 / Dart 3.13.4 and Node 24.22.1 for DSH
probes. Use the normal desktop helper, preserving real profiles and credentials.
The root AGENTS instructions can reference machine-specific optional helpers.
Use them when installed.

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
other ignored artifacts are not transferred by the push. Rebuild when the source or desktop bundle changes.
