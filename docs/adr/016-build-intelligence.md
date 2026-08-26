# ADR-016 — Build Intelligence (GEN 13)

Status: accepted
Generation: GEN 13
Date: 2026-08-25

## Problem

Directive §32 GEN 13: "integrate npm/pnpm/cargo/CMake/MSBuild/Gradle/Maven/Python tooling; build timeline, process tree, filesystem/network activity, resource consumption." Nothing prior tracks a *live* process subtree or has produced real duration/span data — GEN 12's own ADR explicitly flagged the lack of span data as an open limitation.

## Context

GEN 2 detects ecosystems; GEN 9 detects package managers — neither reliably says *which command builds a given workspace* (does `package.json` have a `"build"` script? which CMake generator? which Gradle task?). GEN 11's ADR-010 already hit this exact class of problem for Docker image names and rejected guessing: "Orbit has no safe way to infer X... guessing would repeat the exact 'trust documentation over verified reality' mistake this project's ETW history already learned from."

## Options considered

**Auto-detect and run the "right" build command per ecosystem.** Rejected — the same reasoning as ADR-010's Docker deferral, applied here. Seven build systems named in the directive, each with its own convention for "the build command" (and several, like npm scripts and Gradle tasks, don't have one canonical answer at all) — guessing would be exactly the un-verified-assumption pattern this project's ETW history (GEN 5-7) already paid for. **Decision: the user supplies the exact command.** `orbit build <cwd> -- <command> [args...]` — Orbit's job is launching and observing, not choosing.

**Where does the build process run: Core or the CLI?** Same confused-deputy reasoning ADR-010 already established for `reproduce --apply`: Core may run elevated (ETW). If Core spawned the build, an unelevated `orbit build` invocation could end up running someone's build with more privilege than they asked for. **Decision: the CLI spawns it, always** — Core only tracks (via its already-running process trace) and reports.

**How to correlate events to a build's process tree.** GEN 8's workspace correlation is path-containment-based, and per ADR-004's own documented limitation, a globally-installed toolchain binary (`cargo.exe` under `~/.cargo/bin`) isn't under any workspace root — so it wouldn't be found by that mechanism even if reused. **Decision: pid-lineage tracking.** A new `BuildTracker` (Core-internal, not a new domain crate — the same "lives in `server.rs`" precedent `PidHistory` already set for the same reason) grows a tracked-pid set in real time as the existing process trace reports children whose `ppid` is already tracked. Built incrementally as children actually start, not reconstructed afterward — the same reasoning `PidHistory` already established for why a live snapshot can't find a since-exited process, extended from one pid to a whole subtree.

## Decision

`RequestBody::BuildStart{root_pid}` registers a pid (already spawned by the CLI) as a new tracking root and returns whether the process trace is actually active (`tracking: false` unelevated — told up front, not discovered from a suspiciously empty report). `RequestBody::BuildReport{root_pid}` snapshots the tracked pid set, filters the event bus to it, and runs the result through **GEN 12's `orbit_diagnostics::explain()` unchanged** — no new aggregation logic, this generation's only new mechanism is *which events* get selected.

`orbit build <cwd> -- <command> [args...]` on the CLI spawns the command (`Command::new` + `args`, never a shell), sends `BuildStart`, `.wait()`s while measuring real wall-clock elapsed time itself, sends `BuildReport`, and prints both. The CLI-measured duration needs no ETW and no elevation at all — the first real span/duration data this project has produced, directly answering the gap GEN 12's ADR flagged.

## Implementation

