# ADR-032 — Self-Healing Recovery from a Stale ETW Session

Status: accepted
Generation: post-roadmap
Date: 2026-08-26

## Problem

Real elevated verification run by the user (not a hypothesis): after several
`taskkill /F /IM orbit-core.exe` cycles (both this session's own manual cleanup and
`orbit-bench`'s internal `Child` kill of its spawned instances), a fresh elevated
`orbit-core.exe` reported `etw.process=active etw.file=unavailable etw.net=unavailable`,
then on a later run all three came back `unavailable`. `orbit events` surfaced the real
cause, which the CLI had never actually looked at: `EtwNativeError(AlreadyExist)` on
all three traces. `logman query -ets` confirmed it directly — `OrbitProcessTrace`,
`OrbitFileTrace`, `OrbitNetworkTrace` were still listed `Running` from a prior Core
process that no longer existed.

## Context

`ferrisetw`'s `KernelTrace`/`UserTrace::stop()` calls `ControlTraceW(EVENT_TRACE_CONTROL_STOP)`
in `Drop` — real, correct behavior for a clean shutdown. `taskkill /F` (or any other
hard termination — `TerminateProcess`, a crash) skips `Drop` entirely; the kernel keeps
the named session registered until something calls `ControlTraceW(EVENT_TRACE_CONTROL_STOP)`
by name or the machine reboots. Every prior generation's `run_process_trace`/
`run_file_trace`/`run_network_trace` treated *any* start failure as an opaque
`Err(String)`, and both `orbit-core`'s `Status` handler and the CLI's printer guessed
the cause was "not running elevated" — true for `ERROR_ACCESS_DENIED`, factually wrong
for `AlreadyExist`, and with no way to tell the two apart from the message shown.

## Decision

`orbit-etw`'s three `run_*_trace` functions now retry once, automatically, on exactly
this failure. Each build path is wrapped in a closure so it can be invoked twice
without needing `on_event` to be `Clone` (it's wrapped in `Arc<Mutex<_>>` instead —
each attempt clones the `Arc`, not the closure). On
`TraceError::EtwNativeError(EvntraceNativeError::AlreadyExist)`, `orbit-etw` calls
`ferrisetw::trace::stop_trace_by_name` — a function whose own doc comment says it
exists "to close a trace you did not start yourself" — against the trace's fixed name,
then retries the build once. Any other error, or a second failure after the retry,
still returns as a real `Err`, unswallowed. The CLI's status/doctor text no longer
claims a specific cause it hasn't actually checked; it points at `orbit events` for the
real reported reason instead.

## Implementation

- `crates/orbit-etw/src/lib.rs` — `is_already_exist`, the `Arc<Mutex<_>>`-based
  rebuildable `build` closure and retry-once logic in all three `run_*_trace`
  functions.
- `crates/orbit-cli/src/main.rs` — `Status`/`doctor` printers stop guessing "not
  running elevated" as the sole explanation.

## Verification

Real, elevated, on this dev machine, before the fix: `logman query -ets` showed
`OrbitProcessTrace`/`OrbitFileTrace`/`OrbitNetworkTrace` still `Running` after Core had
already been killed; a fresh `orbit-core.exe` reported all three ETW traces
`unavailable`, `orbit events` showed `EtwNativeError(AlreadyExist)` for all three.
Manual `logman stop <name> -ets` for each, then a fresh start, brought all three back
to `active` — confirming the diagnosis before writing the fix. `cargo build --workspace`
clean, `cargo test --workspace`: 136 passed, 0 failed (unchanged — this is a real
elevated-only failure mode; a deterministic unelevated regression test can't reproduce
`AlreadyExist` without also holding administrator rights and a real named-session
collision, so verification here is the same real-machine standard GEN 5/6/7's own ETW
work already used, not a new unit test).

## Performance implications

Negligible — the retry path only ever executes on the specific `AlreadyExist` error, a
one-time control-plane call (`ControlTraceW`), not on the hot event-delivery path.

## Security implications

None new — `stop_trace_by_name` only stops a session under Orbit's own fixed,
hardcoded names (`OrbitProcessTrace`/`OrbitFileTrace`/`OrbitNetworkTrace`), never an
arbitrary caller-supplied name.

## Failure modes

If the retry still fails (the stale session belongs to a different, unrelated process
that also happens to hold that exact name, or a genuine permission problem), the
original real error is returned unswallowed — no infinite retry loop, no silent
"succeeded" claim over a still-broken trace.

## Alternatives rejected

Documenting the `logman stop` workaround and leaving it manual — rejected once
`stop_trace_by_name` was found to be a real, public, already-present capability in the
exact dependency already in use; automatic recovery is strictly better than asking
every user who hits a hard Core kill to run `logman` by hand.

## Limitations

Only handles this one specific collision (Orbit's own named sessions against
themselves). A session name collision with some unrelated third-party tool that
happens to register `OrbitProcessTrace` is not distinguished from Orbit's own stale
session — vanishingly unlikely given the specific name, not impossible.

**Real follow-up finding (GitHub Actions CI, same day):** self-heal can also fire
between two *simultaneously legitimate* Orbit instances, not just a stale-vs-fresh
pair. `orbit-core`'s own integration test suite starts a fresh in-thread `Core` per
test and `cargo test` runs tests in parallel by default; on this project's own
unelevated dev machine that never mattered (every ETW trace attempt fails immediately
regardless of parallelism), but on an elevated CI runner, concurrent test threads'
`Core` instances genuinely race for the same global session name, and self-heal will
correctly-by-design stop one still-running test's session to satisfy another. Not a bug
in this ADR's own logic — a real architectural fact (ETW session names are process-wide
globals; this test suite's "one Core per test" model assumed independence that only
held while ETW never actually engaged) surfaced for the first time by running
elevated in CI. Worked around at the test level (assert self-consistency against each
instance's own reported state, not a predicted or hardcoded one — see the CI commit
history around `etw_traces_unavailable_without_elevation_are_reported_not_a_crash`),
not fixed at the architectural level (serializing ETW-touching tests) — a real, still-
open, correctly-scoped-out follow-up if this proves flaky again.
