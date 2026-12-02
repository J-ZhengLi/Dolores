# Harness compatibility handoff

Implementation paused on 2026-11-29 for a Windows PC transfer. HC00–HC06
completed their declared gates. HC07 is in progress and HC08 depends on it.
The [batch index](README.md) records completed commits and
[HC07](hc07.md) owns the remaining workflow gates.

## Restore this checkpoint

Clone `master` from GitHub. The transfer checkpoint contains the HC07 draft
and this guide. The completed HC06 batch is `6d51a7e`.

```powershell
git clone -b master https://github.com/J-ZhengLi/Dolores.git project_dolores
git -C project_dolores status --short --branch
```

For an existing checkout, fetch `origin` and fast-forward `master` after
preserving any local work. Keep the ZIP at
`output/transfer/dolores-handoff-2026-11-29.zip` if you need the fixture
evidence or an offline copy. Its `START-HERE.md` describes how to restore the
earlier offline checkpoint with the HC07 draft as working-tree edits.

## Product decisions

Dolores owns desktop navigation, agent identity, chat history, context, memory,
learning, permissions and cancellation. IM enters the same native conversation
lifecycle. The JS/Cordis compatibility host uses a Dolores-backed AgentFactory.
Compatible Cordis client surfaces can appear inside Dolores. Superpowers,
dsh-im, GenUI and DS Bot are representative tests for reusable APIs. The
[target contracts](../../design/harness-compatibility.md) and
[protocol](../../design/harness-compatibility-protocol.md) describe the ownership
and version boundaries.

- HC02–HC04 cover portable Codex skills, the reviewed DSH host and synthetic
  Codex/DSH history import with native continuation.
- HC05 covers bounded Feishu/Lark text delivery with fixtures, including private
  and group scope isolation.
- HC06 covers the pinned GenUI embed and dsh-im read-only status panel. Native
  Windows checks covered one reviewed action in the owning chat, offline
  state restoration, Microsoft Pinyin, and native Stop with a crashed renderer.
  Actual IM accounts and live models remain outside those fixture results.

## Resume HC07

1. Continue from the [pre-step checkpoint](hc07.md#pre-step-checkpoint).
   The bridge forwards the native step number and maps bounded text additions
   to attributed request context. It records expected refusals in the native
   run receipt. The Windows fixture exercises hook ordering, preserved input,
   overflow, installation isolation and cancellation. Active steering comes from
   committed inbox references. Retries with the same input batch reuse the hook
   decision and tool set.
2. Continue the context and compaction boundary. The bridge offers default
   runtime-context snapshots, projects admitted context from native receipts and
   lets a scoped policy defer automatic summaries for in-run recovery and
   initial saved-history omission within native limits.
   Request-series boundaries now follow admitted hook decisions and native
   recovery. The pinned DSH compaction methods still need native surface and
   recovery receipts. DS Bot also uses rejects for handoffs.
3. Continue the unchanged DS Bot 0.2.3 preflight. Its original archive installs
   in an isolated profile. Service start currently fails while parsing the
   patch's `web` host configuration row. Design a bounded host override through
   native capabilities. Then exercise `sessionController`, `sessionTitle` and
   `workspaceRegistry` through native authority. The exact upstream package and
   source links are in the [preflight note](hc07.md#unchanged-ds-bot-preflight).
4. HC07.2 covers attributed auxiliary jobs and the primary `llm/stream`
   waterfall. The idle agent maintenance claim has native admission,
   cancellation, and attributed model jobs for the compaction work. Continue
   the workspace and session workflows, state and memory,
   unchanged DS Bot workflows, two independent packages, and version
   update and rollback. Finish the
   [HC08 integrated Windows matrix](hc08.md) after HC07. Keep the existing
   one-completed-batch-per-commit policy.

## Rebuild and verify

Use the Windows x64 prerequisites in [CONTRIBUTING.md](../../../CONTRIBUTING.md)
and follow the [DSH runtime staging instructions](../../../adapters/dsh/README.md)
with Node 24.22.1 and the full upstream license. Stage the runtime from the
restored working tree. The HC06 stage is tied to its original source digest.
Set `DOLORES_DSH_TEST_NODE` and `DOLORES_DSH_TEST_RUNTIME` to the fresh stage's
absolute paths, then run the changed native fixture first.

```powershell
cargo test -p dolores-flutter-bridge desktop_composes_reviewed_dependencies_and_revokes_dependents_without_stopping_other_mounts --lib -- --ignored --nocapture
python scripts/check-docs.py
```

The [pinned plugin corpus](../../../adapters/plugins/corpus.json) and
`scripts/fetch-plugin-corpus.py` reproduce the public HC02 fixtures. The
archive's `evidence/` holds selected HC06 Windows images and the HC07 native
preflight receipt and digest-verified DS Bot tarball. The original workspace's
`output/hc06/` also holds the verified Windows ZIP, rebuilt runtime, and
additional fixture renders. Preserve those locally if needed for HC08
comparison. SDKs, build caches, test profiles, databases and browser data can
be regenerated in fresh ignored directories on the new machine. No preview or
fixture server from the final HC06 Stop check is still running.
