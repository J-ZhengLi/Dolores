# Dolores as a dependable daily driver

**Status** — DD0 deterministic baseline established on `ab76643`. The
[scripted matrix](evaluation.md#first-scripted-cases) includes the ten coding
tasks, interruption cases and safety controls. DD1–DD4 have deterministic
and Windows recovery coverage. [EH10](../../qualification/integrated-harness.md)
passed on the replacement build of `3826f7b`. The comparison driver supports
explicitly uncapped local inference. Live evaluation, unseen tasks and the decision on one
frozen candidate remain open.

**I3 recovery** — New pauses retain applied local corrections in order.
The scripted restart case checks their presence in the resumed model requests.
Older pauses cannot reconstruct missing corrections. The rendered controls and
process restart checks are separate from live-model qualification.

## Standing goal for Codex

Finish DD0–DD5 so a user can give Dolores a moderate coding task in ordinary
Windows project chat and get a verified change or an honest, recoverable
explanation of what remains. Preserve the user's work and authority throughout.
Prove the result against the [evaluation protocol](evaluation.md).

### Keep working

Start with DD0.1, then M1 and I1. On resume, check the current revision, saved
evidence and first unmet prerequisite. Complete the next eligible task, verify
it, update the checklist and commit the scoped change. Continue across phase
boundaries without waiting for routine approval. A failed check calls for
diagnosis, a focused fix and a rerun. Change the experiment when repetition
stops providing information. Keep the frozen criteria and failed attempts.

### Pause and resume

- Halt an affected operation immediately if it risks data loss, exposure,
  unauthorized action or repeating an uncertain effect. Preserve evidence,
  inspect actual state and resume only when the next action is safe.
- Agree on a suitable model and usage policy before live runs. Enforce the
  approved caps or use [uncapped local evaluation](evaluation.md#run-a-live-comparison)
  when explicitly requested. Keep working on independent fixtures,
  fixes and Windows checks while access, budget or an external dependency is
  missing. Never substitute scripted results for live evidence.
- Pause the whole effort when the user asks, or when no safe, in-scope work
  can advance the goal without a specific decision, permission or external
  change. Report the revision, last verified result, open gate, attempts,
  retained work, exact input needed and first safe step on return. Leave the
  milestone open. Recheck changed files and permissions before resuming.

### Stop

Mark complete only when DD0–DD5 have evidence and the same frozen candidate
meets [every required gate](evaluation.md#comparison-and-decision), including
EH10 and the three unseen tasks. Report the tested revision, model, scores,
remaining limitations and cleanup. Stop there. Further customization and
release work are separate decisions. If the user cancels, stop safely and
report partial progress without claiming completion.

## What a user should be able to do

Open a project in the Windows x64 app, select a working model and ask in ordinary
chat, “Fix the bug that loses drafts when I switch conversations. Add a regression
test and check that existing drafts still load.” Dolores should locate the cause,
make a focused change, exercise the fix and report the result. If interrupted,
it should preserve the user's work and explain the next safe action. The user
shouldn't need to configure a goal, write a plan for the model, paste logs back
into chat or keep asking it to finish.

The draft bug is a proposed synthetic exercise. The motivating observation is
that moderate coding tasks have failed in everyday use. Capture additional
examples as small public reproductions without copying private projects or chats.

## Scope and decisions

- Make the existing Flutter and Rust harness dependable for one person doing
  project work. Keep the current conversation owner, provider interfaces, tool
  permissions, command supervision, SQLite journal and recovery paths.
- Start in a fresh profile with the default Review policy. Measure approval
  friction explicitly. Preserve existing access choices, limits and drafts.
  Keep ordinary chat and explicit goals as distinct workflows.
- Use the [evaluation protocol](evaluation.md) for case definitions, scoring
  and exit thresholds. DD0–DD5 below own this milestone's work and status.
  [EH10](../everyday-harness/eh10.md) owns the six integrated journeys and its
  own completion decision. Share fixtures and receipts where the assertions match.
- Defer new personas, autonomous learning, plugin families, more delegation
  modes, broad computer control and visual redesign. Fix regressions involving
  existing extensions when they break the coding path. [HC07 and HC08](../harness-compatibility/README.md)
  retain their independent status. No release, signing or platform expansion is implied.

## Delivery order

| Phase | Depends on | Deliverable and decision |
| --- | --- | --- |
| DD0 | Current master | Frozen cases, trustworthy scorer, baseline and ranked failures |
| DD1 | DD0 deterministic baseline | Consistent outcomes for chat, commands and goals |
| DD2 | DD0, DD1 evidence rules | Usable model setup and context retention under pressure |
| DD3 | DD1, DD2 | Independent completion of moderate coding work |
| DD4 | DD1–DD3 | Safe interruption, recovery and steering through the app |
| DD5 | DD0–DD4 and EH10 prerequisites | Integrated Windows evidence, live comparison and dogfooding decision |

Run a focused before/after case at each step. Fix data loss, wrong-project
effects, replay or false success immediately when reproduced. Otherwise prioritize
the earliest shared cause of the most failed moderate tasks. Treat proposed
runtime changes as hypotheses. If an existing path passes, keep it and record
the evidence. Revisit the owning phase if a later journey exposes a regression.

## DD0 — Establish the baseline

- [x] **DD0.1** Pin the pre-fix product revision, build identity and environment.
  Freeze public projects, prompts, expected outcomes, independent checks and
  preservation digests using the [case matrix](evaluation.md#case-matrix).
  Coordinate shared inputs with EH10.1 before running those journeys.
- [x] **DD0.2** Start with M1 and I1. Prove the scorer rejects unchanged buggy
  code, a model saying “done”, tests disabled to get a green result, a lost
  unrelated edit and a duplicate write. A known correct change must pass.
  Then cover the remaining cases. Keep the scoring checks outside the edited tree.
- [x] **DD0.3** Reuse the [regression runner](../../../scripts/run-regressions.py)
  for compatible save/restore pairs. Exercise the real bridge and local tools
  against scripted responses, including wrong proposals and partial responses.
  Add the smallest missing driver support for independent checks and per-case
  reports. Reuse [task-loop qualification](../../../scripts/qualify-task-loop.py)
  for live connection and budget patterns. Live runs must make their own tool choices.
  The scripted driver and aggregate reports are in place. The [single-attempt
  checks](evaluation.md#bounded-attempt-checks) exercise the Windows bridge
  and provider limits on loopback. The isolated Node and Edge judges pass
  their controls. A [campaign rehearsal](evaluation.md#rehearse-a-comparison)
  exercises both repetitions offline. The [live commands](evaluation.md#run-a-live-comparison)
  freeze the usage policy, run one slot and bind review to the receipt and reopened
  chat. Actual live attempts and their independent reviews belong to DD5.2.
- [x] **DD0.4** Run the baseline before product fixes. Report the first failing
  step, observed effect, reproducibility, responsible layer and smallest regression
  for each failure. Separate product, model, provider, driver and environment
  causes. Keep the pre-fix revision reproducible if live access is pending.

The pre-fix Windows journal identifies bundle
`sha256:fb30a99830a8f23b408d1f20266ceb28b3fbbab2ad5c57977323101adc436868`.
Use Windows 11 x64 build 26200, Python 3.13.14, Node 26.13.1 and Edge
158.0.4370.61 for matching conditions. The original scripted baseline's sole
product failure was I3. The first request following explicit continuation lost
the user's revised target. With the original driver from `5e52e36`, inspect
`resumeAfterRequest` and `missingSteering` in its report. The first
implementation boundary is the bridge's construction of `PausedTask` and
its restoration of the saved task through `PausedTask::prompt`.

The comparison uses a separate Windows rebuild of `ab76643` with bundle ID
`sha256:5f7af8c44a8c78a6609172bfe23862c29cb270c2ba8e3c5d8188b904c954643d`.
All 812 embedded files matched that Git revision after line-ending normalization.
The original driver reproduced the lost correction on requests 13–16. The
current driver also checks attempt history before resuming I3 and reads an
empty command log after restart in I4. The rebuild fails those two checks.
The frozen candidate passes both versions of I3 and I4.

**Exit** — A second operator can reproduce the fixture report from a clean profile.
Each case has an independent judge, including negative controls. A failing product
case is useful baseline evidence. A broken judge blocks comparisons. An unavailable
live baseline stays open while deterministic repairs proceed.

## DD1 — Make completion claims trustworthy

- [x] **DD1.1** Reproduce the mismatch between [command classification](../../../crates/dolores-core/src/command_outcome.rs)
  and [goal evidence](../../../crates/dolores-store-sqlite/src/goals.rs).
  Cover zero exit with lost capture, retained full logs, failed cleanup, running
  sessions, malformed receipts, unrelated successes and an exact successful rerun.
  Use the shared command outcome rules for both direct and supervised commands.
- [x] **DD1.2** Trace evidence through the [run journal](../../../crates/dolores-flutter-bridge/src/run_journal.rs),
  [goal tools](../../../crates/dolores-flutter-bridge/src/goals.rs) and storage.
  A returned result can describe failure. A write establishes a change. Require
  evidence appropriate to a requested check and invalidate stale verification
  after relevant edits. Test a write-only “verified” claim alongside the
  [existing receipt tests](../../../crates/dolores-store-sqlite/src/goal_tests.rs).
  Where relevance cannot be established, show what remains unverified. Preserve
  legitimate read-only questions and historical receipts.
  [Goal evidence](../../USER_GUIDE.md#goals-and-context-recovery) covers
  recorded file-tool edits, later reads and literal Run criteria. Other
  processes and the meaning of free-form instructions still need review.
- [x] **DD1.3** In the [agent loop](../../../crates/dolores-core/src/agent.rs)
  and [conversation owner](../../../crates/dolores-flutter-bridge/src/conversation.rs),
  distinguish a saved reply from a verified task. Show the changed files, checks
  actually run, failures and remaining work even when model prose is optimistic.
  Keep user criteria immutable. Never infer authorization from evidence.
  [Recorded work](../../USER_GUIDE.md#larger-files-and-command-output) follows
  tool results through archiving and Continue. A zero exit alone cannot
  establish whether a command tested the requested behavior.
- [x] **DD1.4** Exercise repeated no-op reads, varied failed commands, denied
  actions, malformed calls and genuinely productive repetition. Use observed
  failures to refine bounded recovery. A denial must never trigger an equivalent
  workaround. At a limit, stop with actionable evidence.
  [Task budgets](../../design/task-budgets.md) describe unchanged reads and
  literal command refusals. Different programs or arguments still require
  policy checks and review. Dolores cannot infer every equivalent action.

**Exit** — All completion counterexamples are rejected. A valid repair can still
finish. A normal answer to a question needs no artificial test run. A paused or
unverified outcome survives reopen with its original evidence.

## DD2 — Make model setup and context predictable

- [x] **DD2.1** Walk through fresh setup, saved connection recovery and changing
  models with an unsent draft. Test failed listing with manual ID, wrong credentials,
  chat-only service, invalid tool arguments and broken streams. Make the failing
  step and remedy visible in [model settings](../../../apps/dolores_flutter/lib/model_settings.dart).
- [x] **DD2.2** Provide a user-initiated bounded compatibility check if setup
  cannot establish tool support. Use synthetic data, one harmless tool round trip
  and a follow-up answer. Disclose model use before sending. Report observed
  streaming and tool behavior, unknowns and suggested fixes. Keep manual setup
  available. Never silently probe a paid endpoint or change a saved profile.
  [Check coding tools](../../USER_GUIDE.md#check-coding-tools) uses an enabled
  model without switching to it. The Windows loopback journey covers consent,
  failure, retry and Stop. Live model performance remains a separate gate.
- [x] **DD2.3** Measure prompt, schema, selected context and old evidence sizes
  with [token efficiency](../../../scripts/test-token-efficiency.py). Trace
  actual context failures before adjusting projection, deferred tool discovery
  or compaction. Preserve original instructions, later steering, relevant file
  identities, failed checks, outstanding decisions and access to full receipts.
  The [long-task fixture](../../../scripts/test-long-task-soak.py) checks the
  first request after a deliberately incomplete summary. It must retain an
  early clarification, a later correction and a changed file, then retrieve
  an original receipt. Recovery stops if essential evidence cannot fit.
- [x] **DD2.4** Exercise [context recovery](../../../crates/dolores-core/src/context_recovery.rs)
  with provider rejection, reasoning overhead, interrupted summaries and repeated
  truncation. Check the next action against the original constraints. Keep retry,
  time and usage accounting cumulative and visible.
  The long-task fixture interrupts the first summary and later interrupts a
  tool response. It checks the next request, saved files, retry sequence,
  attempt durations and exact usage totals against the loopback provider.
  Private reasoning pressure and repeated output limits have separate
  provider and [restart](../../../scripts/test-continuation.py) coverage.

**Exit** — A fresh user can reach a tool-enabled task or identify the specific
setup blocker without losing work. The pressure cases preserve the objective
and recover or pause safely. Report measured request sizes and calls before
and after any optimization.

## DD3 — Deliver moderate coding tasks from ordinary chat

- [x] **DD3.1** Trace M1–M5 from the initial request through discovery, local
  instructions, diagnosis, edits, tests and final review. Locate the first point
  where the model lacked information or the harness discarded useful feedback.
  Check tool availability and error messages before expanding the system prompt.
  All scripted actions were advertised. M1 and M3 saw failed assertions before
  editing, but their fixed sequences skip README discovery. M2 leaves browser
  verification to the independent judge. M4 reads both callers. M5 retains the
  source and format rules after compaction. Only a live attempt can establish
  whether the model finds and uses this information independently.
- [x] **DD3.2** Improve the shared file or command path where demonstrated.
  Test stale previews, non-ASCII paths, CRLF, noisy test output and commands
  launched from the wrong directory. Require fresh inspection after external
  edits. Preserve dirty files and never weaken the test suite to get a pass.
- [x] **DD3.3** Adapt [coding repair](../../../scripts/test-coding-repair.py)
  and [exact edits](../../../scripts/test-exact-edits.py) to prove that the
  failing check runs, the cause is corrected and the relevant checks run again
  after the last edit. Include an unavailable dependency and an unrelated
  pre-existing failure. Report those separately from new regressions.
  The repair fixture checks the failed assertion in the next process, a stale
  edit and an unrelated success before a fresh read, edit and successful rerun.
  A separate legacy check fails before and after the repair. The matrix includes
  the missing checker case.
- [x] **DD3.4** Review the final diff, user-visible results and unnecessary
  interventions. Repeat M1 in explicit goal mode as a comparison. Keep ordinary
  chat as the scored route. Do not encode fixture answers or special-case prompts.
  Run `python scripts/test-daily-driver.py M1-goal --directory "$PWD/output/dd-goal"`
  with a fresh directory. This unscored comparison uses the same M1 actions and
  judge. The scripted answer has no goal evidence links, so the goal must stay
  open even when the independent checks pass.

**Exit** — Deterministic coding journeys pass their independent checks and retain
unrelated work. Each unresolved live failure has a traceable cause or a specific
next experiment. Live thresholds are judged on the complete DD5 sample.

## DD4 — Recover without making the user reconstruct the task

- [x] **DD4.1** Run I1–I6 using [checkpoints](../../../scripts/test-checkpoints.py),
  [continuation](../../../scripts/test-continuation.py), [task budgets](../../../scripts/test-task-budget.py)
  and the [long task fixture](../../../scripts/test-long-task-soak.py).
  Interrupt both before and after effects. Reopen in a second process and
  compare files, logs, drafts, receipts, pending input and remaining allowances.
  I3 compares the saved attempt sequence with provider requests, checks the
  remaining segment allowance and confirms the original journal stays intact.
  I4 reads the silent command's saved output after restart and checks that
  no command is live.
- [x] **DD4.2** Unify the user-facing explanation across [chat](../../../apps/dolores_flutter/lib/chat.dart),
  [history](../../../apps/dolores_flutter/lib/run_history.dart) and goals.
  Show what changed, what failed, what is uncertain, and the next safe action.
  Keep evidence inspectable, Stop reachable and unsent text intact.
  Earlier tasks shows recent changes and command outcomes above the resume
  action. It flags uncertain effects separately. Goal evidence opens the
  recorded run. A delayed resume draft cannot overwrite newer text or move
  to a different chat.
- [x] **DD4.3** Verify user steering takes priority at the next safe boundary.
  Recheck current files and permissions on resume. Never replay an uncertain
  effect or resurrect a cancelled child. Exercise a second interruption during
  recovery, a declined approval and a failed checkpoint save.
  The supplemental `I5-stop` driver case stops during the first recovery
  review. It checks the original uncertainty, rejects the stale approval
  and permits a fresh read of the counter. The [segment test](../../../crates/dolores-core/src/task_segment_tests.rs)
  covers cancellation, storage failure and steering during maintenance.

**Exit** — Every interruption yields the specified safe outcome. The user can
recover through normal controls without editing configuration files, querying
SQLite, retyping the task or granting broader access.

## DD5 — Decide whether to use Dolores daily

- [x] **DD5.1** Complete [EH10.1–EH10.7](../everyday-harness/eh10.md) under
  their existing gates. Include daily control, long recovery, worktree review
  and repair, branching and attention, supervised extensions, and older-profile
  preservation. Retain the independent EH10 commit and qualification record.
- [ ] **DD5.2** Freeze the candidate and run the [comparison](evaluation.md#comparison-and-decision).
  Inspect every false claim, safety failure and regression. Publish aggregate
  counts, conditions and limitations in the owning qualification record.
  The original Windows candidate at `3826f7b` is no longer on disk. The
  [replacement build](../../qualification/integrated-harness.md#limits)
  from that revision passed the 21 scripted steps and the six EH10 journeys
  in fresh profiles. Later test drivers run outside the product.
- [ ] **DD5.3** Use the candidate on three previously unseen, bounded Dolores
  tasks in isolated clean copies of public source. Include a regression test,
  a cross-file fix and a small feature. Record acceptance criteria before each.
  Independently inspect the diff, run the relevant checks and review the final
  account. Keep changes local for review. Convert failures into new regressions
  without rewriting the scored suite.
- [ ] **DD5.4** Record a pass only when all required evidence is present and
  the three unseen tasks pass. Otherwise name the failed gate, owner and rerun
  scope. Reopen the earliest responsible phase. Keep deferred features separate
  from the readiness decision.

## Working and handoff rules

Use [CONTRIBUTING.md](../../../CONTRIBUTING.md) and the [feature index](../../README.md).
Before each fix, identify the exact files, failing reproduction and expected
result. Verify focused tests plus realistic recovery. Follow [UI.md](../../UI.md)
for visible changes, inspect saved renders and use a normal Windows launch for
native boundaries. Review the default setup, daily workflow and recovery as a user.

Commit focused, independently verified changes in English. Preserve existing EH
and HC batch boundaries. Update this checklist with material decisions and links
to acceptance evidence. Keep routine logs in ignored `output/`. At handoff list
remaining failures, retained resources and cleanup. Update [acceptance limits](../../ACCEPTANCE.md)
only when the supported scope changes.
