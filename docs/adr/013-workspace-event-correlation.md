# ADR-013 — Workspace Event Correlation (GEN 8)

Status: accepted
Generation: GEN 8
Date: 2026-08-25

## Problem

GEN 5–7 gave Orbit live process, filesystem, and network telemetry — three independent event streams, each correctly attributed to a *process* (`pid`), none attributed to a *workspace*. Directive §32 GEN 8 asks Orbit to "correlate process/filesystem/network/service/build/dependency into the Workspace Graph" with the milestone "end-to-end causal timeline." Today, `orbit events` shows every subsystem's activity interleaved by time, but there's no way to ask "what happened that's actually this workspace's."

## Context

`orbit_events::Event` has had a `workspace: Option<String>` field since GEN 4, and its own doc comment already named the real gap: some IPC-level producers populate it directly (`ipc.workspace_id`, `workspace.discover`), but nothing ties an ETW-sourced event back to a workspace, because nothing ties it to a *process* in a structured way either — `pid` was only ever embedded as text inside `detail` (`"pid=1234 ..."`). `ProcessList` (GEN 3) and `NetConnections` (GEN 7) already solved the equivalent problem for point-in-time queries: cross-reference a request's workspace path against `ProcessGraph::for_workspace()`'s pid set, computed fresh at query time, no persistent state. This ADR extends that same idiom to the event stream.

## Options considered

