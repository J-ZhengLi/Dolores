# Long-running coding work in Codex and DeepSeek Harness

Reviewed on 2026-12-20 against [Codex CLI 0.179.0](https://github.com/openai/codex/releases/tag/rust-v0.179.0)
and [DeepSeek Harness 0.3.0-rc.4](https://github.com/deepseek-ai/deepseek-harness/releases/tag/dsh-v0.3.0-rc.4),
a prerelease. This source review covers the named runtimes. It provides no live
completion or cost measurements.

**For Dolores, keep working while the next authorized step can advance the task.**
Count tool use for visibility. Bound repeated failures and automatic restarts
separately. A test that reveals a new defect can be useful progress even when
the test fails. Check the live build handle before rerunning a silent build.

## What this means for Dolores

Keep total tool and model counts visible. In an ordinary durable chat using
[Automatic](../design/task-budgets.md), crossing 64 model calls or 128 tool
operations should require no user action. Numeric caps remain opt-in and
independent. A saved-history summary must preserve that choice.

| Situation | Recommended response |
| --- | --- |
| Another file read advances the task | Continue. Save older receipts in the background. |
| A test exposes a different defect | Use the new evidence, repair the defect and rerun the check. |
| The same failed action repeats with no change | Explain the failure and try another authorized approach. Pause if recovery runs out. |
| A build is still running | Check that job's status and output. Keep Stop available. |
| The result of a write is uncertain | Inspect the destination before deciding whether any action is safe. |
| A user limit, permission boundary or explicit Stop is reached | Preserve the evidence and respect the boundary. |

Track separate resource limits by what they protect. For example, the
[supervised command session policy](../plans/everyday-harness/eh05.md)
limits concurrent processes and captured output. Keep completed receipts
pageable so the number of past commands does not decide whether the next one
can start. Measure the disk cost of long runs separately.

## Within a turn

- Codex [marks a tool dispatch for follow-up](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/stream_events_utils.rs#L403-L426)
  and [checks for follow-up, queued input and resume work](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/session/turn.rs#L775-L806).
  I found no fixed total tool-call cutoff in this path. A configured
  [spending budget](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/rollout_budget.rs#L102-L145) accounts for usage separately.
- DeepSeek Harness (DSH) explicitly [leaves turn budgets to policy](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/core/agent-loop/README.md?plain=1#L223).
  Its [step loop](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/core/agent-loop/src/agent.ts#L331-L384) can take another step after
  [executing a batch of calls](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/core/agent-loop/src/agent.ts#L566-L579).
  [Parallelism](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/core/agent-loop/src/index.ts#L162-L176) limits simultaneous work, and the
  [timeout plugin](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/guard/timeout-policy/README.md?plain=1#L122) handles individual tools with declared deadlines.

## After a turn ends

- Codex users can [set, pause or resume a goal](https://learn.chatgpt.com/docs/developer-commands?surface=cli).
  The [idle handler](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/src/runtime.rs#L443-L503) checks that the goal is active, the
  thread is available and no deferral is pending. Its
  [continuation instructions](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/templates/goals/continuation.md?plain=1#L5-L21) preserve the objective and distinguish
  progress, waiting on a verified live job and lack of progress. A polling
  timeout calls for checking the same job again before considering a restart.
- DSH [flushes pending state and checks for competing input](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/goal-round-driver/src/index.ts#L105-L162),
  then [waits for active descendants and reserves one follow-up](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/goal-round-driver/src/index.ts#L172-L208).
  The default [256-round allowance](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/goal/README.md?plain=1#L46) counts only
  [goal prompts admitted to history](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/goal-round-driver/README.md?plain=1#L71-L73). Each can trigger many tool
  calls. Exhaustion records a `round-limit` blocker. The driver
  [leaves provider and storage failures for explicit recovery](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/goal-round-driver/README.md?plain=1#L128-L129).

## When work stalls

- Codex [asks the model](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/templates/goals/continuation.md?plain=1#L44-L52) to recheck the same obstacle across
  three consecutive goal turns before declaring a blocker. The runtime has
  narrower checks. It [blocks a goal](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/src/runtime.rs#L322-L348) after
  [three consecutive empty automatic turns](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/src/accounting.rs#L175-L246).
  Each must have no activity and end in an empty final response or interruption.
  A [separate counter](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/src/accounting.rs#L121-L173) tracks turns with a failed default
  `exec` handler and no successful tool. Three qualifying turns trigger a block.
  Successful tools reset this counter. [Tests](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/tests/accounting.rs#L137-L226) distinguish
  script errors from failures in the tool handler.
- DSH [reminds the model at counts 3, 5 and 8](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/guard/repeat-tool-reminder/README.md?plain=1#L12) for consecutive
  identical calls. The reminder permits the call. Successful
  [waits, job reads and user questions](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/guard/repeat-tool-reminder/README.md?plain=1#L48-L54) reset the sequence in
  the base bundle. When the model reports a blocked autonomous goal, the
  [goal tool](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/tool-goal/src/index.ts#L296-L308) requires a reason and enforces a
  [default minimum of three admitted rounds](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/tool-goal/src/index.ts#L116-L133). The
  [model judges whether the obstacle stayed the same](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/tool-goal/README.md?plain=1#L150).

## Context pressure and failed requests

- Codex [tracks the active context and compaction threshold](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/session/context_window.rs#L64-L116).
  With automatic compaction enabled, a [successful mid-turn compaction](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/session/turn.rs#L842-L925)
  lets pending work continue. The [provider configuration](https://learn.chatgpt.com/docs/config-file/config-reference)
  defaults to four HTTP retries, five stream retries and a five-minute stream
  idle timeout. [Transport fallback and an optional unbounded connection retry path](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/responses_retry.rs#L143-L205)
  can extend recovery. [Terminal turn errors](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/ext/goal/src/extension.rs#L429-L453) stop goal
  continuation, with a separate status for usage limits.
- DSH [prunes tool output when available, remeasures and summarizes if needed](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/compaction/compaction-basic/src/index.ts#L372-L395).
  Its overflow handler [requires a persisted context replacement before retrying](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/compaction/compaction-basic/src/index.ts#L229-L284)
  and defaults to [one overflow retry](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/compaction/compaction-basic/src/config.ts#L98-L109). A successful response
  clears that count. The [normal provider policy](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/llm/llm/src/retry-policy.ts#L15-L26) defaults to
  five retries for eligible failures. The [retry plugin](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/llm/llm-retry/src/index.ts#L185-L224)
  also supports a provider-selected `always` mode.

## Interruption and recovery

- Codex [rebuilds history from a compaction checkpoint and later events](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/session/rollout_reconstruction.rs#L564-L578).
  The CLI can [offer to resume stopped goals](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/tui/src/app/thread_goal_actions.rs#L97-L128). Daemon recovery
  [selects only uncancelled regular turns](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/core/src/session/daemon_recovery.rs#L13-L57) with recorded input
  and a supported single local environment.
- DSH [preserves the goal and round count across reload](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/goal/README.md?plain=1#L68-L72).
  Automatic goal work requires reactivation. A separate experimental
  [session restart plugin](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/experimental/session-auto-resume/README.md?plain=1#L26) ships disabled and
  [excludes user cancellation](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/experimental/session-auto-resume/README.md?plain=1#L49-L53).
  On a failed step DSH [preserves committed results and distinguishes unstarted calls from unknown outcomes](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/core/agent-loop/README.md?plain=1#L121).
  For an uncertain write, [verify the external result before repeating it](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/core/agent-loop/README.md?plain=1#L199-L203).

## Scope of SDK and benchmark limits

The [Codex TypeScript SDK](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/sdk/typescript/src/thread.ts#L118-L151) collects a turn.
The separate [OpenAI Agents Python SDK](https://openai.github.io/openai-agents-python/ref/run/)
counts model invocations under `max_turns`, including any tools in each
invocation. DSH [enables goals by profile](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/goal/command-goal/README.md?plain=1#L64) and omits the goal
stack from `sdk-minimal`. Its [SDK timeout](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/packages/sdk/client/README.md?plain=1#L193) can end local waiting
while runtime work continues. The DSH [continuation benchmark](https://github.com/deepseek-ai/deepseek-harness/blob/22a53e17f6b4c38096bfa655da76c46f2f9887b3/benchmarks/agent-continuation/README.md?plain=1#L7)
uses 100 turns and 800 file reads as a workload. Those numbers describe
the test fixture.
