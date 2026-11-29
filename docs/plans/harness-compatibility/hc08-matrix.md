# HC08 qualification matrix

Frozen 2026-11-30 for the Windows x64 fixture run.

| Dimension | Frozen value |
| --- | --- |
| Host | Windows x64, Rust MSVC, Node 24.22.1 |
| Native runtime | The staged runtime produced by scripts/stage-dsh-runtime.py from the working tree, with the full Node license and pinned lockfile |
| Runtime inventory digest | SHA-256 df4d0faf273b45f3f311104a0997153be268ff706f60eade6c9765cf568e7344 |
| Native model | Credential-free loopback provider fixture |
| DSH packages | Pinned public corpus entries, including tool-todo, session-title, persona, and the unchanged ds-bot 0.2.3 archive |
| DS Bot archive digest | SHA-256 0cd9d4fd724a87b27f1701d5d277d11cf6acbc25a5ee99d4cc16817543f5eeec |
| Inputs | Synthetic desktop turns, queued inbox messages, Stop/cancellation requests, rendered control fixtures, and imported Codex/DSH records |
| Isolation | Fresh profiles and workspaces under ignored output/hc08, with no private transcripts or provider credentials |
| Outcomes | Native receipts, usage, authority, cancellation, state digests, package digests, rendered screenshots, and recovery errors |

Live provider accounts, external channels, physical accessibility, and EH10
qualification remain explicit exclusions from this frozen fixture matrix.
