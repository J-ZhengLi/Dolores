# HC08 qualification matrix

Frozen 2026-12-03 for the Windows x64 fixture and native qualification run.
The inventory, package bytes, public inputs, initial profile and per-journey
boundaries below are the qualification record.

| Dimension | Frozen value |
| --- | --- |
| Host | Windows x64, Rust MSVC, Node 24.22.1 |
| Native runtime | The staged runtime produced by scripts/stage-dsh-runtime.py from the working tree, with the full Node license and pinned lockfile |
| Runtime inventory digest | SHA-256 251c129aa98d81a77ecaf98da739c153651db139a6f25116bb86d0c9dcf4bb9b for `output/hc07/initial-history-policy/runtime-digests.json` |
| Native model | Credential-free loopback provider fixture |
| DSH packages | Pinned public corpus entries, including tool-todo, session-title, persona, unchanged ds-bot 0.2.3, dsh-hypercompact 0.2.4/0.2.5 and @codemody/dsh-compaction-tunable 1.1.4 |
| DS Bot archive digest | SHA-256 0cd9d4fd724a87b27f1701d5d277d11cf6acbc25a5ee99d4cc16817543f5eeec |
| Inputs | Synthetic desktop turns, queued inbox messages, Stop/cancellation requests, rendered control fixtures, and imported Codex/DSH records |
| Isolation | Fresh profiles and workspaces under ignored output/hc08, with no private transcripts or provider credentials |
| Outcomes | Native receipts, usage, authority, cancellation, state digests, package digests, rendered screenshots, and recovery errors |

Live provider accounts, external channels, physical accessibility, and EH10
qualification remain explicit exclusions from this frozen fixture matrix.

| Journey | Evidence and boundary |
| --- | --- |
| Native lifecycle and desktop/IM continuity | `cargo test -p dolores-flutter-bridge dsh_transport --lib -- --include-ignored --test-threads=1`; fixture receipts cover learning, queueing, Stop, cancellation and recovery |
| Context, model middleware and maintenance | `output/hc07/initial-history-policy` and ignored HC07 fixture directories |
| History import and profile upgrade | Existing HC04 fixtures and native reopen/search/continue/export checks |
| Package update, rollback and collision | `output/hc07/independent-preflight/probe-data4/receipt.json`; original archives retained and digest verified |
| Build/runtime/offline paths | `python scripts/check-docs.py`, `cargo fmt --all -- --check`, staged runtime inventory and native transport tests |
| Performance and recovery | Existing EH09/HC06 native receipts under `output/`; EH10 remains a separate acceptance gate |