- **Emit-time attribution** — have each ETW callback resolve its event's workspace the moment it fires, by checking the pid against a workspace registry. Rejected: Core has no persistent "these are the workspaces I'm watching" concept, and nothing asks for one yet (no `orbit watch <path>` command, no config-declared workspace list) — building one now, just to make this one feature work, is exactly the speculative infrastructure directive §45 and the project's own minimalism discipline warn against. It would also make every live callback do a fresh process-graph walk per event, a real perf cost for something query-time filtering gets for free only when someone actually asks.
- **Query-time attribution via a structured `pid` field** — chosen. `Event` gains `pid: Option<u32>` (three real producers already need it: `etw.process_*`/`etw.file_*`/`etw.net_*`); `Events{workspace}` cross-references it against a fresh `ProcessGraph::for_workspace()` pid set, identical in shape to `ProcessList{workspace}`/`NetConnections{workspace}`. No new persistent state, no new mechanism — the third use of an idiom this codebase already trusts.
- **A generic multi-event "correlation ID"** (the scenario GEN 4's `Event::id` doc comment anticipated: one cause producing several events, e.g. one request emitting both an `ipc.*` and a `workspace.*` event). Rejected for this generation: inspecting every `handle_request` arm shows none currently emits more than one event per cause — the scenario has no real producer today. Building a correlation-ID mechanism for it now would be speculative complexity for a case that doesn't exist yet, so it stays deferred, stated plainly rather than built ahead of need.
- **Restructuring `WorkspaceGraph` (GEN 2/ADR-003) into a richer node/edge graph** that events attach to as first-class nodes. Rejected: ADR-003 deliberately scoped it flat; nothing this generation's actual capability needs requires it to be more than that. Correlation is delivered as a query capability layered across `orbit-events`/`orbit-process`/`orbit-ipc`/`orbit-core`, not a Workspace Graph schema change — directive §6/§18's "graph" language is thesis-level direction, not a mandate that every generation touch `orbit_workspace::WorkspaceGraph`'s type.

## Decision

`orbit_events::Event` gains `pid: Option<u32>` — the correlation key. All three ETW trace callbacks in `orbit-core::server::run` now pass `Some(ev.pid)`; every other producer (Core's own IPC-request events — `ipc.ping`, `ipc.status`, ...) passes `None`, because those events are about Core itself, not a workspace's process.

`RequestBody::Events` gains `workspace: Option<String>` (`#[serde(default)]`). The handler computes the same pid set `ProcessList`/`NetConnections` already compute (`orbit_process::snapshot()?.for_workspace(path)`), filters `bus.recent(limit)` to events whose `pid` is in that set (a pid-less event is excluded — it isn't attributable to any workspace's process), and stamps the matched workspace path onto the returned `EventInfo` rows that didn't already have one from their producer — so the CLI's pre-existing `ws=` column, which has shown `-` since GEN 4, now shows real data for a filtered query. `orbit events [limit] [workspace-path]` and a `pid=` column round out the CLI.

## Implementation

- `crates/orbit-events/src/lib.rs` — `Event.pid: Option<u32>`; `EventBus::emit` gains a `pid` parameter (26 call sites across the workspace updated, including the crate's own test suite).
- `crates/orbit-core/src/server.rs` — the three ETW callbacks pass `Some(ev.pid)`; `RequestBody::Events` handling computes the workspace pid-filter and stamps matched rows via `to_event_info(event, matched_workspace)`. `PidHistory` (bounded pid→image-path cache, 512 entries, FIFO-evicted) and `pid_belongs_to_workspace()`, added after the elevated round below surfaced the short-lived-process gap.
- `crates/orbit-process/src/lib.rs` — `path_is_under()` (extracted from `for_workspace`, now shared) and `image_path_of()` (extracted from `enrich()`, callable standalone for one pid without a full snapshot).
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Events.workspace` (`#[serde(default)]`); `EventInfo.pid` (`#[serde(default)]`).
- `crates/orbit-cli/src/main.rs` — `orbit events [limit] [workspace-path]`; prints `pid=`.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — `events_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error`.
- `crates/orbit-events/src/lib.rs` tests — `emit_records_pid_when_the_producer_has_one`.
- `crates/orbit-core/src/server.rs` tests (new `#[cfg(test)] mod tests`, first unit tests in this file) — `to_event_info_stamps_the_matched_workspace_onto_a_pid_only_event`, `to_event_info_never_overwrites_a_workspace_a_producer_already_set`, `to_event_info_leaves_workspace_none_when_neither_source_has_one`.

## Verification

`cargo test --workspace`: 53 tests (44 before this ADR's work began, 49 after the initial correlation mechanism, 53 after the `PidHistory` fix below), all pass — `to_event_info`'s stamping logic is unit-tested directly against synthetic pid-bearing/workspace-bearing events, since driving a real pid-bearing event through the full IPC stack needs a live elevated ETW trace. Real binaries, unelevated: `orbit events` shows `pid=-` for every currently-possible unelevated event; `orbit events <limit> <this-repo-path>` returns an empty list — the *correct* real behavior unelevated (no pid-bearing event exists yet to match), not a bug.

**Elevated positive-match confirmation — done by the user, real data, not asserted.** With `orbit-core.exe` running as Administrator under `C:\Python\Orbit`, a workspace-filtered query (`orbit events <limit> "C:\Python\Orbit"`) correctly matched and stamped `ws=C:\Python\Orbit` onto real `etw.file_created` events whose `pid` (8984) is Core's own — Core's image lives under the workspace and it was still running at query time, so `ProcessGraph::for_workspace` found it and the join worked exactly as designed, across 150+ real events in one query. This is genuine confirmation that the correlation mechanism itself — the new code this ADR is about — is correct.

**A real limitation this test surfaced, then fixed in the same generation, not left open:** the first attempt used `orbit.exe ping` (a process that starts and exits in under a second) as the test subject. Its `etw.process_started`/`etw.process_exited` events never matched the workspace filter, because by the time the query ran, that pid no longer existed in a fresh `orbit_process::snapshot()` — a point-in-time snapshot cannot find a process that already exited. Root cause, precisely: `ProcessTraceEvent::image_file_name` (the only path-shaped data the process trace's own event carries) is a bare filename (`orbit.exe`), never a path — confirmed by the real elevated output itself (`etw.process_started pid=7696 ppid=17032 orbit.exe`), not assumed — so there was nothing to check workspace containment against even if a pid history existed.

**The fix:** `orbit_process::image_path_of(pid)` (new, extracted from the existing `enrich()` used by `snapshot()`) is called the instant a `Started`/`AlreadyRunning` event fires, while the process is presumably still alive, and the result is kept in a new bounded `PidHistory` (`orbit-core::server`, FIFO-evicted at 512 entries, same discipline as `EventBus`). `Events{workspace}`'s filter now checks the live `for_workspace` pid set first (covers still-running processes, proven above with Core's own pid) and falls back to `PidHistory` + the new public `orbit_process::path_is_under` (extracted from `for_workspace`'s own containment logic, now shared) for a pid that's since exited. Real, unit-tested proof this actually closes the gap: `pid_belongs_to_workspace_finds_a_pid_only_in_history_not_live_pids` records this test's own real pid+path into a `PidHistory`, passes an *empty* live-pid set (simulating "already exited, gone from any fresh snapshot"), and confirms the match still succeeds — the exact scenario the `orbit.exe ping` test hit for real.

**A separate, pre-existing question this test made visible, not introduced by this ADR:** a large burst of `etw.file_created` events for clearly-unrelated binaries (`svchost.exe`, `mysqld.exe`, `postgres.exe`, VS Code, Claude Code, ...) all shared Core's own pid as their `record.process_id()` (ADR-007's header-PID choice for the file trace). Other events in the same session showed correct, diverse pids for genuinely different real processes (e.g. the shell process that actually launched `orbit.exe`, the Prefetch service creating a `.pf` file) — so header-PID attribution isn't uniformly broken, but this specific burst looks like a startup-rundown artifact of the file-trace `UserTrace` session (attributed to whoever started the session) rather than genuine per-file misattribution. Not resolved here — flagged as an ADR-007 follow-up question (added there), since it's about GEN 6's mechanism, not this generation's correlation logic, which correctly propagated whatever pid `orbit-etw` handed it.

## Performance implications

Not measured. `Events{workspace}` does one extra `orbit_process::snapshot()` call per filtered query (same cost `ProcessList`/`NetConnections` already pay), not per event — bounded by request rate, not event volume.

## Security implications

No new trust boundary. `pid` was already visible in `detail` text for ETW events (`"pid=1234 ..."`) — this generation makes it a structured field, not a new disclosure. Workspace-filtered `Events` can now reveal *which* pid-bearing events belong to a given workspace path, which is strictly less information than an unfiltered query already returns (`workspace: None` returns everything, filter or no filter).

## Failure modes

`Events{workspace: Some(path)}` where `orbit_process::snapshot()` itself fails → `unwrap_or_default()` yields an empty pid set, so the query returns an empty (not error) result — same "best-effort, not fatal" contract `NetConnections` already established for the identical failure. A pid-less event under a workspace filter is excluded, never included by accident — verified by `events_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error` and the real unelevated run above.

## Alternatives rejected

See "Options considered."

## Limitations

**The `PidHistory` fix only covers the process trace.** `etw.file_*`/`etw.net_*` events carry a `pid` too, but if that pid's *only* record ever came from a file/network event (never a process-start event — e.g. Core started after the process, or the process trace itself is inactive/unelevated while the other two aren't), there's no history entry to fall back on and only the live-snapshot path applies. Not a gap discovered this generation to leave open — `PidHistory` is populated exclusively from the process trace by design, since that's the only trace whose events are inherently about a process's identity (start/exit); file/network events are about what a process *did*, and always carry a pid that (if it's a real, still-attributable process) the process trace should also have seen. `PidHistory` is capped at 512 entries (fixed, not `Config`-tunable — nothing yet asks for that) and, like every bounded structure in this codebase, will silently stop remembering older pids under enough process churn between an event and the query that reads it; no test exercises that eviction boundary against a real high-churn workload, only the unit-level FIFO behavior (`pid_history_evicts_oldest_past_capacity`).

Service/build/dependency correlation (directive §32's full GEN 8 wording) isn't addressed — those subsystems don't exist yet (GEN 9/11/13); this ADR only correlates what GEN 3/6/7 actually instrument (process/filesystem/network). No multi-event correlation ID (see Options considered) — deferred until a real producer emits more than one event per cause. The underlying event-bus capacity problem (ADR-007/008, default 1024 entries too small for combined trace volume) is unchanged by this generation — a workspace filter narrows what's *returned*, not what survives eviction in the first place. The file-trace header-PID rundown-burst question (see Verification) is tracked in ADR-007, not here.