- `crates/orbit-core/src/server.rs` — `BuildTracker` (bounded, FIFO-evicted at 64 roots, same discipline `PidHistory` already established); hooked into the existing process-trace callback (`ProcessEventKind::Started` → `observe_start`); `BuildStart`/`BuildReport` handlers; `live_process_names()` extracted (shared with `Diagnose`, which previously had its own inline copy).
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::BuildStart`/`BuildReport`, `ResponseBody::BuildStarted`/`BuildReported`.
- `crates/orbit-cli/src/main.rs` — `orbit build <cwd> -- <command> [args...]`, the `build()` function (the second place, after `reproduce`/`image`, this CLI spawns a process on the user's behalf — and the only one where the spawned process *is the point*, not a means to an end).
- `crates/orbit-diagnostics/src/lib.rs` — `category_of()` gained `build.*`/`diagnostics.*` prefixes, a real gap caught by running the actual binary (see Verification) — `build.start`/`build.report`/`diagnostics.explain` were falling into the generic `other` bucket.

## Verification

`cargo test --workspace`: 116 tests (up from 111). Real: `build_tracker_grows_the_transitive_closure_as_children_start` (a real multi-hop parent→child→grandchild sequence, plus an explicitly unrelated pid that must *not* join), `build_tracker_keeps_separate_roots_independent`, `build_tracker_stop_removes_the_root_and_its_set`, `build_tracker_evicts_oldest_root_past_capacity`; the IPC-level `build_start_then_report_round_trips_over_real_ipc` uses this test process's own real pid as a root and asserts the real, observed unelevated values (`tracking: false`, `tracked_pid_count: 1`), not hoped-for ones, plus confirms a second report after `stop()` correctly returns empty rather than resurrecting stale state.

**A real bug caught by running the actual binary (workflow step 9, again doing its job):** the first real `orbit build . -- cargo build -p orbit-events` run reported one event correctly attributed to the real `cargo.exe` pid, but categorized as generic `other` — the build's own `build.start`/`build.report` events (which `BuildStart`/`BuildReport` themselves emit onto the bus) weren't recognized by `category_of()`'s prefix list. Fixed, re-verified against the real binary: same real build now shows `by category: build 1`, correctly.

Real binary run against this repo's own `orbit-events` crate: `orbit build . -- cargo build -p orbit-events` — real `cargo.exe` spawned (pid confirmed real and distinct each run), real exit status (`exit code: 0`), real measured duration (`0.10s`, a fast already-built no-op compile), honest `tracking: unavailable (not running elevated)`, and a correctly-categorized single `build` event for the real pid.

## Performance implications

Not measured; not a hot path. `observe_start` is `O(active tracking roots)` per real process-start event — bounded by `BuildTracker`'s own 64-root cap, not by total system process volume.

## Security implications

No new trust boundary — the confused-deputy avoidance (CLI executes, Core only tracks) is the same construction ADR-010 already established, applied a third time (after `reproduce` and `image export/import`) rather than reinvented. `Command::new` + `args`, never a shell — the command and its arguments are argv elements, never shell-interpolated text, so there's no injection surface regardless of what the user's own build command contains.

## Failure modes

`BuildReport` for an unknown/already-reported root returns a real, valid, empty explanation (`tracked_pid_count: 0`), never an error — verified by the integration test's second-report assertion. A crashed CLI that spawns a build, calls `BuildStart`, and then never calls `BuildReport` leaks one `BuildTracker` entry until the 64-root cap evicts it — the same class of "no graceful shutdown" gap ADR-001 already documents for the kernel trace sessions, not new to this generation, and bounded rather than unbounded.

## Alternatives rejected

See "Options considered."

## Limitations

No auto-detected build command for any ecosystem — a deliberate, permanent-until-a-safe-signal-exists scope decision (see Options considered), not a temporary gap. No per-operation duration *within* a build (only the build's own overall wall-clock span is real duration data) — file/process/network events inside the tracked window are still point events, same limitation ADR-015 already documented. Unelevated, `orbit build` still reports a real measured duration but no process-tree/file/network breakdown at all (`tracked_pid_count: 1`, the root only) — told honestly via `tracking: false`, not silently underreported. No build history/persistence — query-fresh over the same in-memory bus every other event-reading request already uses.
