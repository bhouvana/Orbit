# ADR-025 — Process Tree, Inspect, Memory Top, Filesystem Hotspots (post-roadmap)

Status: accepted
Generation: post-roadmap (continuation of the "Orbit 2.0" pitch — see ADR-024)
Date: 2026-08-26

## Problem

Continuing the "Orbit 2.0" pitch (ADR-024's Context) after `orbit doctor`: the pitch's "Make the CLI enormous" pillar named `process tree/inspect`, `memory top`, and `fs hotspots` among its sketched subcommand tree. Real, buildable slice: every one of these is answerable from data Orbit already captures (GEN 3's process enrichment, GEN 4/6's event bus and file trace) — no new mechanism, no new mutation, no new safety question.

## What's explicitly excluded from this slice

The same pitch's `process kill`, `services stop`/`restart` are a **new, mutating, safety-relevant capability** — Orbit has never terminated or restarted a process. That's a real fork (directive §44: security/scope) requiring a separate confirmation, not something to fold in silently alongside read-only visibility commands. Flagged to the user, not built.

`io`/`cpu`/`storage`/`network bandwidth` from the same pitch need telemetry Orbit doesn't capture yet (disk I/O latency, per-process CPU time for processes *other than* Core itself, byte-level network volume) — real, separate, future additions, not attempted here.

## Decision

- **`orbit process tree [workspace-path]`**: client-side tree built from the existing `ProcessList` response — `orbit_process::children_of()` (GEN 3) has always had this relationship, never surfaced as a tree. Cycle-guarded (a `seen` set) against a malformed/self-referential `ppid`, though none is expected in practice.
- **`orbit process inspect <pid>`**: filters the existing `ProcessList` response to one pid client-side, rather than adding a new Core-side single-pid request — the same cost `ps` already pays.
- **`orbit memory [limit] [workspace-path]`**: sorts the existing `ProcessList` response by `working_set_bytes` descending — GEN 3's enrichment has always captured this, never surfaced ranked.
- **`orbit fs hotspots [workspace-path] [event-limit]`**: aggregates the existing `Events` response by path, filtered to exactly `etw.file_created`/`etw.file_deleted`/`etw.file_other` — the same "aggregate what already exists" precedent GEN 12's diagnostics engine established. Path is extracted from the event's freeform `detail` text (no structured path field exists on the wire) by splitting on the first space only (`"pid={pid} {path}"`), not by whitespace-token — see the second real bug below.

## Real bugs found running it

`fs_hotspots`'s first cut filtered on `operation.starts_with("etw.file")` — which also matched `etw.file_unavailable` (the real startup diagnostic Core emits when the file trace can't start unelevated, GEN 5/6) and `etw.file_started_tracing`. Running the actual binary against a live, unelevated Core (this project's standing workflow discipline) surfaced it immediately: the diagnostic's error text (`EtwNativeError(AlreadyExist)`) showed up ranked as a "path." Fixed by matching the exact three operations that carry a real path (`etw.file_created`/`etw.file_deleted`/`etw.file_other`) instead of a loose prefix.

Second real bug, found later, this time running the actual binary *elevated* against real Windows file activity (post-roadmap, ADR-032's elevated verification session): the original path extraction used `detail.split_whitespace().last()`, silently truncating any real path containing a space — extremely common on Windows (`C:\Program Files\...`). Real observed output before the fix: `Files\BraveSoftware\Brave-Browser\Application\brave.exe` and `Files\Docker\Docker\resources\bin\docker.exe`, both missing their real `C:\Program ` prefix. Fixed by splitting on the *first* space only (`split_once(' ')`) — the format is always `"pid={pid} {path}"`, so everything after that first space is the real path, spaces included. Re-verified elevated on this dev machine after the fix: real file-create/delete activity (including a real file this session created and deleted, `orbit-etw-test.txt`) showed up correctly attributed, unfiltered.

## Implementation

- `crates/orbit-cli/src/main.rs` — `process_tree`, `process_inspect`, `memory_top`, `fs_hotspots`, `USAGE` update. No Core-side changes at all — every one of these is a pure CLI-side composition/filter over existing requests.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 132 tests, unchanged (CLI-only, no library code touched). Real binaries against a live Core: `process tree .` showed the real two-process tree (`orbit-core.exe` and the invoking `orbit.exe`); `process inspect <core's real pid>` showed correct real pid/ppid/threads/working-set/path; `memory 5` showed this real dev machine's real top-5 processes by working set (`claude.exe`, two `brave.exe`, two `Code.exe` instances — real, not fabricated); `fs hotspots` correctly showed "no filesystem events" unelevated, after the real bug above was found and fixed by running it for real.

## Performance implications

None separately measured — every command here reuses an already-measured request path (`ProcessList`/`Events`, GEN 14/17/18) plus a client-side sort/filter/aggregate over data already in hand, not a new round trip class.

## Security implications

None — every command is read-only, reusing the exact same IPC protocol and GEN 17 ACL every other client already uses.

## Failure modes

Each function propagates a real `Error` response from Core (printed, exit code 1) rather than crashing; `process_inspect` for a pid not currently visible reports that plainly (exit code 1) rather than silently printing nothing.

## Alternatives rejected

A new Core-side `ProcessTree`/`ProcessInspect`/`MemoryTop`/`FsHotspots` request per command — rejected: every one of these is a pure function of data `ProcessList`/`Events` already return; adding four new wire-protocol variants for client-side sorting/filtering would be new permanent surface for zero new capability.

## Limitations

**No `process kill`/`services stop`/`restart`** — a real, separate, safety-relevant decision, not made here (see "What's explicitly excluded"). **`io`/`cpu`/`storage`/`network bandwidth`** from the same pitch remain unbuilt — real telemetry gaps, not attempted without a real capture mechanism behind them.
