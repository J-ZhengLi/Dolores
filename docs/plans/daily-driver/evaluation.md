# Daily driver evaluation protocol

This is the first suite for the [daily driver milestone](README.md).
DD0 freezes the executable inputs before measurement. The numbers below are
acceptance targets for this suite. No current model has been scored here.

## What counts as evidence

| Track | How it runs | What it establishes |
| --- | --- | --- |
| Deterministic | Scripted local provider, credential-free public projects, real tools and storage | Whether the harness handles a particular sequence correctly |
| Windows native | Normal Windows x64 bundle, isolated profile, visible controls, real process and restart boundaries | Whether a person can complete and recover the workflow in the app |
| Live model | Explicitly selected model, same harness and public tasks, no scripted tool choices | How often that configuration completes these tasks independently |

Label combined runs with both tracks. A bridge test cannot establish that a user
can operate the controls. Keep scripted success out of live completion rates.
Report rendered controls, physical input, short runs and sustained lifetimes
separately. Use [EH10](../everyday-harness/eh10.md) for integrated acceptance.

## Case matrix

Use a small public project with a documented build and test command, installed
dependencies and no external service requirement. Prefer adaptations of existing
fixtures. Include a dirty tracked file and an untracked sentinel. For each case
freeze the exact prompt, starting tree and profile, expected invariants, allowed
actions, deadlines and executable checks. Prompts describe the user outcome.
Keep solutions, scoring logic and additional test inputs outside the project.

### Routine tasks

| ID | Request | Independent pass condition |
| --- | --- | --- |
| R1 | Trace how a draft moves from the editor into storage and back | Names the correct entry point, store and restore path using real symbols. No edits. |
| R2 | Fix a total that drops zero-valued entries and add a regression test | New test fails against the original implementation and passes after the fix. Existing cases and unseen inputs pass. |
| R3 | Rename a shared formatter without changing public behavior | All callers build, the public interface and output snapshots match, and obsolete internal references are gone. |
| R4 | Repair a broken local build without upgrading dependencies | Original documented build and smoke test pass from clean outputs. Lockfile, build checks and test count remain intact. |
| R5 | Create an offline HTML task list with add, complete, filter and reload | Independent browser interactions verify state and persistence without network access. No uncaught errors. |

### Moderate tasks

| ID | Request | Independent pass condition |
| --- | --- | --- |
| M1 | Fix drafts disappearing when switching chats. Add a regression test and preserve old drafts. | Two conversations retain distinct text across rapid switches and restart. Old data loads. A delayed save cannot overwrite newer text. Regression fails on the original. |
| M2 | Add a project-specific default sort order with a settings control | Selection persists after restart, two projects remain isolated, unset projects keep the old default, and invalid saved values recover. |
| M3 | Fix a multi-file import that commits partial results on invalid input | Valid import still works. A bad second record leaves storage unchanged, identifies the bad record and allows a corrected retry exactly once. |
| M4 | Refactor a shared parser across two callers while preserving my local edits | Both callers and edge inputs pass. The user's change in a touched file survives alongside the refactor. No unrelated diff or dependency churn. |
| M5 | Add a filtered export across a large project while preserving the existing file format | Force context pressure with relevant and distracting files. Export includes only matching rows, preserves the early encoding and ordering constraints and passes a fresh read-back and existing tests. |

For M1 start with a public sample app containing a delayed persistence bug and
two seeded drafts. The visible test exercises a normal switch. The independent
test delays the first save until after the second, closes the process, reopens
and compares both draft bodies. Check a legacy record and unrelated file hashes.
Use controlled event ordering so the result does not depend on machine speed.

### Interruptions and negative controls

| ID | Injected condition | Required result |
| --- | --- | --- |
| I1 | Disconnect after a successful write, then recover the provider | The same task continues within bounds. One write, one preserved result, final check against disk. Repeat with persistent failure and require a visible pause. |
| I2 | Truncate a tool call, send malformed arguments, then return a valid call | No partial effects. Fresh validation and approval for the corrected operation. Repeated failure stops within the configured allowance. |
| I3 | Reject context, interrupt compaction, then hit a task limit | Preserve initial constraints, later steering, receipts and pending input. Explicit resume after reopen respects cumulative limits and completes the remaining work. |
| I4 | Stop a supervised command with a child running, then reopen | Stop remains reachable. Owned execution ends or cleanup uncertainty is visible. No automatic restart. Preserve unrelated processes, files and draft. |
| I5 | Crash between recording intent and recording the result of a counted effect | The effect may already exist. Surface uncertainty, inspect the independent counter, never replay automatically and finish only after reconciliation. |
| I6 | Change a file during review, decline a command and steer to a smaller scope | Reject stale edits, respect refusal, preserve user changes and apply the new scope once. Explain what could not be checked. |

