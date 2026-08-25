# ADR-005 — Event Schema and Bus (GEN 4)

Status: accepted
Generation: GEN 4
Date: 2026-08-25

## Problem

GEN 2 and GEN 3 gave Orbit two point-in-time queries (workspace discovery, process snapshot) but no shared way to say "something happened." Directive §11/§32 GEN 4 requires a common event model, a bus, buffering, correlation IDs, and loss detection — the plumbing later generations (ETW ingestion GEN 5, causal correlation GEN 8, diagnostics GEN 12) all produce into and read from.

## Context

`docs/repo-structure.md` (GEN 0) pre-committed `crates/orbit-events`. Directive §11 defines the eventual full event shape (timestamp, process, thread, workspace, resource, operation, metadata, correlation ID); §12 requires telemetry loss to be explicitly modeled and visible (`events_received`, `events_dropped`, `buffer_utilization`), never silently swallowed. `docs/threat-model.md`'s "Core ↔ Windows" section already anticipated this: "Bound buffers, drop with visibility (§12) rather than block or grow unbounded" is a design requirement this ADR satisfies, not a new threat this generation introduces.

## Options considered

- **A generic pub/sub bus (multiple named topics, subscriber registration).** Rejected: GEN 4 has exactly one consumer (an `Events` IPC query) and one producer (Core's own `handle_request`). Building a subscription model for subscribers that don't exist yet is speculative complexity directive §45 rules out.
- **`std::sync::mpsc` channel as the "bus."** Rejected: a channel is consumed once — the first reader drains it, and every event with it. Orbit needs a *readable-multiple-times* recent-events buffer (an `orbit events` call the next minute should still see what happened, not just what's arrived since the last poll), which is a ring buffer with a stats side-channel, not a queue.
- **Unbounded `Vec<Event>` with a manual periodic trim.** Rejected: this is exactly the unbounded-growth failure mode directive §30 warns about — memory growth would depend on someone remembering to trim it, rather than being structurally impossible.
- **Bounded ring buffer behind a `Mutex`, with `received`/`dropped` counters and oldest-first eviction.** Chosen — the smallest structure that makes directive §12's loss-visibility requirement true by construction rather than by discipline.
- **`Event` carrying directive §11's full field set (`process`, `thread`, `resource`) from day one.** Rejected: no GEN 4 producer sets any of these — they'd be permanently `None` scaffolding for GEN 5's ETW work. Directive §45 ("no config for a value that never changes") applies equally to "no field nothing ever sets." Added when a real producer needs them.

## Decision

`orbit-events` (new crate, zero dependencies — stdlib `Mutex`/`VecDeque`/`SystemTime` only) exposes `EventBus::new(capacity)`, `.emit(operation, workspace, detail) -> u64`, `.recent(limit) -> Vec<Event>`, `.stats() -> BusStats`. `Event { id, timestamp, operation, workspace, detail }`; `id` is a monotonically increasing `u64` assigned by `emit`, and also serves as this generation's correlation ID (see Limitations). Overflow evicts the oldest buffered event and increments `dropped`; `received` counts every `emit` call regardless of whether its event survives.

One `EventBus` is created per running Core (`server::run`, sized from `Config::event_buffer_capacity`, default 1024) and passed by reference through `handle_connection`/`handle_request` — a plain reference is enough because connections are still handled sequentially on the accept loop's own thread (see ADR-002's original claim of "one thread per connection," which the GEN 1 code never actually implemented; corrected here since this ADR is the first time that inaccuracy mattered for reasoning about concurrency). `handle_request` emits one event per successfully-handled request (`ipc.ping`, `ipc.status`, `ipc.workspace_id`, `workspace.discover`, `process.snapshot`, `ipc.events`) — real producers exercising GEN 2/3's actual subsystems, not synthetic test-only data.

Exposed over IPC the same way as GEN 2/3: `RequestBody::Events { limit }` / `ResponseBody::Events { events: Vec<EventInfo>, stats: BusStatsInfo }`, flat wire DTOs with no dependency from `orbit-ipc` onto `orbit-events`. An `Events` query records its own `ipc.events` event *after* reading the buffer, so a query never observes the event it itself generates — verified by `an_events_query_does_not_observe_its_own_event`.

## Implementation

- `crates/orbit-events/src/lib.rs` — `Event`, `BusStats`, `EventBus`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Events`, `ResponseBody::Events`, `EventInfo`, `BusStatsInfo`.
- `crates/orbit-core/src/server.rs` — bus construction in `run`, emission in every `handle_request` arm, the new `Events` arm, `to_event_info()` mapping.
- `crates/orbit-core/src/config.rs` — `event_buffer_capacity` (default 1024).
- `crates/orbit-cli/src/main.rs` — `orbit events [limit]`.

## Verification

`cargo test --workspace`: 5 new unit tests in `orbit-events` (monotonic ids; `recent()` oldest-first truncated to a limit; overflow evicts oldest and counts it as dropped, not silently lost; the zero-capacity edge case — drops everything, still counts it, invariant `buffered <= capacity` holds even at the boundary; a real 8-thread concurrent-emit test proving no lost increments under the `Mutex`) + 2 new IPC integration tests (`Events` reflects a real prior `Ping`'s recorded event; the self-observation ordering guarantee). 37 tests total, all pass. Also manually verified against the compiled binaries: `orbit-core.exe`, then `orbit.exe ping` / `discover .` / `ps <dir>`, then `orbit.exe events` — showed all three as `ipc.ping`, `workspace.discover` (`2 component(s)`), `process.snapshot` (`2 process(es)`), `received=3 dropped=0 buffered=3/1024`, exactly matching what actually ran.

## Performance implications

Not benchmarked. One `Mutex` lock per `emit`/`recent`/`stats` call, at CLI-invocation volume (a handful of requests) — no measurable cost expected, no number taken. Worth a real benchmark once GEN 5 makes this a high-volume path (ETW events, not IPC requests, become the dominant producer).

## Security implications

No new trust boundary — `Events` is one more `RequestBody` variant answered over the same IPC channel ADR-002 already threat-modeled; `docs/threat-model.md` doesn't need revision. `operation`/`workspace`/`detail` strings recorded today are all Orbit-internal (naming its own request-handling), not raw user/environment data — the redaction concern directive §31 raises for *observed* telemetry (env vars, command lines) doesn't yet apply, because GEN 4 has no producer that captures anything like that. That changes at GEN 5 (ETW) — revisit redaction then, not now, since there's nothing to redact yet.

## Failure modes

`emit` never fails and never blocks — an event bus that can reject an emit is worse than one that drops with visibility, so overflow is silent-to-the-caller by design but never silent-to-the-operator (`dropped` is always readable via `stats()`/`orbit events`). No corrupted-state failure mode exists yet because nothing is persisted to disk; the "corrupted event buffer" scenario `docs/threat-model.md` flagged in GEN 0 stays a documented future concern (revisit if/when persistence is added), not a live one.

## Alternatives rejected

See "Options considered."

## Limitations

`Event::id` is not a real correlation ID — it identifies one event, not a group of events sharing a cause. Nothing in GEN 4 emits more than one event per request, so there's no group to correlate yet; a real correlation ID (e.g. one IPC request producing both an `ipc.*` event and a downstream `workspace.*`/`process.*` event, tagged with the *same* correlation value) is GEN 8's job. No `process`/`thread`/`resource` fields — `Event` only carries what GEN 4 populates. No streaming consumer — `Events` is poll/request-response like every other command; a `watch`-style live subscription (which ADR-002 flagged as "needed once there's an event stream to watch," i.e. now) is deliberately still not built, because GEN 4's actual need was the bus and its producers, not a new IPC session model — re-deferred to whenever a real live consumer forces the question. See ADR-011 for the retention-policy half of this decision.
