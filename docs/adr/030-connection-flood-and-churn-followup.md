# ADR-030 — Connection-Flood Bounding + GEN 18 Churn-vs-Count Follow-Up

Status: accepted
Generation: post-roadmap
Date: 2026-08-26

## Problem

Two real, named, open gaps from this project's own prior work, closed in the same pass because both are real, concretely scoped, and achievable without resources this session doesn't have (unlike the kernel-driver question or elevated re-benchmarking):

1. **ADR-020's own Limitations**: GEN 16's thread-per-connection fix bounds one hung connection's blast radius, but nothing bounds a *flood* of simultaneous connections — real, unaddressed.
2. **ADR-021's own Limitations**: GEN 18's process-churn benchmark conflated process *count* with active spawn *churn* — real, named as a concrete future experiment.

## Decision — connection-flood bounding

`ServerState` gains a real `active_connections: AtomicUsize`. The accept loop increments it *before* spawning a connection's thread; if that would exceed `MAX_CONCURRENT_CONNECTIONS` (64 — generous headroom above any real concurrent-client count this project has ever produced, not a number picked to sound safe), the connection gets a real `Error` response ("server busy... try again") and is dropped *without* spawning a thread — real backpressure, the exact mitigation `docs/threat-model.md`'s own IPC Denial-of-Service row already named ("bound connection count") and never implemented. `ConnectionSlot`, an RAII guard, decrements the counter on every real exit path from a connection's thread (normal return or a panic unwinding through it) — the same "can't forget to release" pattern `HandleGuard` already uses for OS handles elsewhere in this codebase, applied to a logical resource.

The increment-then-check ordering (not check-then-increment) is deliberate: it closes the real race where a burst of concurrent accepts could each pass a stale check and blow past the cap together.

## Decision — churn-vs-count follow-up

`bench/orbit-bench` gains `bench_process_snapshot_quiescent` — the same real 200-process spawn as GEN 18's existing churn benchmark, with a real settle delay before measuring, isolating count from churn. Full results and interpretation: `docs/research/gen30-churn-vs-count.md`. Real, decisive finding: quiescent scaling is mild and roughly proportional (291 processes, p50 19.7ms); active-churn scaling is not (535 processes, p50 84ms, **p95 562ms**) — the blowup GEN 18 found is real churn, not process count, closing the open question without needing WinDbg to do it.

## Implementation

- `crates/orbit-core/src/server.rs` — `ServerState.active_connections`, `MAX_CONCURRENT_CONNECTIONS`, `ConnectionSlot`, accept-loop check.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — `a_flood_of_simultaneous_connections_gets_a_real_busy_response_past_the_cap`.
- `bench/orbit-bench/src/main.rs` — `bench_process_snapshot_quiescent`, wired into the report.
- `docs/research/gen30-churn-vs-count.md` (new).

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 134 tests (133 + 1 new). The new test opens 64 real idle connections (the exact real cap), confirms a 65th gets a real `Error` response, then confirms the server keeps serving once the held connections are dropped and the count frees back up — passed on the first real run. Real binary: `orbit-bench.exe` run end to end, both the churn and quiescent benchmarks in the same session, real numbers captured verbatim in the research doc.

## Performance implications

The connection-count check is one atomic increment/compare per accepted connection — negligible against GEN 14/17's own measured ~200µs IPC round trips. The churn-vs-count finding is itself the performance-implications record for GEN 18's open item; see the research doc.

## Security implications

The connection cap directly closes a real, named DoS surface (`docs/threat-model.md`'s "bound connection count" requirement) — a flood of connections now gets a bounded, real rejection instead of unbounded thread growth.

## Failure modes

A connection rejected for being over the cap gets a real response attempt (`write_message`, best-effort — if that itself fails, the connection is simply dropped, same as every other write failure in this codebase) rather than being silently starved. The cap is a fixed constant, not configurable — consistent with every other fixed-capacity precedent in this codebase (`PidHistory`, `BuildTracker`, `MAX_MESSAGE_BYTES`).

## Alternatives rejected

A queue instead of an immediate rejection — rejected: a bounded queue still needs a cap and adds real latency-under-load complexity for a threat model (local IPC, not network-facing) that doesn't yet show evidence of needing it; immediate rejection with a clear message is the simpler, equally real mitigation directive §45 would prefer absent that evidence.

## Limitations

**64 is a real, chosen constant, not derived from a formal capacity model** — generous relative to every real usage pattern this project has actually produced, not load-tested against an adversarial flood beyond the real 64-connection test itself. **The churn-vs-count finding identifies *what*, not *why*** — still not kernel-level confirmed (no WinDbg); see the research doc's own closing section.
