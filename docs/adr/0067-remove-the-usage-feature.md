# ADR-0067: Remove the Usage Feature

- **Status:** Accepted
- **Date created:** 2026-12-26
- **Date modified:** 2026-12-26
- **Supersedes:** [ADR 0020](0020-usage-terminal-ui.md), [ADR 0033](0033-telemetry-on-by-default.md), [ADR 0041](0041-retire-playbook-telemetry.md), [ADR 0048](0048-collector-daemon-started-by-commands.md) and [ADR 0061](0061-opt-in-usage-sync.md).
- **Amends:** [ADR 0022](0022-effort-auto-tune-from-evidence.md), [ADR 0024](0024-session-management-view-and-lifecycle.md), [ADR 0038](0038-one-release-line.md) and [ADR 0039](0039-release-workflow.md).

## Context

Up to 0.45.0, playbook had a usage feature. A collector process received Claude Code's OpenTelemetry export and wrote token and cost rows into `data/usage.db`. The `pbtop` dashboard and `playbook usage` read those rows. `playbook sync` and the `pbsync` helper copied them between machines. `effort suggest` and `effort apply` tuned agent effort from them, and the status line and auto-cost budgets read month totals from them.

The collector was the main cost. Every session start, `playbook cc` and most commands could start it or probe it. Users saw many playbook processes using CPU and memory, and each fix to the start rules (ADR 0043, then ADR 0048) moved the problem without removing it. The user decided to drop the dashboard and rebuild the status line totals from what Claude Code already sends to the status line.

ADR 0050 stays: playbook reads no token and calls no Anthropic endpoint.

## Decision Drivers

- The collector is a long-lived process that hooks and commands start. Removing it removes the CPU and memory problems at the source.
- Claude Code passes `cost.total_cost_usd` to the status line command on every render. That is enough for a per-session cost and a local month total, with no export and no listener.
- `pbtop`, `pbsync` and the telemetry crate added two release assets per target, a tap formula, a Nix package and a crate of their own.

## Considered Alternatives

### Keep the dashboard, fix the collector again (effort: M)

- Make the collector start only from `pbtop` and stop on idle.
- Trade-offs: keeps the dashboard. The status line and the budgets still need a source while the collector is off, so they would need the status line path anyway.

### Move the dashboard into a separate repo (effort: L)

- Ship `pbtop` and the collector as their own tool.
- Trade-offs: no process cost for playbook users who do not install it. It keeps a second release line, a tap formula and the shared crate for a feature the user wants to stop using.

### Remove the feature and read the status line input (effort: L)

- Delete the collector, `pbtop`, `playbook usage`, `playbook sync`, `pbsync`, `effort suggest` and `effort apply`.
- The status line upserts each session's cost into `data/playbook.db` and sums the month from it. A CI job refreshes the embedded model prices each week.
- Trade-offs: the history in `usage.db` is no longer shown. Totals cover only sessions this machine rendered, from the first render after the upgrade.

## Decision

We remove the usage feature. The status line becomes the only source of cost: it writes one row per session into the `session_cost` table of `data/playbook.db` and keeps day totals in `day_cost`. `playbook sessions` lists the rows the hooks record in the same file. `effort choose` only raises effort. The release ships `playbook` and `pbdoc`, with no `pbtop` or `pbsync` archive, tap formula or Nix package.

We rejected fixing the collector again because the status line would still need its own source, and two sources for the same total is the state that caused the drift. We rejected a separate repo because the user plans to stop using the dashboard.

Changes to the amended records:

- ADR 0022: the evidence stage is gone. `effort choose` keeps its raise rules, and `effort reset` undoes an older `effort apply`.
- ADR 0024: the session list comes from the session rows in `playbook.db`, not from `usage.db`. Codex sessions no longer show.
- ADR 0038 and ADR 0039: a release has four `playbook` binaries, three `pbdoc` archives, `release-notes.json` and `SHA256SUMS`. The release workflow fails if the tap formula still has a `pbsync` resource.

## Consequences

- No playbook process runs between commands. The `collector-retired` migration stops a collector an older version left running, and `sync-retired` deletes the sync files and a script-installed `pbsync`.
- `usage.db` stays on disk. `playbook gc` names it, and the user deletes it by hand.
- After the upgrade, the local month total starts at zero, and each session shows `-` for cost until its next render.
- A standalone `pbtop` from an older release keeps working on the old `usage.db` until the user removes it (`brew uninstall pbtop`, or delete the file).
- The `tui`, receiver and ingest code stay as dead code until later pull requests delete them. They change no behaviour.

## Architecture Diagrams

Current state (0.45.0):

```mermaid
flowchart LR
  CC[Claude Code] -- OTLP export --> COL[collector process]
  COL --> UDB[(usage.db)]
  UDB --> PBTOP[pbtop and playbook usage]
  UDB --> SL[status line totals]
  UDB --> EFF[effort suggest]
  UDB <--> SYNC[pbsync] <--> REMOTE[(remote database)]
  HOOKS[hooks] --> SDB[(sessions.db)]
```

Proposed state:

```mermaid
flowchart LR
  CC[Claude Code] -- status line input --> SL[status line]
  SL --> PDB[(playbook.db: session_cost, day_cost)]
  HOOKS[hooks] --> PDB2[(playbook.db: sessions)]
  PDB2 --> SESS[playbook sessions]
  CI[weekly CI job] --> PRICES[embedded price list]
```
