# GEN 8 Implementation Plan — Workspace Correlation

Scope per roadmap (`CLAUDE.md` §32 GEN 8): "Correlate process/filesystem/network/service/build/dependency into the Workspace Graph. Milestone: end-to-end causal timeline." Service/build/dependency don't exist as instrumented subsystems yet (GEN 9/11/13) — GEN 8 correlates what actually has data today: process (GEN 3), filesystem (GEN 6), network (GEN 7), all already flowing through the GEN 4 event bus.

## The gap this generation closes

`orbit_events::Event` has a `workspace: Option<String>` field (GEN 4) that some IPC-level producers already populate (`ipc.workspace_id`, `workspace.discover`, `process.snapshot`/`net.connections` when the request itself was workspace-filtered) — but every ETW-sourced event (`etw.process_*`, `etw.file_*`, `etw.net_*`) passes `None`, because nothing ties a live event's PID back to a workspace at emit time. The PID itself isn't even a structured field — it's embedded as text inside `detail` (`"pid=1234 ..."`), so there's nothing to join against without string-parsing.

## Decision (default chosen, not asked — ordinary implementation choice, not a §44 architectural one)

**Query-time correlation, not emit-time.** Core has no persistent "these are the workspaces I'm watching" registry (nothing asks for one yet), so a live ETW callback can't know which workspace a PID belongs to when the event happens. `ProcessList`/`NetConnections` already solved the equivalent problem by cross-referencing a *request's* workspace filter against a fresh `ProcessGraph::for_workspace()` pid set at query time — `Events` gains the same filter, reusing the same idiom a third time, not inventing a new one. This requires `Event`/`EventInfo` to carry a structured `pid: Option<u32>` (three real producers need it today — not speculative), which is the actual GEN 8 correlation key.

**Not building:** a generic multi-event "correlation ID" for one cause producing several events (the scenario GEN 4's `Event::id` doc comment anticipated) — no current handler actually emits more than one event per cause, so that mechanism has no real producer yet and stays deferred, stated plainly rather than built speculatively. Not restructuring `orbit_workspace::WorkspaceGraph` into a richer node/edge structure — ADR-003 scoped it flat deliberately, and nothing in this generation's actual capability needs it to be more than that; correlation is delivered as a query capability across existing crates.

## Files touched

- `crates/orbit-events/src/lib.rs` — `Event.pid: Option<u32>`; `EventBus::emit` gains a `pid` parameter (all call sites, including its own tests, updated).
- `crates/orbit-core/src/server.rs` — the three ETW callbacks pass `Some(ev.pid)`; every other call site passes `None`; `RequestBody::Events` handling gains the workspace pid-filter (same pattern as `ProcessList`/`NetConnections`), and stamps the matched workspace path onto filtered `EventInfo` rows so the CLI's existing `ws=` column shows real data instead of `-`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Events.workspace: Option<String>` (`#[serde(default)]` — old clients that don't send it still parse); `EventInfo.pid: Option<u32>` (`#[serde(default)]`).
- `crates/orbit-cli/src/main.rs` — `orbit events [limit] [workspace-path]`; print `pid=` when present.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — new test: an ETW-shaped event's pid survives the wire round trip; a workspace-filtered `Events` query only returns events whose pid belongs to that workspace (using this test process's own pid + its own exe directory as the "workspace", same trick `orbit-process`'s existing `for_workspace` tests already use).
- `docs/adr/013-workspace-event-correlation.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [ ] `cargo build --workspace` clean.
- [ ] `cargo test --workspace` passes, including the new correlation test.
- [ ] Real binaries: `orbit events <limit> <path>` on this repo's own build (using this shell's own PID/exe dir as a stand-in workspace, or a real elevated ETW session if available) shows filtered, workspace-stamped events with real PIDs.
- [ ] ADR-013 written.
- [ ] Status docs updated.
