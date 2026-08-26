# ADR-021 — Large-Scale Workspace Graph (GEN 18)

Status: accepted
Generation: GEN 18
Date: 2026-08-26

## Problem

Roadmap (`CLAUDE.md` §32 GEN 18): "Test at thousands of files/hundreds of dependencies/processes/large service graphs; optimize graph memory, update latency, query latency, persistence."

## Context

No generic "workspace graph" or "process graph" data structure exists with its own memory-growth or caching characteristics to stress in the abstract — `orbit-workspace`'s discovery (GEN 2) is a flat, non-recursive scan; `orbit-process`'s snapshot (GEN 3) is a fresh Toolhelp walk every call; the only real persistence is `orbit-snapshot` (GEN 10/15). This generation's real scope is therefore: stress the mechanisms that actually exist, at real scale, using GEN 14's own benchmark harness, and act on what the numbers actually show — not invent a graph-scaling problem that isn't there.

## Investigation

Before writing any benchmark, re-read `orbit_workspace::discover()` and `orbit_process::{enrich, for_workspace}` to know what "large scale" would actually stress:

- `discover()` is non-recursive by its own doc comment — costs scale with top-level directory entries, not total files in a tree. The real stress case is thousands of entries directly in one directory, not a deep tree.
- GEN 14's own `docs/adr/017-performance-lab.md` speculated an optimization for `process.snapshot`: skip enrichment for out-of-workspace processes. Reading the real code shows this doesn't work — workspace-containment filtering itself needs each process's `image_path`, produced only by the enrichment step (`OpenProcess`+`QueryFullProcessImageNameW`) the optimization hoped to skip. Recorded as a tested-and-rejected hypothesis (directive §40), not silently carried forward.

## Decision

Extend `bench/orbit-bench` (not a new harness) with four real large-scale benchmarks: `workspace.discover` over 5,000 real top-level files; `process.snapshot` under 200 real actively-churning child processes; `process.snapshot_connections` over 500 real bound TCP listeners; `orbit_snapshot::list_for_workspace`/`history` over 300 real saved snapshot files (built via `save()` directly, not the much more expensive `create()`, since `create()`'s own cost is already GEN 14's measurement — this generation's target is the listing/history-walking path at a real large file count). Full results and interpretation: `docs/research/gen18-large-scale.md`.

Three of the four confirmed the working hypothesis (acceptable, roughly proportional real scaling): wide `discover()`, connection-table snapshotting, and snapshot persistence listing/history. The fourth — `process.snapshot` under real churn — did not: median latency grew ~6x against a ~3.5x process-count increase, and the worst observed trial reached 961ms, a real, disproportionate blowup this generation does not claim to have root-caused (no WinDbg/kernel tooling in this lab, unchanged since GEN 0) and does not attempt to fix without understanding the actual cause first (directive §41).

## Implementation

- `bench/orbit-bench/src/main.rs` — `bench_workspace_discover_wide`, `bench_process_snapshot_under_real_churn`, `bench_connections_at_scale`, `bench_snapshot_persistence_at_scale`, and a new `=== Large-scale (GEN 18) ===` report section.
- `docs/research/gen18-large-scale.md` (new) — the real results and interpretation.

## Verification

Run for real: `cargo build --workspace` (clean), then `./target/debug/orbit-bench.exe` end to end against this actual dev machine. Every number in `docs/research/gen18-large-scale.md` came from that one real run — 5,000 real files actually created and cleaned up, 200 real child processes actually spawned (and killed/waited on afterward), 500 real TCP listeners actually bound (and dropped), 300 real snapshot files actually written to disk (and the temp directory removed). `cargo test --workspace`: 132 tests, unaffected (this generation touches only the benchmark binary, not tested library code).

## Performance implications

This ADR *is* the performance-implications record — see `docs/research/gen18-large-scale.md` in full. Headline real finding: `process.snapshot`'s cost under active process churn is not simply proportional to visible process count; a real, reproduced-pattern tail-latency blowup (961ms worst case) that a real `orbit ps`/`orbit build`/`orbit diagnose` call could hit during a genuinely busy build, named as real, unfixed, follow-up work rather than papered over.

## Security implications

None — read-only benchmarking against real, already-exercised mechanisms; no new privilege, no new attack surface.

## Failure modes

Each new benchmark cleans up its own real resources (temp directories removed, spawned processes killed and waited on, TCP listeners dropped) regardless of whether the benchmark itself succeeds — the same `let _ = ...`/best-effort tolerance GEN 14's benchmarks already established for a failing underlying call.

## Alternatives rejected

Simulating "thousands of processes" instead of spawning a real, bounded, self-cleaning batch — rejected because a simulated count can't reproduce the churn-latency finding this generation actually surfaced, and this project's own discipline (directive §41) is to measure the real thing, not model it.

## Limitations

**The churn finding is not root-caused.** Real, reproduced, not explained at the OS-internals level — no WinDbg in this lab (unchanged since GEN 0). **`n=10` for the churn benchmark** — GEN 14's own small-`n`-means-noisy-tail caveat applies identically here; 961ms is one real observation, not a stable percentile. **The benchmark conflates "many processes" with "processes actively being created"** — all 200 extra processes were mid-spawn during the measurement window by construction, so this generation cannot say whether count or churn (or both) drives the blowup; a real, named follow-up experiment would separate them. **No graph-memory-growth finding** — because no persistent, growing graph data structure exists yet to have one; not claimed. **Debug-build, single-machine, single point in time** — same standing limitation every benchmark-lab generation has carried since GEN 14.
