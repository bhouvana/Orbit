# GEN 12 Implementation Plan — Diagnostic Engine

Scope per roadmap (`CLAUDE.md` §32 GEN 12) and directive §17/§18: "evidence collection, timeline reconstruction, resource attribution, anomaly detection, explanation generation." `docs/repo-structure.md` already reserves `crates/orbit-diagnostics/` for this generation.

## The honesty constraint that actually shapes scope

Directive §17's own illustrative example ("build takes 48 seconds... 31.4s filesystem activity, 8.2s compiler execution...") implies per-operation *duration* attribution. Orbit's ETW events (GEN 5-7) are **point events** (a create fired, a connect fired) — they carry a timestamp, not a start/end span, so "31.4s of filesystem activity" isn't a number this project can honestly produce yet. Directive §41 (never claim what isn't backed by evidence) and §16 ("distinguish observed change from inferred cause") both bear directly. What *is* real and computable from data already in the event bus: event counts, first/last-seen timestamps per pid, and rate-based anomaly detection (a real, evidence-grounded technique — this project's own GEN 7/8 research already found and investigated a real ~900 events/sec burst using exactly this kind of reasoning). Build-specific "why is my build slow" analysis is explicitly GEN 13 (Build Intelligence)'s job, not this one — no build-start/build-end event exists yet to anchor it.

## Scope (this generation only)

- **New crate `orbit-diagnostics`** (per repo-structure.md's pre-plan) — depends on `orbit-events` (operates on real `Event` timestamps/pids, not the wire-flattened form), same domain-crate-depends-on-domain-crate precedent `orbit-snapshot` already set.
- **Resource attribution**: per-pid event counts, broken down by category (`file`/`process`/`network`/`ipc`/`workspace`/`snapshot`/`query`/`other`, derived from the existing `operation` string's dotted namespace — no new tagging needed).
- **Timeline reconstruction**: first-seen/last-seen timestamp per pid, and an overall window start/end — real data already on every `Event`, just not aggregated yet.
- **Anomaly detection**: bucket events by second, flag a second whose count is a large multiple of the window's average as "elevated event rate" — explicitly documented as a threshold heuristic, not a statistical model, and never labeled a "problem" (directive §16's causality warning) — just a real, evidenced observation the reader can investigate further, the same way GEN 7/8's own burst finding started.
- **Explanation generation**: `explain()` assembles the above into one structured `Explanation`, reusing GEN 8's exact workspace-correlation logic (`pid_belongs_to_workspace`) to select which events are in scope — extracted into a shared helper so `Events` and the new `Diagnose` request use the identical filter, not two copies.
- IPC: `RequestBody::Diagnose { workspace, limit }` / `ResponseBody::Diagnosis`. CLI: `orbit diagnose [limit] [workspace-path]`, mirroring `orbit events`'s argument shape.
- Best-effort process-name labeling per pid (a live `orbit_process::snapshot()` lookup, same pattern `Services` already uses) — cosmetic, not load-bearing; `None` for an already-exited pid.

## Explicitly deferred

- Per-operation duration/timing breakdown (directive's own "31.4s filesystem activity" example) — needs span data (start+end) Orbit's event model doesn't have yet; revisit if/when a producer starts emitting paired start/end events with a shared correlation id (the multi-event correlation ID GEN 8 also deferred, still no real producer for it).
- Build-specific analysis — GEN 13's job by name.
- Causal *explanation* beyond "these events happened, in this order, from these processes" — directive §16 explicitly forbids claiming causality without evidence; this generation reports correlation and timing, not inferred cause.
- Any persistence of diagnoses — query-fresh over the existing in-memory event bus, same lifetime contract as `Events` already has (ADR-011).

## Files touched

- `crates/orbit-diagnostics/` (new crate) — `Explanation`, `PidActivity`, `Anomaly`, `explain()`, `category_of()`.
- `Cargo.toml` (workspace root) — add `orbit-diagnostics` to `members`.
- `crates/orbit-core/src/server.rs` — extract `pid_belongs_to_workspace`'s use into a shared `events_for_workspace()` helper; new `Diagnose` handler.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Diagnose`, `ResponseBody::Diagnosis`, `ExplanationInfo`, `PidActivityInfo`.
- `crates/orbit-cli/src/main.rs` — `orbit diagnose [limit] [workspace-path]`.
- `docs/adr/015-diagnostic-engine.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [ ] `cargo build --workspace` clean.
- [ ] `cargo test --workspace` passes, including real tests: category derivation against real operation strings already emitted elsewhere in this codebase, a real anomaly test using a real injected burst pattern.
- [ ] Real binaries: `orbit diagnose` against a running Core with real IPC activity in its event bus shows a real, correct breakdown.
- [ ] ADR-015 written.
- [ ] Status docs updated.
