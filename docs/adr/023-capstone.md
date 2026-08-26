# ADR-023 — The Windows Developer Workspace (Capstone, GEN 20)

Status: accepted
Generation: GEN 20
Date: 2026-08-26

## Problem

Roadmap (`CLAUDE.md` §32 GEN 20, the final planned generation): "`clone → orbit init → understand → validate environment → launch services → observe → explain → snapshot → reproduce on another machine`. The final system should feel like a missing layer of Windows."

## Context

Walking the named flow against what already existed (GEN 1-19) before writing any code found three real gaps, not a finished checklist needing only a demo:

- **`orbit init`** doesn't exist — `discover`/`env`/`services` (GEN 2/9) exist separately; nothing composes them into the one unified view directive §4's own example table describes.
- **`orbit validate`** doesn't exist as an explicit pass/fail — `orbit env` already computes `ToolchainStatus.matches` (GEN 9), but nothing turns that into a real, scriptable exit code.
- **"launch services"** doesn't exist at all — Orbit has only ever *listed* services (GEN 9), never started one. Real inspection of GEN 13's `orbit build` (ADR-016) shows this isn't actually a new mechanism: spawning a command and tracking its live process tree is exactly what launching-and-observing a service needs, and this project already has a working, tested implementation of exactly that.

## Decision

**`orbit init <path>`**: CLI-side composition of three existing requests (`WorkspaceDiscover`, `Environment`, `Services`) — three real IPC round trips (~200µs each, GEN 14/17) rather than a new combined Core-side request; the Core-side surface a combined request would add isn't worth the ~0.5ms saved. Each section reuses `print`'s existing formatting verbatim, so no output logic is duplicated.

**`orbit validate <path>`**: reuses the existing `Environment` request; the CLI interprets `ToolchainStatusInfo.matches` (already real, from GEN 9) as a real pass/fail with a real exit code. A component with no declared version constraint is `skip`, not a failure — nothing to validate against. No new Core-side logic at all.

**`orbit services launch <cwd> -- <command> [args...]`**: literally the existing `build()` CLI function, called under a new verb. This project doesn't guess at *which* command starts a workspace's services any more than GEN 13 guessed at a build command across ecosystems, or ADR-010 guessed at a Docker image name — the explicit `-- <command>` contract carries over unchanged. Reusing `build()` rather than writing a parallel "launch" implementation is the honest choice: the two things really are the same capability (spawn a command Orbit doesn't invent, track its real process tree, report what happened) under different names for different workflow moments.

**The capstone deliverable is a real, literal walkthrough**, not more code for its own sake: a real `git clone` into a temp directory, then every named flow step run for real against it, with real output captured verbatim in `docs/research/gen20-capstone-walkthrough.md` — including a real, deliberately injected validation *failure* (a fake `rust-version` appended to the clone's own `Cargo.toml`, never this repo's real manifest), not only the pass case, and an honest accounting of a real gap the walkthrough surfaced (workspace-filtered `diagnose` showing 0 events for a real, just-recorded `build.start`/`build.report` pair, because unelevated correlation can't match an already-exited pid — the same GEN 8 limitation, now visible in the capstone flow itself rather than only in an isolated test).

## Implementation

- `crates/orbit-cli/src/main.rs` — `init()`, `validate()`, `services launch` (routes to the existing `build()`), `USAGE` updated.
- `docs/research/gen20-capstone-walkthrough.md` (new) — the real, literal walkthrough, output pasted verbatim.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 132 tests passing, unchanged (CLI-only generation, no library code touched). The walkthrough itself is the primary verification artifact for this generation — every command in it ran for real: `git clone` (local, real), `orbit init` (real three-section composed output), `orbit validate` (both the real pass case and a real injected fail case, exit codes 0 and 1 both observed), `orbit services launch` (a real `cargo build -p orbit-events`, spawned, tracked, reported), `orbit events`/`orbit diagnose` (real, including the honest unelevated-correlation gap noted above), `orbit snapshot create`/`orbit snapshot reproduce` (real round trip, real "already matches" result for a same-machine, seconds-old snapshot). The temp clone and its snapshot storage were removed after the walkthrough — nothing left behind in `%LOCALAPPDATA%\Orbit\` beyond what a real user's own workflow would already produce.

## Performance implications

None new — every command this generation adds is a thin composition or direct reuse of already-measured request paths (GEN 14/17/18).

## Security implications

None new — `init`/`validate`/`services launch` are all real clients of the exact same IPC protocol, subject to the exact same GEN 17 ACL fix; no new trust boundary, no new mutation path beyond what `build()` already had (spawning a caller-specified command at the caller's own privilege, never Core's).

## Failure modes

`init`/`validate` degrade per-section: an `Error` response from any one of the three composed requests in `init` is printed and the walkthrough continues to the next section rather than aborting the whole command — a workspace that fails environment detection but has real services running still gets a real services listing. `validate` exits cleanly (real `Err` string, CLI exit code 1) on a Core communication failure, same as every other command.

## Alternatives rejected

Auto-detecting "what are this workspace's services" (parsing `docker-compose.yml`, a `Procfile`, etc.) instead of an explicit `-- <command>` — rejected for the same real, evidenced reason `build` already rejected it (ADR-016) and ADR-010 rejected guessing a Docker image name: this project's own history (GEN 6's MOF provider, GEN 11's WSL canonicalize bug, GEN 16's `PIPE_NOWAIT`) is a repeated demonstration that guessing at platform/ecosystem specifics without real verification goes wrong. A new Core-side combined `Init` request — rejected, see Decision; three cheap round trips beat a new, permanently-maintained wire-protocol surface for a real cost of half a millisecond.

## Limitations

**No literal cross-machine reproduction re-demonstration** — no second machine in this lab; GEN 11's own real `--apply` run (a genuine `rustup install` of a different signed release, verified by content) remains the strongest real evidence this project has that the mechanism works, cited rather than uselessly re-run against a workspace with no real drift. **"Launch services" has no service-specific semantics** — it is `build` under a different name; a real, distinct service-lifecycle model (start/stop/restart, health checks) is a genuinely bigger, separate, unbuilt capability, not claimed here. **This ADR does not claim Orbit is "production ready" or literally "a missing layer of Windows."** Per directive §41 (Honesty Rule), restated here as the closing statement of the whole roadmap: this generation demonstrates, with real, captured evidence, that Orbit's twenty generations of separately-built, separately-verified capabilities compose into one coherent, real, working end-to-end flow on this one real Windows machine — a genuine, evidenced achievement, and a categorically smaller claim than "finished product." The gaps this document and its companion walkthrough name (unelevated correlation, no cross-machine test, no real service-lifecycle model, tail-latency questions from GEN 18, connection-flood bounding from GEN 17) are real and remain real after this generation — recorded, not resolved by writing this ADR.
