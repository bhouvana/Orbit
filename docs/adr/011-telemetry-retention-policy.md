# ADR-011 — Telemetry Retention Policy (GEN 4)

Status: accepted
Generation: GEN 4 (revisit expected at GEN 10 — snapshots)
Date: 2026-08-25

## Problem

Directive §30 requires Orbit to never become an infinite event database, with explicit retention policy separating live telemetry from workspace state from historical snapshots from diagnostic artifacts. GEN 4 is the first generation that has any telemetry to retain, so this is the first generation that can actually answer the question instead of deferring it.

## Context

The ADR backlog (`docs/adr/README.md`) pre-assigned this decision to GEN 4, separately from ADR-005's event-bus architecture, specifically because it's expected to be revisited at GEN 10 once workspace snapshots exist and need their own, different retention semantics (a snapshot is explicitly meant to be kept; an event is not). Directive §31 (Privacy) also bears on this: minimizing retention is itself a privacy control, not just a memory-management one.

## Options considered

- **No retention limit — keep every event for the life of the process.** Rejected outright: this is precisely the unbounded-growth failure directive §30 names, and turns a long-running developer session (Orbit is meant to run all day, directive §31) into a slow memory leak.
- **Time-based retention (keep events from the last N minutes).** Rejected for now: requires either a background sweep thread (complexity with no current benefit) or a size-check-on-every-read (adds a code path that duplicates what bounding-on-write already gives for free). Revisit if a real need for "recent" specifically as *time*, not *count*, shows up.
- **Disk-backed persistence with rotation (write-ahead log, size-capped files).** Rejected: nothing in GEN 4 has a use case for events surviving a Core restart — there's no `orbit tail --since-last-restart` feature request, no diagnostic tool reading old events yet (that's GEN 12). Building persistence for a consumer that doesn't exist is the exact speculative-complexity directive §45 forbids.
- **Bounded in-memory ring buffer, oldest evicted first, capacity fixed at process start.** Chosen — this is what ADR-005's `EventBus` already had to build to satisfy directive §12's loss-visibility requirement; the retention policy and the loss-detection mechanism are the same piece of code, not two separate systems.

## Decision

GEN 4's retention policy is: **events live only in memory, only for the lifetime of the `orbit-core` process, in a bounded ring buffer of `Config::event_buffer_capacity` (default 1024) entries; the oldest event is evicted the instant the buffer is full, and every eviction is counted (`BusStats::dropped`) and surfaced (`orbit events` prints a warning when `dropped > 0`).** There is no disk persistence, no time-based expiry, and no way to retain an event past a Core restart. The capacity is a `Config` field precisely so this policy is a stated, changeable number — not a hardcoded assumption a future reader has to reverse-engineer from the ring buffer's size.

This is deliberately the *entire* policy for GEN 4 — not a placeholder for a more sophisticated one. Workspace Graph state (GEN 2) and process snapshots (GEN 3) already have a completely different lifetime story (queried fresh each time, never buffered at all), so "telemetry retention" only has one thing to say anything about right now: the event bus.

## Implementation

`crates/orbit-events/src/lib.rs::EventBus` — see ADR-005 for the full mechanism; this ADR is the retention-policy framing of the same code. `crates/orbit-core/src/config.rs::event_buffer_capacity` is the tunable.

## Verification

Covered by ADR-005's test suite: `overflow_evicts_oldest_and_counts_as_dropped_not_lost_silently` and `zero_capacity_drops_everything_but_still_counts_it` are, from this ADR's perspective, retention-policy tests as much as bus-mechanism tests — they prove the bound is real (memory can't grow past `capacity` events) and that every eviction is accounted for, not silently lost.

## Performance implications

Bounded by construction: memory for the event bus is `O(capacity)`, never `O(events emitted over process lifetime)`. Not benchmarked in absolute terms (bytes per `Event`), since GEN 4's default capacity (1024) is a guess pending real usage data, not a measured figure — flagged for revision once GEN 5's ETW volume gives a real number to size against.

## Security implications

Reduces exposure by construction: an old event is provably gone (evicted, not just "not shown"), which is a stronger privacy property than "retained but not currently displayed." Directive §31's "minimize collection and retention" is satisfied for GEN 4's event content specifically because that content (IPC request labels, workspace roots, component/process counts) contains nothing sensitive yet — this decision does not yet address what happens once GEN 5 starts capturing real command lines/paths/env-var names; that redaction question is explicitly out of scope here (see ADR-005 Security implications) and must be revisited before GEN 5 ships, not assumed solved by this policy.

## Failure modes

None beyond what ADR-005 already covers — there is no persistence layer here to fail, corrupt, or need recovery from.

## Alternatives rejected

See "Options considered."

## Limitations

This policy only covers the GEN 4 event bus. It says nothing about workspace snapshots (GEN 10, where this ADR is explicitly expected to be revisited or superseded — a snapshot's whole purpose is to be retained, which is the opposite default from an event), nothing about diagnostic artifacts (GEN 12), and nothing about a future persisted event log if one ever becomes necessary. The 1024-entry default capacity is a starting guess, not a measured or load-tested number.
