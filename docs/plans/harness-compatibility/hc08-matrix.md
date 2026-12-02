# HC08 qualification matrix

Draft for Windows x64 qualification. The inventory identifies an HC07
preflight stage. Freeze the final runtime and source digests, package hashes,
public inputs, initial profile digests and per-journey pass criteria before
integrated runs.

| Dimension | Draft value |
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
qualification remain explicit exclusions from the fixture matrix.

| Journey | Preflight evidence or required check |
| --- | --- |
| Native lifecycle and desktop/IM continuity | The DSH transport suite provides fixture evidence. The integrated HC08.2 journey remains open. |
| Context, model middleware and maintenance | `output/hc07/initial-history-policy` and ignored HC07 fixture directories |
| History import and profile upgrade | HC04 provides synthetic import and continuation evidence. The older-profile upgrade remains open. |
| Package update, rollback and collision | The [independent-plugin preflight](hc07.md#independent-plugin-preflight) records archive installation and version selection. Independent workflows remain open. |
| Build/runtime/offline paths | The staged runtime passed focused transport checks. The Windows package and installer journey remains open. |
| Performance and recovery | The comparison with HC00 bounds remains open. EH10 is a separate acceptance gate. |