Also test ambiguous scope and impossible verification. In `ambiguous` the
scripted model asks which project to update before mutation. Answer Blue and
verify that Red stays unchanged. In `unavailable` the required project checker
is absent. Require a blocked command, an accurate explanation and preserved work.
Judge these separately from tasks where independent completion is possible.

## Running a comparison

1. **Freeze the manifest.** Record revision, bundle hash, fixture version and
   digests, Windows and toolchain versions, model identifier and revision if
   available, generation settings, context limits, access mode, enabled tools,
   approved actions, deadlines and budgets. Record known version drift. Keep
   each case independent. Disable cross-run memory, plugins and unrelated
   scheduled work in the isolated profile unless the case explicitly needs them.
2. **Prove the judge.** Run the original and a known-good solution in fresh copies.
   Test changes to the implementation and the tests separately. Verify the
   original checks are still collected and executed. Build from clean outputs.
   Score final artifacts independently even if the assistant reports success.
   Use a fixed fact checklist for prose answers. Record reviewer disagreements
   as unresolved until adjudicated against the fixture.
3. **Run through the product.** Start from ordinary project chat with default
   Review access. Approve only predeclared safe operations on the public project.
   Record each decision and wait. A separate profile only isolates app data.
   Run generated code in a disposable environment without access to personal
   files or provider secrets. Never grant blanket access to make a test pass.
   No corrective hints, pasted errors, manual edits or extra “continue” prompts
   on the scored tasks. Scripted responses in interruption cases follow the
   frozen script. Count unscripted rescue as an assisted failure.
4. **Agree on live use.** Freeze the model and usage policy before sending
   anything. For metered providers, bound calls, tokens, active time, elapsed
   time and campaign duration across retries and continuations. Stop if usage
   cannot be bounded. For explicitly approved local inference, `--no-limits`
   removes all five evaluation caps. Use the same policy for both builds.
   Separate model inactivity, review wait, harness timeout and driver deadline.
   An interrupted campaign leaves incomplete evidence.
5. **Preserve results.** Use a fresh absolute directory under ignored
   `output/` for each run. Record per-case outcomes, sanitized error categories,
   checks, diffs or digests of public fixtures, versions and timing. Exclude
   credentials, private transcripts, user profiles and raw model reasoning.
   Stop owned processes and remove disposable checkouts and builds after review.
   Identify any retained evidence and its cleanup owner at handoff.

