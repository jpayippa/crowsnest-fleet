# Crowsnest and firstmate upstream

> This repository is a privately kept, modified copy of [friesentius/crowsnest](https://github.com/friesentius/crowsnest), currently based on its 0.2.0 release (see [NOTICE](../NOTICE)); what follows is the original project's note about firstmate upstream.
> The remote second mate reads added here also use only documented contracts: the registry as `fm-fleet-snapshot.v1` reports it, `bin/fm-on.sh`, and read-only `ssh`.

Crowsnest lives in its own repository for now.
It is built so that it could be offered to [kunchenguid/firstmate](https://github.com/kunchenguid/firstmate) later, in whatever shape the maintainers prefer.
Nothing has been proposed upstream yet.

## The related upstream work

- Issue [#5499, "Dashboard of the entire crewmate fleet"](https://github.com/kunchenguid/firstmate/issues/5499) asks for the same thing crowsnest does: one view of every crewmate as it moves through no-mistakes and GitHub CI.
  It was triaged as ready for a PR, opt-in, as two focused changes (collect the data, then render it) that stay read-only and compose with the existing fleet and bearings surfaces.
- PR [#5562, `fm-flow-snapshot.sh`](https://github.com/kunchenguid/firstmate/pull/5562) is the collect half of that issue.
  It adds a read-only `fm-flow-snapshot.v1` JSON document with each agent's no-mistakes steps and GitHub check rollup, layered over `fm-fleet-snapshot.sh`.
  It is open and unmerged, and it has no renderer in the repository yet.

Crowsnest is a renderer, so it is the missing render half of #5499, and the natural consumer of #5562 if that lands.

## How crowsnest stays upstream-ready

- **Documented contracts only.**
  The fleet comes from `bin/fm-fleet-snapshot.sh --json`, and crowsnest refuses any schema other than `fm-fleet-snapshot.v1` with a clear error.
  It never reads `state/*.meta`, status logs or library internals.
  It reads no firstmate file directly: the fleet is refreshed on its own interval (or on demand with `r`), with no file-change trigger.
  One exception, outside firstmate: the subagents a Claude worker starts are read from Claude Code's own session files (`<claude projects root>/<worktree slug>/<session>/subagents/agent-*.meta.json` and the tail of each `agent-*.jsonl`), because no firstmate contract carries them yet.
  That source only reads, never deserializes prompt or output text, and is the first thing to drop when a contract field (below) exists.
- **No hard-coded home.**
  The firstmate home comes from `--fm-home` or `FM_HOME`, and nothing in the code names a machine, user, project or account.
  Runner directories and disks are discovered or configured.
- **A separable data layer.**
  `src/sources/` turns each command's output into the types in `src/model.rs` and knows nothing about the UI.
  A `flow` source reading `fm-flow-snapshot.v1` could replace the fleet and no-mistakes sources without touching `src/ui/`.
- **Opt-in and read-only.**
  Crowsnest is never launched by firstmate, has no action keys, runs only the read commands in `src/exec.rs`, and `tests/readonly.rs` proves it writes nothing under the firstmate home.
- **Vendor-neutral.**
  Usage shows whatever providers quota-axi reports; nothing assumes a particular agent.
- **Licensing.**
  MIT OR Apache-2.0, so the code can move under firstmate's MIT licence.

## Possible upstream shapes, smallest first

1. A small opt-in launcher, for example `bin/fm-crowsnest.sh`, that runs an installed `crowsnest` with `FM_HOME` set and prints install instructions when it is missing, plus a docs page.
   Firstmate already relies on external binaries it does not vendor (no-mistakes, quota-axi, lavish-axi), so this follows an existing pattern.
2. Contract additions to `fm-fleet-snapshot.sh` that also help bearings: a backend-neutral per-task activity field (so "stale" no longer has to be inferred), a structured `wait_until` (crowsnest currently parses `until <ISO>` from the status note), and a per-task `subagents` field (each subagent's id, depth, description, type, model, start, last write, finished flag and token count), filled by whichever harness can report it.
   The last is the long-term contract for subagents: it would replace crowsnest's direct read of Claude's session files and work for every harness, not only Claude.
3. If #5562 lands, crowsnest reads `fm-flow-snapshot.v1` instead of calling `no-mistakes axi status` per worktree, and becomes that PR's renderer.

Firstmate's shell helpers are plain bash, so vendoring Rust source into `bin/` is not a realistic shape.

## When the time comes

Open an issue on kunchenguid/firstmate first, link #5499 and #5562, and offer shape 1, rather than sending an unsolicited PR.
Any PR to firstmate must go through no-mistakes, as its contributing guide requires.
