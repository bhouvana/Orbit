# GEN 18 Implementation Plan — Large-Scale Workspace Graph

Roadmap (`CLAUDE.md` §32 GEN 18): "Test at thousands of files/hundreds of dependencies/processes/large service graphs; optimize graph memory, update latency, query latency, persistence." Directive §26/§28 methodology: measure first, optimize only where measurement shows a real cost.

## Inspection first

- **`orbit_workspace::discover()` is non-recursive** (its own doc comment, GEN 2) — one `fs::read_dir(root)` over direct children only. "Thousands of files" only stresses it if they're thousands of *top-level* entries, not files nested in subdirectories — the realistic worst case for this function, and the one this generation actually tests.
- **GEN 14's own hypothesized optimization for `process.snapshot` doesn't hold up under real inspection.** ADR-017 speculated: "skip per-process enrichment for processes outside a workspace filter, instead of enriching the whole machine and filtering after." Reading `orbit_process::enrich()`/`for_workspace()` for real: workspace-containment filtering itself requires each process's `image_path`, which is only ever produced *by* enrichment (one `OpenProcess` + `QueryFullProcessImageNameW` per process) — there's no cheaper way to learn "is this process under the workspace root" without doing the very call the optimization hoped to skip. A real negative result, not silently dropped (directive §40): GEN 14's hypothesis is recorded here as tested and rejected, not carried forward as unexamined "future work."
- No generic "workspace graph" or "process graph" persistence/caching layer exists to have memory-growth or update-latency characteristics beyond what `orbit-snapshot` (GEN 10/15, real on-disk persistence) and the in-memory event bus (GEN 4, already bounded, ADR-011) already have. This generation's real scope is therefore: stress the mechanisms that exist, at real scale, and see what (if anything) breaks or needs optimizing.

## Scope this generation

Extend `bench/orbit-bench` (GEN 14's harness — real, repeated-trial measurement, not a new mechanism) with four real large-scale benchmarks:

1. **`workspace.discover` at real top-level-entry scale** — 5,000 real files created directly in one directory (the case that actually stresses the non-recursive design), timed setup + repeated `discover()` trials.
2. **`process.snapshot` under real process churn** — 200 real, briefly-alive child processes (`cmd /C timeout`) spawned and kept alive for the duration, `snapshot()` benchmarked while they're all real and visible.
3. **`process.snapshot_connections` at real large-service-graph scale** — 500 real bound TCP listeners (in-process, cheap, safe, cleaned up on drop), `snapshot_connections()` benchmarked against that real connection table.
4. **Snapshot persistence (`list_for_workspace`/`history`) at real scale** — 300 real saved snapshot files for one workspace (built via `orbit_snapshot::save()` directly, not the much more expensive `orbit_snapshot::create()` — GEN 14 already measured `create()`'s own cost; this generation's target is the *listing/history-walking* code path at a real large saved-file count, not re-measuring creation).

## Explicitly not built

- No synthetic "thousands of real OS processes" — genuinely spawning thousands of real processes on this actual interactive dev machine is disruptive and not necessary once the real finding (enrichment cost is per-visible-process, already measured at this machine's real 150+-process baseline in GEN 14) is confirmed at a real, moderately larger scale (200 additional, briefly alive, cleaned up).
- No new caching/memory-optimization layer for the process or workspace graph — nothing in this generation's real measurements demands one; directive §45 (no speculative complexity) applies.
- No change to `discover()`'s non-recursive design — confirmed, not contradicted, by this generation's own measurement.

## Files touched

- `bench/orbit-bench/src/main.rs` — four new `bench_*` functions, a new `=== Large-scale (GEN 18) ===` report section.
- `docs/research/gen18-large-scale.md` (new) — real results and interpretation.
- `docs/adr/021-large-scale-workspace-graph.md` (new, written after running the real benchmarks).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [x] `cargo build --workspace` clean.
- [x] `./target/debug/orbit-bench.exe` run for real against this machine, real numbers captured.
- [x] `cargo test --workspace` still passes (132 tests, unchanged — this generation touches only the benchmark binary).
- [x] ADR-021 + research artifact written from the real results — including a real, unexpected finding (`process.snapshot` under real churn: non-proportional tail-latency blowup, not root-caused, named as follow-up).
- [x] Status docs updated.
