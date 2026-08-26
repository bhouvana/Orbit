# GEN 20 Implementation Plan — The Windows Developer Workspace (Capstone)

Roadmap (`CLAUDE.md` §32 GEN 20): "`clone → orbit init → understand → validate environment → launch services → observe → explain → snapshot → reproduce on another machine`. The final system should feel like a missing layer of Windows."

## Inspection first

Walking the named flow against real, existing commands (GEN 1-19) found three real gaps, not one — every other step already existed:

- **`orbit init`**: doesn't exist. `discover`/`env`/`services` exist separately; nothing composes them into the one unified view the roadmap's own GEN 0 example table (§4) describes.
- **`orbit validate`**: doesn't exist as an explicit pass/fail. `orbit env` already computes `ToolchainStatus.matches`, but nothing turns that into a real scriptable exit code.
- **"launch services"**: doesn't exist at all — Orbit has only ever *listed* services (`orbit services`, GEN 9), never started one. Real inspection of GEN 13's `build` (ADR-016) shows this isn't actually a new mechanism: spawning a command and tracking its live process tree is exactly what launching-and-observing a service needs. This project doesn't guess at *which* command starts a workspace's services any more than it guesses at a build command (ADR-010's Docker-image-name precedent, same reasoning) — so `services launch` is `build`, exposed under the name this workflow step actually uses, not a second implementation.

## Scope this generation

1. `orbit init <path>` — CLI-side composition of three existing requests (`WorkspaceDiscover`, `Environment`, `Services`), reusing `print`'s existing formatting for each section verbatim. No new Core-side request type — three ~200µs round trips (GEN 14/17) cost less than the Core-side surface a combined request would add.
2. `orbit validate <path>` — reuses the existing `Environment` request; the CLI interprets `ToolchainStatusInfo.matches` as a real pass/fail with a real exit code (0/1). No new Core-side logic.
3. `orbit services launch <cwd> -- <command> [args...]` — literally calls the existing `build()` function under a new CLI verb.
4. A real, literal end-to-end walkthrough: `git clone` into a temp directory, then every named flow step run for real against it, output captured verbatim — `docs/research/gen20-capstone-walkthrough.md`.

## Explicitly not built

- No auto-detected "what are this workspace's services" (Docker Compose parsing, Procfile parsing, etc.) — same reasoning `build` already established: guessing at a canonical command across ecosystems has repeatedly proven wrong in this project's own history (ADR-010's Docker-image-name case). The explicit `-- <command>` contract stays.
- No new Core-side `RequestBody`/`ResponseBody` variant for `init` — pure CLI composition, see Scope.
- No literal cross-machine reproduction re-demonstration — no second machine in this lab; GEN 11's own real `--apply` run remains the strongest real evidence the mechanism works, cited rather than re-run pointlessly against a workspace with no real drift.
- No claim that this generation makes Orbit "production ready" or literally "a missing layer of Windows" — directive §41 Honesty Rule; the capstone document states plainly what was and wasn't demonstrated.

## Files touched

- `crates/orbit-cli/src/main.rs` — `init`, `validate`, `services launch` (reusing `build`), `USAGE` update.
- `docs/research/gen20-capstone-walkthrough.md` (new) — the real, literal walkthrough.
- `docs/adr/023-capstone.md` (new), status docs.

## Exit criteria

- [x] `cargo build --workspace` clean, `cargo test --workspace` passes (132 tests, unchanged — CLI-only generation).
- [x] Real, literal walkthrough executed against a real fresh `git clone`, output captured verbatim — including a real injected validation failure, not only the pass case.
- [x] ADR-023 written; status docs updated, roadmap completion noted honestly (not overclaimed).
