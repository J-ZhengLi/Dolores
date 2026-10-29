# Pinned upstream probe source

`inbox.ts` is an unmodified copy of
`packages/core/agent-loop/src/inbox.ts` at DeepSeek Harness commit
`f3803c96974ad4a94195fb97e5c637e9c2a3afe3`:
<https://github.com/deepseek-ai/deepseek-harness/blob/f3803c96974ad4a94195fb97e5c637e9c2a3afe3/packages/core/agent-loop/src/inbox.ts>.

Copyright 2026 DeepSeek, MIT; the adjacent LICENSE retains the notice. Its SHA-256
is pinned in `../../baseline.json` and checked by the conformance suite.
The source is used by HC00 to preserve and compare real synchronous inbox
semantics. This internal file is not a promised public upstream import path.
HC03 must explicitly package/version any reused implementation. No stock DSH
driver or model provider is loaded by these probes. Node's experimental TypeScript
transform is probe tooling only; production packages will contain built JS.
