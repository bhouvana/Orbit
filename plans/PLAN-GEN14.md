# GEN 14 Implementation Plan — Performance Lab

Scope per roadmap (`CLAUDE.md` §32 GEN 14) and directive §26/§27/§28: "controlled experiments for build performance, filesystem behavior, process startup, dependency installation, workspace overhead. Produce actual research results." Directive §26: "Hypothesis → Baseline → Implementation → Controlled benchmark → Measurement → Interpretation. Never call something 'high performance' without evidence." `docs/repo-structure.md` reserves `bench/` for exactly this.

## What's different about this generation

Every prior generation built product capability and verified it. This one's job is to **measure**, with real repeated trials, not a single ad hoc reading — the informal one-off numbers already in ADR-007/ADR-008 (0.73% CPU, a 26s uptime snapshot) were honest for what they were, but explicitly not this: "GEN 14's job... not a rigorous, repeated-trial... benchmark." This generation is that job, finally done.

## The highest-risk decision: harness architecture

**A hand-rolled `bench/orbit-bench` binary (stdlib `Instant` timing, manual mean/min/max/p50/p95), not a benchmarking framework dependency (e.g. `criterion`).** Workflow step 7's "stdlib first" ladder rung applies directly — several of these benchmarks (spawning a real `orbit-core.exe`, a real IPC round trip, a real subprocess) aren't the CPU-bound micro-benchmark shape `criterion` is built for anyway; a framework built for one shape would be awkward for the others. Simple statistics over N real trials, computed by hand, is the right-sized tool here.

## Scope (this generation only)

Real, repeated-trial, **unelevated** benchmarks (no ETW dependency, so no elevated round needed to produce real numbers):

- **Core startup time** — real wall clock from spawning `orbit-core.exe` to its first successful `Ping` response.
- **IPC round-trip latency** — N real `Ping` requests against an already-running Core.
- **Event bus throughput** — N real `EventBus::emit()` calls, in-process (no IPC) — the mechanism GEN 4 built, measured for the first time.
- **Workspace discovery time** — real `orbit_workspace::discover()` against this repo.
- **Process/connection snapshot time** — real `orbit_process::snapshot()`/`snapshot_connections()` (Toolhelp + IP Helper, both real, both already unelevated-capable).
- **Snapshot create/diff time** — real `orbit_snapshot::create()`/`diff()` against this repo.
- **Core steady-state CPU overhead** — real `self_cpu_time_ms()` delta (via `Status`) bracketing a controlled IPC load window, the same instrument ADR-007 introduced, now used for a real bracketed measurement instead of a single before/after reading.

All results written to a real `docs/research/` artifact (directive §39) with the actual numbers from an actual run on this actual dev machine — not projected, not estimated.

## Explicitly deferred

- **Elevated ("full telemetry") comparison** — directive §27's "Orbit disabled vs. observation-only vs. full telemetry" framing needs a real elevated session; this generation delivers the "disabled"/baseline half for real, and names the elevated half as real, valuable, concrete follow-up work rather than silently skipping it or asking for yet another elevated round without a clear reason this session.
- **Stress testing** (directive §28: thousands of processes, rapid churn, WSL/container workloads) — a real, separate, larger undertaking; this generation is benchmarking, not stress testing (the roadmap's own GEN 18 — "Large-Scale Workspace Graph" — is closer to that job).
- **Dependency-installation overhead** (`npm install`, `cargo fetch`, ...) — directive names it, but GEN 13's `orbit build` already exists as the mechanism to measure any real command's overhead; this generation's own harness measures Orbit's *own* subsystems, not arbitrary third-party tools.
- **Memory measurement** — no existing instrument for it (unlike `self_cpu_time_ms`, nothing in this codebase reads Core's own working set yet); a real, separate, smaller addition, not bundled into this generation's already-real scope.

## Files touched

- `bench/orbit-bench/` (new crate, workspace member) — `main.rs` with each benchmark function, a shared `Stats` helper (mean/min/max/p50/p95 over real samples).
- `Cargo.toml` (workspace root) — `bench/orbit-bench` added to `members`.
- `docs/research/gen14-performance-lab.md` (new) — the actual results.
- `docs/adr/017-performance-lab.md` (new, written after the real run).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [ ] `cargo build --workspace` clean.
- [ ] `orbit-bench` actually run against this real dev machine, real numbers captured.
- [ ] `docs/research/gen14-performance-lab.md` written with the real results, real methodology, real limitations — not projected numbers.
- [ ] ADR-017 written.
- [ ] Status docs updated.
