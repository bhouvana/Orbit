# GEN 4 Implementation Plan — Event System

Scope per roadmap (`CLAUDE.md` §32 GEN 4) and `docs/repo-structure.md`: event schema, event bus, buffering, correlation IDs, loss detection, persistence boundaries. `orbit-events` is the crate `docs/repo-structure.md` pre-committed for this.

## Scope (this generation only)

- `Event` shaped after directive §11, populated with only the fields GEN 4 has real producers for (`operation`, `workspace`, `detail`) — not the full eventual shape (`process`/`thread`/`resource`), which stays unpopulated dead weight until GEN 5 gives it something to hold.
- `EventBus`: bounded, FIFO-eviction, thread-safe (`Mutex`), in-memory only. Tracks `received`/`dropped`/`buffered`/`capacity` — directive §12's loss-visibility requirement.
- Real producers, not a bus nobody calls: Core's own `handle_request` emits one event per successfully-handled IPC request (`ipc.ping`, `workspace.discover`, `process.snapshot`, ...), reusing GEN 2/3's actual subsystems rather than synthetic test data.
- Exposed through the existing IPC pattern: `RequestBody::Events { limit }` / `ResponseBody::Events { events, stats }`, new `orbit events [limit]` CLI command.
- Retention policy (ADR-011, pre-assigned to GEN 4 by the ADR backlog): the bounded ring buffer itself *is* the policy — no disk persistence, oldest evicted first, drops counted and surfaced.

## Explicitly deferred

- `process`/`thread`/`resource` fields on `Event` — GEN 5 (ETW) is the first real producer for those.
- Real correlation IDs spanning multiple events from one cause — GEN 4 has no producer that emits more than one event per request, so `Event::id` doubles as its own correlation id. GEN 8 (Workspace Correlation) is where chains actually form.
- A streaming/`watch` IPC command — `Events` stays request/response like every other GEN 1-3 command; ADR-002's "post-GEN-4" pointer is deliberately not cashed in yet, re-deferred to whenever a real live consumer is being built.
- Disk-backed event persistence — memory-only is this generation's retention policy, not a placeholder for one; see ADR-011.

## Files touched

- `crates/orbit-events/` (new crate, stdlib only) — `Cargo.toml`, `src/lib.rs`: `Event`, `BusStats`, `EventBus`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Events`, `ResponseBody::Events`, `EventInfo`, `BusStatsInfo`.
- `crates/orbit-core/Cargo.toml` — depend on `orbit-events`.
- `crates/orbit-core/src/config.rs` — `event_buffer_capacity` (default 1024).
- `crates/orbit-core/src/server.rs` — construct the bus in `run`, thread it through `handle_connection`/`handle_request`, emit one event per handled request, handle `Events`. Drive-by fix: the module doc claimed "one thread per connection," which the code never did — corrected while touching the surrounding concurrency story.
- `crates/orbit-cli/src/main.rs` — `orbit events [limit]` command.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — events-reports-activity test, and a test proving a query never observes the event it itself generates.
- `Cargo.toml` (workspace) — add member.
- `docs/adr/005-event-schema-and-bus.md`, `docs/adr/011-telemetry-retention-policy.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md` Current Status, `README.md` — updated at the end.

## Exit criteria

- [x] `orbit-events` unit tests cover: monotonic ids, oldest-first `recent()` with a limit, overflow eviction + drop counting, the zero-capacity edge case, and a real concurrency test (8 threads emitting concurrently, no lost count).
- [x] `cargo test --workspace` passes, including IPC-level proof that Core's own request handling really emits events, and the self-observation edge case.
- [x] Real binaries: `orbit-core.exe` + a sequence of `orbit.exe` commands (`ping`, `discover`, `ps`), then `orbit.exe events` showing all three recorded with zero drops, manually verified.
- [x] ADR-005 and ADR-011 written after the above, describing what was actually built.
- [x] Status docs updated.
