# ADR-027 — `process kill` / `services stop` (post-roadmap)

Status: accepted
Generation: post-roadmap (continuation of the "Orbit 2.0" pitch — see ADR-024/025)
Date: 2026-08-26

## Problem

ADR-025 flagged `process kill`/`services stop`/`restart` as a new, mutating, safety-relevant capability requiring its own explicit confirmation, not folded into read-only visibility work. The user explicitly authorized it. This ADR is that real fork, designed and built with the safety weight it needs, not skipped because authorization was given.

## Context

Orbit has never terminated a process before this. Every mutating capability this project has built (GEN 11's `snapshot reproduce --apply`, GEN 11's WSL image import, GEN 13/20's `build`/`services launch`) shares one architectural rule: Core may run elevated (the ETW case), so any action that actually changes machine state runs at the *caller's* real privilege, in the CLI, never proxied through Core — otherwise an elevated Core becomes a confused deputy for an unelevated caller. Killing a process is the most consequential mutation this project has built yet (irreversible, can target the wrong thing, can target something critical) — the same architectural rule applies with more force, not less.

## Decision

**Execution**: `TerminateProcess` called directly from `orbit-cli`, never through Core. `PROCESS_TERMINATE` — verified against Microsoft's own "Process Security and Access Rights" reference before writing any code, not assumed — is the real, minimal access right needed.

**Real safety guards, not cosmetic ones**:
1. **Dry-run by default.** Without `--yes`, `process kill`/`services stop` only resolve and print what they *would* kill (name, pid, real image path, looked up fresh via `ProcessList`) — the same "plan first" pattern `snapshot reproduce`/`--apply` already established.
2. **Hard refusal of pid 0 and pid 4** — the System Idle Process and the System process, real, well-known, unconditional.
3. **Hard refusal of this CLI's own pid.**
4. **Hard refusal of Core's own pid**, resolved fresh via a real `Status` request each time (never cached, never assumed) — a kill tool that can take out the service reporting its own result, mid-report, is a real, avoidable footgun.

**`services stop`** is a literal alias to the same function under the service-oriented name — a running service *is* a process in Orbit's own model, not a second mechanism. **`restart` is deliberately not built**: Orbit has no real, non-guessed way to learn what command would relaunch an arbitrary external process it didn't itself start — the same "don't guess a canonical command" reasoning ADR-010 (Docker image names) and ADR-016 (build commands) already established, applied a third time. A process Orbit *did* launch (`services launch`/`build`) can already be relaunched by the caller just running that same command again — no new capability needed for that case.

## Implementation

- `crates/orbit-cli/Cargo.toml` — `windows` crate (`Win32_Foundation`, `Win32_System_Threading`), used only by the CLI, never by Core, matching the confused-deputy architecture above.
- `crates/orbit-cli/src/main.rs` — `process_kill()`, `process kill <pid> [--yes]` and `services stop <pid> [--yes]` match arms, `USAGE` update.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 133 tests, unchanged (no library code touched — this is entirely CLI-side by design). Real binaries, all four real safety/behavior claims checked directly, not assumed:
- `orbit process kill 0` → real refusal, no attempt made.
- `orbit process kill <Core's real, freshly-queried pid>` → real refusal, Core kept running.
- A real disposable `cmd.exe` process spawned for the test: `orbit process kill <pid>` (no `--yes`) → printed the real target (name, pid, path), process confirmed still alive via `tasklist` afterward.
- The same pid, `orbit process kill <pid> --yes` → real `TerminateProcess` call, process confirmed gone via `tasklist` afterward.

## Performance implications

None — a manually-invoked, one-shot mutating command, not a hot path.

## Security implications

This ADR *is* the security-implications record. The confused-deputy avoidance (execution in the CLI, never Core) is the load-bearing decision: an elevated Core could otherwise be used by an unelevated caller to terminate a process that caller couldn't terminate on their own (e.g., another user's process, or a protected process) — `OpenProcess(PROCESS_TERMINATE, ...)` called from the CLI is subject to the exact same Windows access-control checks any other unprivileged caller would face, so this capability grants nothing beyond what the invoking user could already do with Task Manager or `taskkill`. The dry-run default and the hard pid refusals are defense against operator error (wrong pid, fat-fingered command), not against a hostile caller — Orbit was never the security boundary here; the OS's own process ACLs are.

## Failure modes

`OpenProcess`/`TerminateProcess` failures (already exited, protected process, insufficient rights against another user's process) surface as a real `Err` with the underlying Windows error text, exit code 1 — not a crash, not a silent no-op. A `ProcessList`/`Status` lookup failure during the pre-kill checks degrades to "target not currently visible" / skips the Core-pid guard respectively (best-effort, matching every other Orbit query's degrade-not-fail contract) rather than blocking the whole command.

## Alternatives rejected

Routing the kill through Core (a new `RequestBody::ProcessKill`) — rejected outright: this is exactly the confused-deputy shape directive §23 and every prior mutating-operation ADR in this project already warns against. A `restart` capability guessing a relaunch command — rejected, see Decision.

## Limitations

**The Core-pid guard is skipped if Core is unreachable** (no `Status` response to check against) — a real, narrow, low-probability gap (Core would need to be down, and a coincidentally-reused pid would need to belong to something worth protecting) rather than a hardened invariant; not fixed here, named honestly. **No confirmation beyond `--yes`** — no interactive prompt, no "type the process name to confirm" ceremony; `--yes` is the same bar `snapshot reproduce --apply` already set for this project's other real mutations, kept consistent rather than inventing a heavier ritual for this one. **`restart` genuinely does not exist** — see Decision; not a placeholder, not partially built.