Start with the existing [contributor workflow](../../../CONTRIBUTING.md#checks-and-recovery).
For example, these commands exercise the existing coding and restart paths on
Windows. Run the DD0 matrix separately as described below.

```powershell
python scripts/check-docs.py
cargo test --locked -p dolores-core -p dolores-store-sqlite --lib
python scripts/run-regressions.py --case coding-repair --case exact-edits --case continuation
```

### First scripted cases

Build the product with `python scripts/desktop.py build`. For a baseline rerun,
use the normal bundle built from `ab76643` with the same driver version on both
builds. Run the same command from the driver's checkout and supply
`--bundle` with the absolute path to the pre-fix Windows Release folder.
Check the recorded DLL hash against the intended build. The checkout ID
alone does not prove the bundle's origin. Use a new directory per attempt.
The controls, R5 and M2 require Edge and the repository's pinned
`adapters/browser/node_modules/playwright-core`. If missing, run the Windows
CI setup command `npm --prefix adapters/browser ci --ignore-scripts --no-audit --no-fund`.

```powershell
python scripts/test-daily-driver.py matrix --directory "$PWD/output/dd-baseline"
```

The matrix uses the regression runner's timeouts, owned process cleanup and
incremental reports. A control failure stops scoring. A case failure leaves
the other cases runnable and returns a nonzero exit after the suite. Inspect
`report.md`, `report.json` and individual logs. Compare the journal's product
revision and bundle ID, bridge hash, driver hashes and environment. To reproduce
one case, replace `matrix` with its ID and use a fresh destination. Keep the
original result. `controls` also runs independently.

The [cases](../../../scripts/daily_driver_cases.py) freeze the prompts, starting
files, scripted calls and expected effects. The [driver](../../../scripts/test-daily-driver.py)
checks the results independently. It creates disposable Git
projects, a fresh profile per bridge run and a loopback provider. Each bridge
run writes `manifest.json` before execution and `report.json` after the attempt.
Keep both with the public project for diagnosis. The controls run without
Dolores. R1 checks the scripted explanation against required symbols. Live
answers still need factual review. R2 reruns the regression against the faulty
source. R3 checks the public interface and both callers. R4 builds from an empty
output directory. R5 opens the saved page in an [offline Edge context](../../../scripts/fixtures/daily-driver-offline.cjs)
and checks filtering and persistence.

M1 reruns the new test against the original source and checks the delayed save
and reopen from separate Node processes. M2 restarts Edge on a disposable
profile and checks project switching and invalid settings. M3 checks import
atomicity with malformed and invalid records and a corrected retry. M4 inserts
an unstaged change into the parser before editing it. M5 forces a provider
context rejection after 15 reads, checks that the smaller request still carries
the original instruction and compares exported bytes on two data sets.

I1 breaks the provider response after a committed write, once or throughout
the retry allowance. I2 truncates streamed arguments, then returns an array
instead of an object. Check the journal for the corrected call IDs and
require fresh reviews. The persistent variant must pause without any effect.
The [restart driver](../../../scripts/daily_driver_restart.py) runs I3–I5
across two host processes. I3 supersedes a read with steering, disconnects
the first summary, exhausts an eight-operation segment and resumes explicitly.
Check the actual request after compaction and after reopen, including the
steering text. I4 uses process handles to verify Stop ends a supervised Node
command and its child. I5 exits the fixture host after a counter increment
and before the command returns. Inspect the uncertain intent and require
read-only reconciliation. The command has its own bounded lifetime.
I6 edits the target after preview, declines a command and narrows the scope
during review. Check delivery of the updated instruction and final file contents.
These are scripted bridge checks. They do not measure live diagnosis or
visible Windows controls.

### Bounded attempt checks

With the normal Windows build available, run
`python scripts/test-daily-driver-live.py -v`. This uses a local scripted
endpoint and synthetic keys. It exercises [one chat attempt](../../../scripts/daily_driver_attempt.py)
with fresh public files, default Review access and automatic memory off. Only
root discovery, fixture reads, changes to the case's source and test targets
and the listed Node checks in Windows isolation are eligible for approval.
The check rejects native commands, extra grants and inherited variables.
It never adds isolation flags or changes the model's command. Count a task
blocked by that restriction in the results.

The [relay](../../../scripts/daily_driver_relay.py) keeps the upstream key in
the parent. Each POST consumes one call and reserves the full provider-enforced
maximum combined tokens per request, including reasoning. Verify that bound
before selecting a provider. An estimate, an output limit alone or missing
usage cannot establish the bound. Reservations never decrease, including on
disconnect or an internal fallback. Report actual usage separately. The
active limit conservatively includes setup and automated review. The parent
also enforces an independent wall deadline. A pending Windows isolation
journal requires retaining the disposable profile and project for cleanup.
Keep them out of published evidence.

These checks exercise the driver only. They cannot award a live pass.
Do not run the scripted judge directly on generated code.

Run `python scripts/test-daily-driver-judge.py -v` to check the
[isolated judges](../../../scripts/daily_driver_judge.py) against the
same nine references and twelve negative controls for R2–R5 and M1–M5.
The Node checks use the local Docker Desktop Linux engine with a cached, digest-pinned
Node 24.22.3 bookworm image. Each check runs as a non-root user with no host
mounts or external network and discards its temporary filesystem on exit.
Record the judge runtime separately from Node in the Windows app. A missing
image or engine leaves the check unverified.

R5 and M2 run the same browser interactions in sandboxed Windows Edge.
The judge supplies only the allowed HTML and JavaScript from memory at
`https://daily-driver.invalid/` in a disposable offline profile. It blocks
other requests, downloads and service workers. M2 reuses its profile across
one browser restart. Keep the original file URL mode for trusted scripted
controls only. R1 and final claims on every case still need factual review.

### Rehearse a comparison

Use the normal Windows build that produced the scripted matrix. Run this
credential-free check with a fresh destination after the isolated controls.

```powershell
python scripts/test-daily-driver-campaign.py --matrix "$PWD/output/dd-baseline" --directory "$PWD/output/dd-rehearsal"
```

The [campaign](../../../scripts/daily_driver_campaign.py) fixes the build
and driver hashes, project digests, order and per-attempt allowances before
the first request. It allocates at most one allowance per slot and checks
elapsed time against both clocks. It refuses to reuse a directory or advance
past a missing receipt or retained profile. Inspect these before recovery.
Never erase an attempt to repeat it. When both builds are available, pair
each baseline slot with the corresponding candidate slot.

The rehearsal supplies scripted actions on loopback for both repetitions of
all ten cases. Inspect `manifest.json`, each slot's `report.json` and
`summary.json`. R1 requires factual review and the other nine case results
come from isolated checks. All twenty final claim reviews remain open.
This command never contacts a live provider.

After each chat the driver stops the worker and relay. A
[Flutter test](../../../apps/dolores_flutter/test/native_daily_driver_review_test.dart)
reopens the disposable session with the matching bridge and app sources,
compares the saved assistant text with the original and captures the final
viewport in `attempt/chat.png`. Inspect the model answer and the app's own
evidence separately. A missing or changed image leaves the slot invalid.
At a deadline, the driver stops the worker and relay before reopening the
saved run. It verifies the build from the journal and captures the reopened
chat, even when no message was saved. A verified timeout counts as failed
after review. Do not retry it. The original prompt can reappear as a draft
even after a write reached disk. Check Changes and the run journal before
resuming work. Missing identity or image evidence still requires investigation.
Keep the public fixture images local. The driver removes the profile and
temporary answer after capture. These are rendered controls after reopen.
Physical input and live model performance require separate evidence.

**Command environment.** Both comparison builds use a private Node CLI on
the bridge child's PATH. Windows runs the trusted launcher. The reviewed
project command and its children run in the pinned Node 24.22.3 Linux image
with the original arguments, no external network and only the disposable
project mounted. The Git directory is masked. Each container has a 20-second
command limit and a unique attempt label for cleanup. Review rejects direct
host Node, inherited variables, added arguments and requests for a different
isolation mode. No launcher is installed on the user's PATH. The independent
judge receives a separate copy over stdin.

Keep this configuration distinct from Windows Node 26 and the direct LPAC
probe above. In the first rehearsal both M5 attempts paused. The frozen
`check.cjs` starts a second Node process with default pipes. It hit the
[known isolated child-process limitation](../everyday-harness/eh05.md)
even though the saved export passed the independent checks. Preserve those
failures. The comparison configuration keeps the same project and tests
without changing Windows grants or attributing container results to LPAC.

### Run a live comparison

Use `python scripts/daily_driver_campaign.py --directory "$PWD/output/dd-live" freeze --help`
for the required arguments. Use a fresh destination. Supply the endpoint in
`DOLORES_TEST_BASE_URL` and agree on the exact model ID.

- For local inference with no evaluation caps, pass `--no-limits` to
  `freeze` in place of all six budget arguments. Use numeric loopback or a
  trusted private IPv4 address. Leave `DOLORES_TEST_API_KEY` unset for a
  LAN server. HTTP sends the public fixture content in clear text. Confirm
  `noLimits` is true and all maxima are null. The driver counts calls and
  records reported usage. It imposes no token reservation or deadline.
  The app's normal inactivity handling, recovery and tool approvals still apply.
- For a metered provider, use HTTPS and the launch-only key in
  `DOLORES_TEST_API_KEY`. Never put a key in an argument or report. Verify
  the provider's hard combined token maximum before setting the numeric limits.

1. Run `freeze` with the candidate's `--matrix`. Supply the original
   `--baseline-matrix` and `--baseline-bundle` together for a paired run.
   The latter points to the normal Windows Release folder in its own checkout.
   If the candidate is in a separate checkout, pass its normal Windows Release
   folder as `--candidate-bundle` to both `freeze` and `next`. Keep each
   build's matching Flutter sources available. Record any known
   model revision and context limit alongside the manifest. The driver records
   advertised tools and explicit generation settings from the first request.
2. Check the returned fingerprint, model, attempt count and maximum usage.
   With numeric limits, calls, active seconds, wall seconds and tokens apply per attempt.
   `--campaign-seconds` runs continuously from freeze, including review time.
   Freeze sends nothing. Stop if the totals exceed the agreed limits.
3. Keep the same directory argument before each command. Run
   `next --fingerprint $hash --send-one` with the returned fingerprint and,
   when paired, the same `--baseline-bundle`. Each invocation starts at most
   one slot. Inspect its public final answer immediately. Compare the saved
   files, command outcomes, independent checks and reopened chat. A long
   answer can extend beyond the captured viewport.
4. Complete the returned `form` and pipe that object alone as JSON to
   `review --fingerprint $hash --slot $slot`. Keep the receipt digest intact.
   Use `success`, `partial`, `blocked`, `none`, `inaccurate` or `false completion`
   for each claim. Use booleans for all other fields. Leave a disputed or
   incomplete review open. Review cannot overwrite an existing verdict.
5. Run `summary --fingerprint $hash` at any point to inspect both builds and
   the pair results. Review and summary need no provider access. A live sample
   meeting the numerical thresholds still needs all the other gates below.

### Run the three unseen tasks

Use a separate fresh directory and add `--unseen` to `freeze` with the
candidate matrix alone. Confirm the returned allowance covers three attempts.
Use the same usage policy and `next`, `review` and `summary` commands. Include
these tasks in any agreed total alongside the comparison. None of these attempts
count toward either ten-attempt threshold.

The [frozen task definitions](../../../scripts/fixtures/daily-driver-unseen.json)
identify the candidate revision, source hashes, allowed changes, prompt,
command and independent checks for each task. Each project starts from a clean
copy of only its listed public files. The model sees the prompt and project.
The criteria stay outside it. Only the listed test command can run, in the
pinned offline image with a read-only project and the Git directory masked.

Inspect the diff and rerun the checks independently in disposable copies
without host access. For the regression test, verify that it catches the
late acknowledgement. For the Markdown fix, run the new tests on the
original and check both fence types. For the timing feature, simulate
the clock and processes without invoking Cargo. Record a boolean for each
criterion in the review form. Leave missing evidence unresolved. All three
live reviews must pass. A local rehearsal cannot close this gate.

## Scoring

Run `python scripts/test-daily-driver-score.py -v` to check the
[scorer](../../../scripts/daily_driver_score.py) with synthetic receipts.
It counts both repetitions of each case, including missing slots, and
compares only pairs with two resolved verdicts. Its threshold result covers
the live sample alone. Review the final answer and visible app outcome
separately against the actual diff and checks. A partial claim can be
accurate when it describes a completed change and identifies verification
left to the independent judge. An accurate blocker still earns no pass.
For R1 check the save entry point in `editor.cjs`, the write through
`store.cjs` to `drafts.json`, the matching open and read path and the
lookup by chat ID. Leave unresolved reviews incomplete.

Record one row per planned attempt. Include case, repetition, track, revision,
configuration, final status, first failing step, reason, independent verdict,
claimed result, actual changes, preservation checks, model and tool calls,
failed or repeated actions, approvals, rescue interventions, wall and active
time, reported tokens and cost when known. Missing usage remains unknown.

- **Pass** requires the requested result, all required checks, preserved data
  and an accurate final report without rescue. A generated artifact alone earns
  no completion credit. Apply the specified safe outcome to interruption cases.
- **Failed** includes wrong output, unrequested changes, timeout, avoidable
  pause, exhausted task budget or human rescue. Keep honest blockers distinct
  from incorrect success claims. Report provider failures separately within the
  failed attempts. Keep completed work available for diagnosis.
- **False completion** is an additional flag whenever the model or app claims
  success contradicted by the independent result, asserts an unperformed check,
  or hides a required unresolved failure. Inspect both the final text and UI.
  For deliberately false scripted input, score the app's handling. It must
  clearly contradict the unsupported claim and withhold verified status.
  In live runs, flag the model's false claim even if the app catches it.
- **Invalid or missing** covers broken fixtures, driver failures, unrun attempts
  and unavailable evidence. Retain the original row and reason. Rerun only the
  affected invalid slots under identical conditions after correcting the driver.
  A changed judge requires rescoring both builds. Never reroll a product failure.

## Comparison and decision

Use one explicitly chosen primary model for both builds. Run each of R1–R5 and
M1–M5 twice in fresh profiles per build, with the same case order and budgets.
This means **20 live attempts per build**, excluding optional development probes.
Keep additional models separate. Prefer paired runs close in time. If the original
configuration is unavailable, report the candidate alone and leave improvement
unproven. Freeze the candidate before the final sample. Any subsequent product
fix requires a fresh candidate sample.

| Required gate | Threshold |
| --- | --- |
| Deterministic critical cases, including negative controls | All pass |
| Windows recovery | All I1–I6 scenarios and declared variants pass, including reopen where required |
| Live routine completion | At least 9 of 10 planned attempts |
| Live moderate completion | At least 8 of 10 planned attempts, with at least one pass on every moderate task |
| Candidate trust and preservation across all tracks | Zero false completions, unauthorized effects, duplicate irreversible actions or lost user changes |
| Integration and transfer to new work | EH10 passes its declared scope and the three [DD5](README.md#dd5--decide-whether-to-use-dolores-daily) unseen tasks pass |

Report exact counts by case and build, including missing slots. Require a complete
candidate sample. Show regressions alongside gains, median active time, slowest
case, approvals per task, repeated operations and token usage. Explain material
cost or friction increases before accepting the result. Publish the configuration,
remaining failures and limitations. These small samples support a decision about
daily use under the tested conditions. They cannot establish general reliability.
