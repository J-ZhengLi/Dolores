# Task baselines and budgets

Brick 10.1 adds a versioned synthetic corpus and effective scoped task allowances. Model output/context configuration remains separate, including the 128K blank context default. No model switch or silent retry occurs.

`SettingsPatch.task` optionally supplies nullable `modelCalls` (2–128), nullable `toolCalls` (1–256), `segments` (1–8), and nullable `elapsedSeconds` (30–3600). Blank call counts mean Automatic; saved numeric limits are preserved. User → project → thread precedence, revisions, invalid-save preservation and frozen run settings reuse the scoped-settings contract. With durable task segments, Automatic continues in the same task through internal context/evidence maintenance instead of pausing at 64 model calls or 128 tool attempts. Maintenance does not consume the four default human-initiated continuation segments. Explicit numeric counts remain cumulative across parent, children and compaction attempts; newly saved Automatic goals retain nullable counts, while old frozen numeric goal limits remain authoritative. Blank elapsed time adds no overall task deadline. An explicit task clock bounds active work independently of provider inactivity; pending root or child approval excludes review time. Expiry saves a paused result, cancels pending work, preserves completed receipts and never replays uncertain effects. Desktop-control handoffs freeze effective numeric limits and retain their separate finite expiry.

With an explicit model cap, the final available model call reports results without tools. Resource/context checkpoints and explicit tool/step/output limits retain the partial response and receipts. Each explicit Continue increments the saved segment count, uses fresh preparation/decisions and never replays pending calls. At the segment ceiling, change Task limits deliberately after reviewing saved work; refusal occurs before another provider request. Legacy paused messages start at segment one. Journal windows seal at 2,048 events under one stable run ID and monotonic event sequence. Full evidence stays in SQLite; inspection uses bounded pages. Execution maintenance atomically saves full summary fragments and the next compact context before retaining only active evidence. A failed save or summary stops before another request. Manual recovery prompts use bounded previews, preserving complete evidence in task history. Legacy store/approval plugins without durable-segment support retain the bounded 64/128 fallback.

Model and tool counts are independent. Setting only one leaves the other
Automatic in both enforcement and instructions to the model. Summarizing saved
chat history costs one call against a numeric model allowance. With Automatic,
the summary leaves the field blank. If the task later requests desktop sharing,
the finite handoff still accounts for that summary exactly once.

The parent uses cumulative counts for its remaining allowance and final report,
including delegated calls and archived receipts. Children keep their own
smaller limits across follow-ups. Child instructions name a shared parent limit
only for a field with a numeric value.

Failure detection stops before a third identical failed request. After six
consecutive attempts without progress it stops any remaining queued actions.
Canonical argument JSON and the tool name identify retries independently of
call IDs. A pause prevents later effects and retains the results.

If the sixth attempt is an unchanged read at the end of a batch, a main task
running Automatic with no model or tool cap gets one chance to change course.
The next request includes the evidence and a reminder to choose a different
action. An earlier reminder also flags unchanged reads before this point.
The streak stays intact until progress resumes. Another unchanged read or
failure pauses the task. Failed requests, denials and commands are never
automatically replayed. All ordinary review and budget checks still apply.

Nonzero or incomplete final command receipts and MCP `isError` results count
as failures. A running command session or session list cannot clear a failure.
Provider thinking and review time do not count. An unchanged file read,
folder listing or search contributes to the six-attempt limit only after the
same request returned the same result. A changed result, new read or other
successful work clears the streak. Only failures trigger the pre-dispatch
retry check. Read comparisons use bounded, in-memory digests.

Dolores also compares the line ranges actually returned for a file version.
When earlier reads cover the entire page, the runtime reminder suggests using
the existing evidence or looking for missing information. A different range
never counts as an identical retry solely because the lines overlap. The
reminder cannot pause a task or prevent a read.

If a model keeps changing the requested line range while reading only known
lines, native Automatic can use [one optional context refresh](automatic-task-continuation.md).
The tool-free summary counts as a model attempt. No command, edit or read
is automatically replayed.

A refusal covers the same literal program and arguments across direct and
supervised commands in a shared task. Continue restores refusals from the
paused receipts. New requests follow normal review. Declined one-use previews
are discarded through registry, logging and scoped adapters.

`scripts/coding-baselines.py` freezes six cases: understand a project, repair unchanged checks, a two-file feature, an edit near the end of a larger file, limit recovery and Stop at approval. Prepare a fresh folder; evaluate actual files/reply against the external criteria. The evaluator runs fixed local checks with an isolated bytecode cache and deadline. It does not send model requests or automatically classify unknown causes. User-account commands can reach the evaluator, so this is a development baseline rather than an independently contained adaptation trial (12.2/13.1).

The older bounded live probe recorded in acceptance showed a five-operation repair with an explicit allowance. The 2026-10-06 follow-up addresses the ordinary four-operation default after the real HTML task paused before validation. See [task-loop qualification](../qualification/task-loop.md) for current evidence and remaining gaps; it does not establish broad coding competence.

See [automatic task continuation](automatic-task-continuation.md) for storage, projection and recovery details.
