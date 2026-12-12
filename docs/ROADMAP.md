# Current roadmap

Use this page to locate active work. The selected batch owns its checklist and
status; this page owns priority and exclusions. Existing behavior belongs in the
user guide/architecture, not in repeated delivery summaries here.

## Active work

Next priority is [Dolores as a dependable daily driver](plans/daily-driver/README.md).
Start with a repeatable coding baseline in ordinary project chat. Use the
failures to guide fixes, then qualify the integrated Windows journeys in EH10
and measure live-model results separately. Defer new customization and broader
plugin coverage during this work.

The [harness compatibility plan](plans/harness-compatibility/README.md) retains
its own gates. HC07 is in progress and HC08 is planned.
[HC00](plans/harness-compatibility/hc00.md) feasibility probes and
[HC01](plans/harness-compatibility/hc01.md) native lifecycle integration pass their
declared gates. [HC02](plans/harness-compatibility/hc02.md) plugin bundles and
[HC03](plans/harness-compatibility/hc03.md) DSH services pass their declared Windows
and fixture gates. [HC04](plans/harness-compatibility/hc04.md) history import and
native continuation pass the declared fixture and Windows reopen gates.
[HC05](plans/harness-compatibility/hc05.md) passes the Windows text-only channel
fixture gates. [HC06](plans/harness-compatibility/hc06.md) passes the declared
Windows GenUI and read-only dsh-im panel gates.
The [target contracts](design/harness-compatibility.md)
preserve Dolores's conversation, memory and companionship ownership while aiming
for reusable Codex/DSH plugin APIs and history migration.

The [everyday harness batch index](plans/everyday-harness/README.md) is the source
of truth for batch status. EH00–EH09 have delivered their declared scopes.

- [EH10 integrated qualification](plans/everyday-harness/eh10.md) remains pending.
  [EH09](plans/everyday-harness/eh09.md) passes its bounded Windows/fixture gates;
  broader daily-use and release acceptance remain in EH10.
- Read the [umbrella scope](design/everyday-harness-implementation-plan.md) only
  for cross-batch scope or dependency decisions; ordinary fixes use their feature
  specification and current code.

Implementation does not close a qualification gap automatically. Consult the
[acceptance limits](ACCEPTANCE.md) when a task or release depends on one.

## Scope and exclusions

Preserve existing Flutter/Rust features and user data. New requirements need an
explicit scope decision; a historical plan is not authorization to start work.
H21 remains excluded from EH. The new HC plan reopens channel-bound conversation
input and decisions for the requested IM integration; a general remote-supervision
application remains deferred.

Separate qualification/authorization is required for non-Windows releases,
signing/public updater, cloud sync, a marketplace, bundled model hosting,
unattended native core replacement and unattended swarms. Outbound remote MCP
is included in EH09; that does not enable remote control of Dolores.

Detached developer views retain their held-backend/single-window fallback.
Manual scheduled-task creation UI remains deferred; chat is the creation surface.
Full VS Code extension compatibility, debugger, remote development, notebooks and
advanced destructive Git history rewriting remain outside the developer workspace.

## Historical plans

Earlier milestone numbers, layout explorations, completed brick sequences and
their original gates are retained in [Git history](IMPLEMENTATION_HISTORY.md#roadmap-and-delivery).
Use current feature specifications for behavior; historical layouts and old
“next” instructions do not override today's task.
