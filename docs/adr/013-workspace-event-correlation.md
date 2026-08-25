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
- `crates/orbit-core/src/server.rs` — the three ETW callbacks pass `Some(ev.pid)`; `RequestBody::Events` handling computes the workspace pid-filter and stamps matched rows via `to_event_info(event, matched_workspace)`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Events.workspace` (`#[serde(default)]`); `EventInfo.pid` (`#[serde(default)]`).
- `crates/orbit-cli/src/main.rs` — `orbit events [limit] [workspace-path]`; prints `pid=`.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — `events_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error`.
- `crates/orbit-events/src/lib.rs` tests — `emit_records_pid_when_the_producer_has_one`.
- `crates/orbit-core/src/server.rs` tests (new `#[cfg(test)] mod tests`, first unit tests in this file) — `to_event_info_stamps_the_matched_workspace_onto_a_pid_only_event`, `to_event_info_never_overwrites_a_workspace_a_producer_already_set`, `to_event_info_leaves_workspace_none_when_neither_source_has_one`.

## Verification

`cargo test --workspace`: 49 tests (up from 44), all pass — `to_event_info`'s stamping logic is unit-tested directly against synthetic pid-bearing/workspace-bearing events (this generation's actual new logic), since driving a real pid-bearing event through the full IPC stack needs a live elevated ETW trace, unavailable in this environment (same honest limitation as ADR-006/007/008's unelevated test suites). Real binaries, unelevated: `orbit events` shows `pid=-` for every currently-possible unelevated event (`ipc.*`, `etw.*_unavailable` — none carry a pid, correctly); `orbit events <limit> <this-repo-path>` returns an empty list, which is the *correct* real behavior right now (no pid-bearing event exists yet to match, unelevated) — not a bug, and itself proof the filter runs the real code path rather than silently no-op'ing. A meaningful positive-match end-to-end confirmation (a real ETW event's pid actually landing inside a workspace-filtered result) needs an elevated session generating real activity for a real workspace's processes — not run in this generation, since the mechanism it depends on (the pid field and the filter) is what's being introduced here, not a pre-existing one being re-verified.

## Performance implications

Not measured. `Events{workspace}` does one extra `orbit_process::snapshot()` call per filtered query (same cost `ProcessList`/`NetConnections` already pay), not per event — bounded by request rate, not event volume.

## Security implications

No new trust boundary. `pid` was already visible in `detail` text for ETW events (`"pid=1234 ..."`) — this generation makes it a structured field, not a new disclosure. Workspace-filtered `Events` can now reveal *which* pid-bearing events belong to a given workspace path, which is strictly less information than an unfiltered query already returns (`workspace: None` returns everything, filter or no filter).

## Failure modes

`Events{workspace: Some(path)}` where `orbit_process::snapshot()` itself fails → `unwrap_or_default()` yields an empty pid set, so the query returns an empty (not error) result — same "best-effort, not fatal" contract `NetConnections` already established for the identical failure. A pid-less event under a workspace filter is excluded, never included by accident — verified by `events_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error` and the real unelevated run above.

## Alternatives rejected

See "Options considered."

## Limitations

**Not verified against a real positive match** — see Verification; this needs an elevated session with real workspace-scoped process activity, not available this generation. Service/build/dependency correlation (directive §32's full GEN 8 wording) isn't addressed — those subsystems don't exist yet (GEN 9/11/13); this ADR only correlates what GEN 3/6/7 actually instrument (process/filesystem/network). No multi-event correlation ID (see Options considered) — deferred until a real producer emits more than one event per cause. The underlying event-bus capacity problem (ADR-007/008, default 1024 entries too small for combined trace volume) is unchanged by this generation — a workspace filter narrows what's *returned*, not what survives eviction in the first place; a workspace's own events can still be evicted before a query ever runs if unrelated system-wide volume fills the buffer first.
