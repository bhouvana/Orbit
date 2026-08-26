# ADR-026 — Per-Process CPU Time, `orbit cpu` (post-roadmap)

Status: accepted
Generation: post-roadmap (continuation of the "Orbit 2.0" pitch — see ADR-024/025)
Date: 2026-08-26

## Problem

Continuing the "Orbit 2.0" pitch's "Make the CLI enormous" pillar (ADR-024/025's Context): `orbit cpu top` was named alongside `process`/`memory`, but unlike those two, Orbit had no per-process CPU data at all to surface — `self_cpu_time_ms()` (GEN 6, ADR-007) only ever reads Core's *own* CPU time via `GetCurrentProcess()`'s pseudo-handle.

## Context

Real, verified before writing any code (Microsoft Learn's `GetProcessTimes` reference, not assumed): the function needs only `PROCESS_QUERY_LIMITED_INFORMATION` or `PROCESS_QUERY_INFORMATION` on the handle — the exact same minimal, no-elevation-needed access right `orbit_process::enrich()` (GEN 3) already opens every process handle with for `working_set_bytes`/`image_path`. So the same open handle `enrich()` already has for every other process this session can see can also answer "how much CPU has this process used" — a real, cheap, additive capability, not a new privilege or a new class of Windows mechanism.

## Decision

`orbit_process::Process` gains `cpu_time_ms: Option<u64>` (kernel+user, matching `self_cpu_time_ms`'s own convention exactly — `query_cpu_time()` is the same `GetProcessTimes` + `filetime_to_ms` pattern, reused, not reinvented). `enrich()` now returns a 3-tuple instead of 2; every downstream caller (`to_process`) updated. Wired through `orbit-ipc::ProcessInfo` (`#[serde(default)]`, same backward-compatibility pattern `EventInfo::pid` already established) and `orbit-core::server.rs`'s existing `ProcessList` mapping — no new `RequestBody`/`ResponseBody` variant, `ProcessList` already returns this for free now.

CLI: `orbit cpu [limit] [workspace-path]` (same convention as `memory`/`events`/`diagnose`), sorting the existing `ProcessList` response by `cpu_time_ms` descending; `process inspect` also now prints it. **Real, honest limitation, stated in the code and here**: this is *accumulated* CPU time since process start, not a live "% CPU right now" rate — a rate needs two readings and a wall-clock delta (the exact bracket pattern GEN 14's own Core CPU-overhead measurement already used), not attempted this pass.

## Implementation

- `crates/orbit-process/src/lib.rs` — `Process.cpu_time_ms`, `query_cpu_time()`, `enrich()`/`to_process()` updated.
- `crates/orbit-ipc/src/lib.rs` — `ProcessInfo.cpu_time_ms`.
- `crates/orbit-core/src/server.rs` — `ProcessList` mapping updated.
- `crates/orbit-cli/src/main.rs` — `cpu_top()`, `process_inspect` updated, `USAGE` updated.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 133 tests (132 before this addition + 1 new: `snapshot_captures_a_real_nonzero_cpu_time_for_this_process`, which does real CPU work first — a real, bounded computation loop, the same "do real work, then measure" pattern `self_cpu_time_is_available_and_increases_under_load` already used — before asserting the field is populated). Real binary: `orbit cpu 5` against this real dev machine showed real, plausible numbers (`Code.exe` at ~1.4M ms ≈ 23 minutes accumulated, consistent with a long-running VS Code session; a freshly started `orbit-core.exe` at 46ms). `process inspect <core's pid>` now shows `cpu time: 46ms` alongside the fields it already had.

## Performance implications

Negligible addition to an already-open handle's cost: `GetProcessTimes` is one more syscall per process during the same `enrich()` pass that already makes two (`QueryFullProcessImageNameW`, `K32GetProcessMemoryInfo`) on the same handle — not expected to meaningfully move GEN 14's own `process.snapshot` timing (~12-15ms for 150+ processes), not re-benchmarked separately since the dominant cost (`OpenProcess` itself, per GEN 18's ADR-021 discussion) is unchanged.

## Security implications

None — read-only, no new privilege beyond what `enrich()` already required.

## Failure modes

Same best-effort contract as `image_path`/`working_set_bytes`: a process this session can't fully query (protected process, another user's session, exited mid-enrichment) gets `cpu_time_ms: None`, not an error — the rest of that process's fields still populate independently.

## Alternatives rejected

A live CPU-percentage rate instead of accumulated time — rejected for this pass: needs a real two-reading bracket with a wall-clock delta per process, a real, separate, small future addition once accumulated time (this ADR) is itself proven useful.

## Limitations

**Accumulated, not a rate** — see Decision; a real, stated gap, not overclaimed as "live CPU usage." **Not captured in `orbit-snapshot`'s `ProcessSnapshot`** — deliberately scoped to `ProcessInfo`/live queries only this pass; extending persisted snapshots is a separate, small future addition if real demand shows up.
