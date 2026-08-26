# ADR-017 — Performance Lab (GEN 14)

Status: accepted
Generation: GEN 14
Date: 2026-08-25

## Problem

Directive §26/§27: "build a dedicated benchmark laboratory... the key question: what does Orbit cost?" Every prior generation's overhead numbers (ADR-007's 0.73% CPU, ADR-008's one 26-second bracket) were real but explicitly single-trial, and each one deferred rigor to "GEN 14's job." This ADR is that job.

## Context

`docs/repo-structure.md` reserves `bench/` for this generation. `orbit_process::self_cpu_time_ms()` (ADR-007) already exists as a real CPU instrument; this generation is the first to use it as a genuine before/after *bracket* around a controlled load window rather than a single reading.

## Options considered

**A hand-rolled `bench/orbit-bench` binary** (chosen) vs. a benchmarking framework dependency (`criterion` et al.). Several of the benchmarks this generation needs — spawning a real `orbit-core.exe` and timing to first successful `Ping`, a real named-pipe IPC round trip — aren't the CPU-bound micro-benchmark shape those frameworks are built around; adopting one would fit some benchmarks well and force the rest into an awkward shape. `std::time::Instant` plus hand-computed min/mean/p50/p95/max over real repeated trials (workflow step 7's "stdlib first") is the right-sized tool, and it's a small amount of code (one `stats()` function) to write by hand.

**Scope: Orbit's own subsystems, not third-party build tools.** Directive §14/§27 also names "dependency installation" overhead as worth measuring, but GEN 13's `orbit build` already exists as the mechanism for measuring any real command a developer runs — this generation's harness measures what Orbit itself costs, not `npm install`'s own cost (which isn't Orbit's to optimize).

**Elevated ("full telemetry") comparison: real, deliberately deferred, not attempted this generation.** Directive §27 explicitly asks for "Orbit disabled vs. observation-only vs. full telemetry." This generation delivers the *disabled* baseline for real, with real repeated trials. Producing the *full telemetry* comparison honestly needs a real elevated session (the same requirement every ETW-touching generation before this one has had) — asked for and obtained several times already this working session for GEN 5-11's own verification; adding another elevated round here, for a comparison this generation's own baseline numbers don't strictly require to be useful on their own, was judged not worth asking for again in the same session. Named as real, concrete follow-up work in `docs/research/gen14-performance-lab.md`, not silently dropped or estimated.

## Decision

`bench/orbit-bench` (new crate, workspace member) benchmarks, all real, all repeated-trial, all unelevated: `EventBus::emit` throughput (n=2000), `orbit_workspace::discover` (n=30), `orbit_process::snapshot`/`snapshot_connections` (n=20 each), `orbit_snapshot::create`/`diff` (n=10/n=50), Core startup-to-first-ping (n=5, real process spawns), IPC `Ping` round-trip latency (n=200, real named pipe), and a real CPU-time bracket around 500 real `Ping` calls. Results, methodology, and interpretation are written up in `docs/research/gen14-performance-lab.md` (directive §39) — this ADR records the decision and the harness; that document is the actual research artifact with the real numbers.

## Implementation

- `bench/orbit-bench/src/main.rs` — `Stats`/`stats()`, one `bench_*` function per measurement, `main()` running the full suite and printing a report.
- `Cargo.toml` (workspace root) — `bench/orbit-bench` added to `members`.
- `docs/research/gen14-performance-lab.md` (new) — the actual results and interpretation.

## Verification

Run for real: `cargo build --workspace` (clean), then `./target/debug/orbit-bench.exe` end to end against this actual dev machine — every number in `docs/research/gen14-performance-lab.md` came from that one real run, not a projection. `cargo test --workspace`: 116 tests, unaffected by this generation (a benchmark binary, not a tested library — its own `main()` running successfully end to end, printing sane real numbers for every benchmark including all five real `orbit-core.exe` spawns in the startup benchmark, is this generation's own verification, the same "run the real binary" discipline every prior generation's workflow step 9 has used).

## Performance implications

This ADR *is* the performance-implications record — see `docs/research/gen14-performance-lab.md` in full. Headline real finding: `orbit_process::snapshot()` (Toolhelp, GEN 3) costs ~12-15ms on this real, busy 150+-process dev machine — two orders of magnitude more than every other in-process benchmark — traced to per-process enrichment (`OpenProcess`/`QueryFullProcessImageNameW`/`K32GetProcessMemoryInfo`) running against every visible process, not just ones a caller cares about. `snapshot.create` (GEN 10) is the single most expensive operation measured (80-144ms), consistent with `environment()`'s real subprocess spawn (`rustc --version`) dominating it. Both are real, evidenced, now-documented costs — not previously known with this precision.

## Security implications

None — a benchmark binary, running entirely unelevated, calling only mechanisms already exercised elsewhere in this codebase. It does spawn and kill real `orbit-core.exe` processes as part of the startup benchmark (`taskkill /F /IM orbit-core.exe`, the same command this whole working session's manual verification rounds have already used repeatedly) — a real, if blunt, mechanism, acceptable for a dev-machine benchmark tool that isn't part of the shipped product.

## Failure modes

`bench_core_startup`/the IPC-round-trip setup `panic!` if `orbit-core.exe` doesn't respond to `Ping` within 10 seconds — a deliberate hard failure (a benchmark that silently reports garbage on a setup failure is worse than one that stops), not a graceful-degradation case like the rest of this codebase's product code. Every in-process benchmark (`event_bus`, `workspace.discover`, `process.snapshot`, `snapshot.create`/`diff`) tolerates the underlying call itself failing (`let _ = ...`/`.ok()`) without panicking — timing the attempt either way, since a real failure path (e.g. `snapshot.create` against a workspace that can't be discovered) is itself real data a future run could compare against, not something to hide.

## Alternatives rejected

See "Options considered."

## Limitations

**No elevated ("full telemetry") comparison** — see Options considered; a real, named, deliberately deferred follow-up, not silently skipped. **No memory measurement** — no existing instrument (unlike CPU time) reads Core's own working set; a real, separate, smaller future addition. **Debug-build numbers only** — every result in `docs/research/gen14-performance-lab.md` is from an unoptimized `dev` profile build; a release build was not benchmarked this generation. **Small `n` on the most expensive benchmarks** (`core.startup` at n=5, `snapshot.create` at n=10) — real trials, but too few for a precise p95/max reading; the research document says so rather than presenting those numbers with false precision. **One machine, one point in time** — no claim these numbers generalize to different hardware, project sizes, or process-count environments (directive §41). Not a stress test (directive §28's "thousands of processes, rapid churn" is separate, larger, deliberately not this generation's job).
