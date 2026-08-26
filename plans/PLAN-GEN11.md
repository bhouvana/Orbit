# GEN 11 Implementation Plan — Reproducible Workspaces

Scope per roadmap (`CLAUDE.md` §32 GEN 11) and directive §15: build an environment reproduction system on top of GEN 10's snapshots. "Do not reinvent package managers" (directive, explicit) and "do not claim bit-for-bit reproducibility unless the system can actually guarantee it" (directive §41).

## Two decisions asked/named up front (workflow step 3/4)

1. **Report-only vs. execute.** Asked the user explicitly (a real §44 scope/security fork, not an ordinary implementation choice) — a reproduction system that only prints a diff is safe but limited; one that runs real commands on the developer's machine is more useful but a real destructive-operation surface (§42). **User chose: execute, gated behind an explicit `--apply` flag.**
2. **Where execution happens: CLI-side, never through Core.** Not asked — a direct consequence of an existing, already-documented constraint (`docs/threat-model.md`'s "Core must not act as a confused deputy," directive §23), not a new architectural fork. Core may run elevated (for ETW). If Core itself shelled out to `rustup install ...`, a reproduction request from an *unelevated* CLI invocation would run with Core's elevated privilege — a real confused-deputy path. Core computes and returns the plan (which command, which args) as plain data over IPC; the CLI (running at whatever privilege the developer actually invoked it with) executes it, using nothing but `std::process::Command` (stdlib — no new CLI dependency, since the CLI never needs to *compute* the plan, only run what Core already decided).

## What "reproduction" actually means this generation

A **plan**, not an action taken automatically: for each component in a saved snapshot whose recorded `actual_version` differs from what's actually installed right now, report the gap and, only for ecosystems with a real, already-installed, safe manager, the exact command that would close it. **Never invents or installs a version manager itself** — if `rustup` (or any future manager) isn't already on `PATH`, no command is offered, full stop. This generation verifies exactly one such manager for real: **Rust via `rustup`**, confirmed present and working on this dev machine (`rustup 1.29.0`, real `rustup install <version>` semantics). No Node/Python/Go/Java/.NET version-manager command is generated — this environment has no `nvm`/`fnm`/`pyenv-win` to verify against, and shipping an unverified command generator for a tool that can't be tested here would violate the "verify against reality, not documentation alone" discipline every ETW generation already established. The gap is still reported for those ecosystems, just without an executable command.

**No claim of bit-for-bit reproducibility anywhere in this generation** — a `rustup install` only guarantees the *compiler* version matches; dependencies, OS patches, and everything else a real environment includes are out of scope, and the CLI/ADR say so explicitly rather than implying more than is true.

## Scope (this generation only)

- `orbit-snapshot`: `ReproductionPlan`/`ReproductionStep`, `reproduction_plan(snapshot, root)` — compares each snapshot component's `actual_version` against a fresh `orbit_workspace::environment()` read of the same kind right now; only emits a step where they differ.
- IPC: `RequestBody::SnapshotReproducePlan{path, id}` (read-only, safe through Core regardless of Core's own privilege — it only *computes*, never executes) / `ResponseBody::SnapshotReproducePlan`.
- CLI: `orbit snapshot reproduce <path> <id> [--apply]`. Without `--apply`: prints the plan only. With `--apply`: additionally runs each step that has a command, via `std::process::Command` (never a shell — `Command::new(program).args(args)`, so there is no shell-injection surface even though a version string ends up in an argv slot), prints what it's running and the real exit result for each.

## Explicitly deferred

- Any reproduction command for Node/Python/Go/Java/.NET — no verifiable manager on this machine (see above). The gap still shows; no command is fabricated.
- Package-level reproduction (pinning exact dependency versions, not just the toolchain) — a real, materially bigger undertaking (would need per-ecosystem lockfile manipulation), not this generation's slice.
- Any notion of "fully reproduce this workspace on a different machine" — this generation only closes the gap between a snapshot and *the same machine's* current state.
- Container/WSL reproduction — same limitation `environment()`/snapshots already carry forward from GEN 9/10.
- An interactive confirmation prompt beyond the `--apply` flag itself — matches the project's scriptable-CLI style (no other command prompts either), and typing the flag is already the explicit, deliberate act directive §42 asks for.

## Files touched

- `crates/orbit-snapshot/src/lib.rs` — `ReproductionStep`, `ReproductionPlan`, `reproduction_plan()`, `reproduction_command()`, `full_version_key()`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::SnapshotReproducePlan`, `ResponseBody::SnapshotReproducePlan`, `ReproductionStepInfo`.
- `crates/orbit-core/src/server.rs` — one handler, read-only.
- `crates/orbit-cli/src/main.rs` — `orbit snapshot reproduce <path> <id> [--apply]`; execution happens here, using stdlib `Command` only — no new crate dependency.
- `docs/adr/010-environment-reproduction.md` (new, written after verification).
- `docs/threat-model.md` — this is the first generation where a CLI invocation can mutate the developer's machine beyond `%LOCALAPPDATA%\Orbit\`; worth a real update.
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [ ] `cargo build --workspace` clean.
- [ ] `cargo test --workspace` passes, including a real (not mocked) test: a snapshot with a deliberately-wrong recorded Rust version produces a real `rustup install <version>` step, verified against this machine's real `rustup`.
- [ ] Real binaries: `orbit snapshot reproduce . <id>` against this repo, without `--apply` (report only, verified no process spawned beyond the `rustup --version` probe) and — only if the user chooses to actually run it — with `--apply` against a real, low-risk version delta.
- [ ] ADR-010 written.
- [ ] Status docs updated, including `threat-model.md`.
