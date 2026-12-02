# Harness compatibility batches

Implementation authorized 2026-10-29, with one commit after each batch. HC00's
isolated feasibility probes and HC01's native/synthetic gates pass. This track is independent of
the existing EH sequence and does not close its pending qualification.

[Target contracts](../../design/harness-compatibility.md) own architecture and
invariants. [Research](../../research/2026-10-29-harness-history-plugin-compatibility.md)
owns upstream evidence. The named plugins are representative tests for reusable
API families; support must not become an allowlist of plugin-specific ports.

See the [continuation guide](continuation.md) for the paused HC07 checkpoint and
Windows transfer instructions. The table below owns current status.

| Batch | Outcome | Dependencies | Status | Commit |
| --- | --- | --- | --- | --- |
| [HC00](hc00.md) | Frozen contracts and executable feasibility probes | None | Complete; production integration is separate | `6298eb2` |
| [HC01](hc01.md) | Channel-neutral native conversation lifecycle | HC00 | Complete; real channel/delivery qualification remains separate | `a6fa3e6` |
| [HC02](hc02.md) | Plugin bundles and portable Codex skills | HC00 | Complete for the declared Windows and fixture matrix | `6f9c406` |
| [HC03](hc03.md) | DSH host, native AgentFactory and core service APIs | HC01, HC02 | Complete for the declared Windows runtime and fixture matrix | `e589f1d` |
| [HC04](hc04.md) | Source-preserving history import and native continuation | HC01 | Complete for the declared readers and Windows fixture journey | `eb4244a` |
| [HC05](hc05.md) | IM delivery, shared learning and native companionship | HC03 | Complete for the Windows text-only fixture matrix | `799ddca` |
| [HC06](hc06.md) | Generic web plugin surfaces and GenUI | HC03 | Complete for the declared Windows and fixture matrix | `6d51a7e` |
| [HC07](hc07.md) | Advanced workflows and broader unchanged-plugin coverage | HC03, HC05, HC06 | Complete for the published support matrix | — |
| [HC08](hc08.md) | Integrated Windows qualification and release support matrix | HC01–HC07 | Complete for the frozen Windows fixture matrix | — |

Default execution order is HC00–HC08. HC02 can proceed after HC00 independently
of HC01, and HC04 can proceed after HC01 independently of the DSH runtime. Keep
their commits and acceptance evidence separate. Dependencies are gates, not
elapsed-time estimates; scope/effort estimates follow HC00 measurements.

## Working and completion policy

- Inspect Git status/current owning code and preserve unrelated work before each
  batch. Treat listed source areas as responsibility boundaries; freeze exact
  files and test commands before edits. Use CodeGraph where indexed.
- Commit unit: one completed HC batch, with an English message, as requested by
  the user. Preserve batch gates and report any changed batch boundary.
- Checkmarks require the observable result and its realistic failure/recovery
  cases. Store raw receipts under ignored `output/`; report routine checks in the
  task response. Record material design changes and unresolved gates in the batch.
- Use credential-free fixtures first. Real models/accounts need an explicit
  suitable choice, bounded usage and isolated data. No private profile migration
  or external messages are implied by this plan.
- Follow [CONTRIBUTING.md](../../../CONTRIBUTING.md) for focused checks and normal
  `python scripts/desktop.py build` / `launch`. Save and inspect affected renders;
  distinguish fixtures, native interaction, live models and real channels.
- Update the owning feature contracts and qualification boundary when behavior
  actually changes. A generic runtime startup or parsed manifest is not proof of
  plugin functionality. Failed probes retain evidence and block dependent work.
- Capture delivered commits in the index on the next documentation update;
  never fabricate the current commit's identity before committing it.

The first delivery slice is HC01–HC04 with its declared support matrix. HC05–HC07
add the companion/channel and deeper ecosystem goals; HC08 is the umbrella exit.
An earlier slice does not establish full DS Bot or arbitrary-future-plugin support.
