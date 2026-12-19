# Integrated Windows harness qualification

[EH10](../plans/everyday-harness/eh10.md) passes the six public journeys
on Windows 11 x64 build 26200 at `3826f7b`. EH01–EH09 retain the limits in the
[batch index](../plans/everyday-harness/README.md). Together they cover H01–H20
within those limits. H21 stays deferred.

The normal desktop build used Python 3.13.14 and Node 26.13.1. The run journals
identify source bundle `sha256:4121a7ec73ee0ba93f397c7bba92353b8b0ffe6ec69949ae42d7a40305409c4d`. The bridge DLL SHA-256 was
`57d45c0439a09ace4476937613c405a9782ad513619b180316b6845daf201ef7`. The scripted cases and the rendered sessions with recorded runs
were checked against that build. Original development runs used a different DLL.

## What passed

| Journey | Observed result |
| --- | --- |
| Daily control | Planning refused an execution tool. The accepted plan included the chosen source and the goal. Steering prevented a second file, a queued question ran before the next segment and read-back evidence closed the goal. The independent check compared the complete Unicode report. The queue journey also checked selected skills and an unsent draft. |
| Recovery | All 21 matrix steps passed, including 13 positive controls and 16 rejected negatives. I5-stop interrupted reconciliation again and the counter still read one. The 160-step soak verified 40 files, an 8 KiB command excerpt, the retained log over 512 KiB, an interrupted summary and retry accounting. |
| Engineering | In a managed checkout an inline finding led to one queued repair. A supervised Node assertion checked the saved file. Archive and restore retained it. The source edit, index and draft survived. Separate transfer controls refused stale and conflicting reviews and restored ignored binary data and staging. |
| History and attention | Search found an earlier prompt. A linked side question preserved the source draft. Shared and managed edited branches opened the exact pending approval from a notification without deciding it. A stale question opened saved evidence. Search pin, archive and restore preserved the running owner and pending input. |
| Extensions | The [combined lifecycle fixture](harness-lifecycle.md) verified pinned resources, a reviewed connector, bounded parent and child hooks, shared goal charges, observer failure, Stop cleanup and no replay on restart. Project and global package tests checked rollback, damage recovery and three reviewed reads per scope. |
| Preservation | The older bridge created a schema 38 database. The normal bridge migrated it to 64 and a new process reopened it. All nine source table digests and two project file digests matched before and after both opens. The bridge returned the original exchange, draft, model settings, skill, folder memory and paused schedule. There were no new occurrences or provider requests. |

All 17 rendered journeys passed on the rebuilt app. The 149 core and 171
SQLite tests covered stale revisions, filter boundaries, interrupted saves
and notification failures. The result list searches all archive states. More
specific history filters remain available through the host API.

The first history run exposed missing organization controls after search became
a live text field. `9b2862e` restored the result menu. A stale update keeps the
query and requires a fresh choice. The fixtures were also updated to account for
process lifetime, delayed queue state, tool discovery, appended context
and the position of tool receipts. The frozen expected effects stayed fixed.

## Repeating the checks

Use the [contributor build](../../CONTRIBUTING.md) and a separate fresh
absolute directory under ignored `output/` for every invocation. Run the
[daily-driver matrix](../plans/daily-driver/evaluation.md#first-scripted-cases)
and `I5-stop`. Use `--directory` on each of these scripts under `scripts/`.

- Run `test-long-task-soak.py --steps 160 --seconds 10`,
  `test-harness-lifecycle.py` and `qualify-command-isolation.py`.
- Run `qualify-attention-windows.py --cmake <cmake.exe>` using the build's CMake.
- Run `qualify-native-ui.py` once per row below with one `--case` per name.
  Each row uses one isolated profile. Keep the receipts and failing logs.

| Group | Cases |
| --- | --- |
| Control | queue, goal, plan, stop, chat-safeguards |
| History | history-search, side-conversations, attention, prompt-branches, managed-prompt-branches |
| Workflows | skill-packages, hooks, subagents, scheduled |
| Engineering | isolated-commands, worktrees, review-findings |

For [migration](../../scripts/test-harness-migration.py), extract the tracked
sources from `67449f450f623a8f19f2233eac1b22be511d1e1b` with `git archive` in
a separate disposable folder. Include Cargo.toml, Cargo.lock, crates, scripts,
adapters/browser/worker.cjs, apps/dolores_flutter/pubspec.yaml and the Flutter
lib and test directories. Build the old fixture with
`cargo build --locked -p dolores-flutter-bridge` in that folder. Supply its
`target/debug` as `--legacy` and a separate fresh `--directory` to
`test-harness-migration.py`. Retain before.json, upgrade.json and reopen.json
for comparison. The old build tree can be removed after review.

## Limits

- **Rendered controls** ran against the normal DLL with loopback models.
  Some Chinese characters appeared as boxes in the test fonts. String and
  byte comparisons passed. Physical keyboard, IME, accessibility and native
  file chooser coverage remain open.
- **Windows** launched the normal main window on a fresh profile. The compiled
  notification fixture queried OS policy and registered and removed an icon.
  Callback results were injected. Physical delivery and clicks remain unverified.
  Eight local LPAC transport checks passed. The public-network opt-in was
  excluded. Isolation retains [EH05's bounds](../plans/everyday-harness/eh05.md).
- **Resource sampling** recorded 0.42% of one core during 15.03 seconds on a fresh profile,
  with a sampled peak working set of 701 MiB. Other tests ran concurrently.
  Foreground focus was uncontrolled. The soak used a ten-second command. Sustained
  idle, low-end hardware and multi-hour reliability remain unqualified.
- **Live models and release** remain open. The original
  [daily-driver candidate](../plans/daily-driver/README.md#dd5--decide-whether-to-use-dolores-daily)
  used the same frozen build. Its repeat passed the 21 scripted steps,
  17 rendered journeys, second interruption, long run, extension lifecycle,
  local isolation, notification fixture and schema 38 upgrade with cold reopen.
  [Daily-driver acceptance](../plans/daily-driver/evaluation.md#comparison-and-decision)
  still requires the paired live sample and all three unseen tasks.
  General private-profile migration, other operating systems, signing and
  clean-machine installation remain outside this evidence.
- **Replacement candidate** — The original Windows bundle was unavailable
  on December 19, 2026. A separate normal build of `3826f7b` passed all 21
  scripted steps. All 819 embedded files matched Git after line ending
  normalization. Its bridge SHA-256 is
  `7a6dee93eca474a1079d4ed372af828f1571ea22beeab1ec49b6704855dccdec`.
  Its own EH10 repeat passed on the six public journeys. The run journals
  identify source bundle
  `sha256:f17cde31aee4acc834cce854d52bfc7d882a140282977a20cc160a2013f9c4d7`.
  An initial combined run left a managed prompt branch in the worktree list
  and exceeded the UI runner deadline. Running the four groups in separate
  profiles as specified above passed all 17 rendered cases. The replacement
  also passed the second interruption, 160-step soak, extension lifecycle,
  eight local isolation checks, notification fixture, normal window launch
  and schema 38 upgrade with cold reopen. The nine preserved input digests
  matched. Live coding performance remains unverified.
