# ADR-029 — `orbit trace` (real first slice, post-roadmap)

Status: accepted
Generation: post-roadmap (continuation of the "Orbit 2.0" pitch — see ADR-024 through 028)
Date: 2026-08-26

## Problem

The pitch's flagship idea, `orbit trace`/`replay` (start/stop/live/export/replay against an arbitrary time window, with a bottleneck-explaining timeline), was explicitly flagged as generation-sized before any of this post-roadmap arc began: it needs a new paired start/end event model with real correlation IDs, something GEN 8's ADR-013 and GEN 12's ADR-015 both already named as an unbuilt gap. This ADR is the real, honest first slice — not the full vision, and said so plainly rather than overclaiming completion of something this large in one pass.

## Context

Directive §17/§18 wants a real causal timeline. GEN 13's `BuildTracker` (ADR-016) already computes exactly the thing a timeline needs a correlation key for: a live-grown set of pids belonging to one tracked window (a spawned build/service). GEN 12's `explain()` already turns that pid set's events into an aggregate (`Explanation`) — but the *raw*, chronologically-ordered event sequence itself was computed and then thrown away (only the aggregate was ever returned to the caller).

## Decision

`BuildReport`'s response gains `timeline: Vec<EventInfo>` — the exact same tracked-pid-set-filtered, chronologically-ordered (`EventBus::recent` is already oldest-first, GEN 4) event list `explain()` already consumes, now also returned raw. No new correlation-id mechanism: the tracked pid set *is* the correlation key, reused rather than reinvented. `orbit trace <cwd> -- <command> [args...]` is the same real spawn-track-report round trip `build`/`services launch` already do (`build()` gains a `show_timeline: bool` parameter, `false` for the two existing commands — unchanged behavior — `true` for `trace`), rendering the raw timeline instead of the aggregate.

**What this explicitly is not**: `trace start`/`stop`/`live` against an arbitrary, not-yet-known window; `export`/`replay` of a captured trace file; correlation across *unrelated* processes not spawned by this one call; anything resembling directive §17's "31.4s filesystem activity" duration-breakdown example (still needs paired start/end events with a shared ID, which nothing in this codebase produces — GEN 12's ADR-015 already said so, unchanged by this ADR). A real, small, honest slice: trace one command you launch, see the raw sequence of what happened while it ran.

## Implementation

- `crates/orbit-core/src/server.rs` — `BuildReport` handler maps the already-filtered `events` vec into `EventInfo` and includes it as `timeline`.
- `crates/orbit-ipc/src/lib.rs` — `ResponseBody::BuildReported.timeline` (`#[serde(default)]`).
- `crates/orbit-cli/src/main.rs` — `build()` gains `show_timeline`, `print_timeline()`, `orbit trace <cwd> -- <command> [args...]`, `USAGE` update. The two existing callers (`build`, `services launch`) pass `false` — their output is byte-for-byte unchanged.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 133 tests, unchanged (no library-level test exercises `BuildReport`'s response shape directly; existing integration tests for `build_start_then_report_round_trips_over_real_ipc` still pass unmodified, confirming the new field didn't disturb existing behavior). Real binary: `orbit trace . -- cargo build -p orbit-events` against this real repo — real spawn, real tracked pid, real chronological timeline printed (`T+0ms pid=18828 build.start`), unelevated (so the tracked set never grows past the root pid — the same honest, already-established degradation every prior generation's unelevated testing has shown, not a new gap this ADR introduces).

## Performance implications

None beyond what `BuildReport` already did — the timeline is the same `events` vec `explain()` was already iterating, now also cloned into the response instead of discarded; negligible for any realistically-sized tracked window.

## Security implications

None new — same request/response pair, same data, just returned in a second shape.

## Failure modes

Unchanged from `BuildReport`'s existing contract — a second `BuildReport` for an already-stopped tracker still returns a real (now possibly empty) `timeline` alongside a real (possibly empty) `explanation`, not an error.

## Alternatives rejected

A new `RequestBody::TraceStart`/`TraceStop`/correlation-id event field — rejected for this slice: the tracked pid set already *is* a real correlation mechanism (GEN 13); inventing a second, parallel one before the first is even fully exploited (aggregate *and* raw view) would be new complexity without a demonstrated need directive §45 would flag.

## Limitations

**Not the full `trace`/`replay` vision** — see Decision; a real, separate, generation-sized effort remains if/when pursued. **Scoped to one spawned command's tracked pid set** — cannot trace arbitrary already-running activity, only something `trace` itself launches. **Unelevated, the timeline is nearly empty** (only `build.start`, since the tracked set can't grow and `build.report` fires after the query) — the same real, already-documented unelevated degradation this whole project has shown since GEN 5, not a new gap.
