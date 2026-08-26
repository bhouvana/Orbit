//! Event system (directive §11/§12, GEN 4): a common event shape, and a
//! bounded in-process bus that Orbit Core's own subsystems emit into.
//!
//! ponytail: `Event` only carries the fields GEN 4 actually has producers
//! for (`operation`, `workspace`, `detail`) — not §11's full eventual shape
//! (`process`, `thread`, `resource`). Adding always-`None` fields nothing
//! sets yet is speculative; add each when a real producer needs it (GEN 5's
//! ETW consumption is the likely trigger for `process`/`thread`).
//!
//! ponytail: no persistence — the bus is memory-only, bounded, oldest-
//! evicted-first. That bound *is* GEN 4's retention policy (ADR-011): never
//! grow unbounded (directive §30), and there is nothing on disk to corrupt
//! or validate on load. Revisit when a real reason to persist events
//! appears (a `snapshot` needing historical events, GEN 10+).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub struct Event {
    /// Monotonically increasing within one bus's lifetime. Also doubles as
    /// this event's correlation ID for GEN 4 — nothing yet produces more
    /// than one event per cause, so there's no group to correlate against.
    /// A real correlation ID (shared across several events from one cause,
    /// e.g. one IPC request producing both an `ipc.*` and a `workspace.*`
    /// event) is GEN 8 (Workspace Correlation) territory.
    pub id: u64,
    pub timestamp: SystemTime,
    /// What happened, dotted-namespace style (e.g. `"workspace.discover"`,
    /// `"process.snapshot"`, `"ipc.ping"`) — directive §11's "operation".
    pub operation: String,
    /// The process this event is about, when there is one — directive
    /// §11's "process" field, added GEN 8 once real producers needed it
    /// (the three ETW traces: `etw.process_*`/`etw.file_*`/`etw.net_*`).
    /// `None` for events about Core itself, not a process (`ipc.ping`,
    /// `ipc.status`, ...). This is the correlation key GEN 8's
    /// workspace-filtered `Events` query joins against — see
    /// `docs/adr/013-workspace-event-correlation.md`.
    pub pid: Option<u32>,
    /// Workspace root the event is scoped to, when applicable. Populated by
    /// some IPC-level producers directly (`workspace.discover`, ...); for
    /// ETW-sourced events this stays `None` at emit time (Core has no
    /// "these are the workspaces I'm watching" registry) and is instead
    /// computed at query time by `Events{workspace}` cross-referencing
    /// `pid` above against `ProcessGraph::for_workspace` — see ADR-013.
    pub workspace: Option<String>,
    /// Short human-readable extra context.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusStats {
    /// Total events ever passed to `emit`, including ones since dropped.
    pub received: u64,
    /// Events evicted before anyone could read them, because the buffer was
    /// full when a newer event arrived (directive §12 — telemetry loss must
    /// be visible, never silently swallowed).
    pub dropped: u64,
    /// Events currently held.
    pub buffered: usize,
    pub capacity: usize,
}

struct Inner {
    capacity: usize,
    next_id: u64,
    received: u64,
    dropped: u64,
    buffer: VecDeque<Event>,
}

/// A bounded, FIFO-eviction, multi-producer event bus. One `EventBus`
/// belongs to one running Core; every connection-handling call shares it
/// through an `Arc`.
pub struct EventBus {
    inner: Mutex<Inner>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        EventBus {
            inner: Mutex::new(Inner {
                capacity,
                next_id: 0,
                received: 0,
                dropped: 0,
                buffer: VecDeque::new(),
            }),
        }
    }

    /// Record one event, evicting the oldest buffered event(s) if this push
    /// exceeds capacity. Never blocks, never fails — an event bus that can
    /// reject an emit is worse than one that drops with visibility.
    /// Returns the assigned id.
    pub fn emit(
        &self,
        operation: impl Into<String>,
        pid: Option<u32>,
        workspace: Option<String>,
        detail: Option<String>,
    ) -> u64 {
        let mut inner = self.inner.lock().unwrap();
        let id = inner.next_id;
        inner.next_id += 1;
        inner.received += 1;
        inner.buffer.push_back(Event {
            id,
            timestamp: SystemTime::now(),
            operation: operation.into(),
            pid,
            workspace,
            detail,
        });
        while inner.buffer.len() > inner.capacity {
            inner.buffer.pop_front();
            inner.dropped += 1;
        }
        id
    }

    /// Up to the `limit` most recently emitted events still buffered,
    /// oldest first (log-tail order — the last element is the newest).
    pub fn recent(&self, limit: usize) -> Vec<Event> {
        let inner = self.inner.lock().unwrap();
        let start = inner.buffer.len().saturating_sub(limit);
        inner.buffer.iter().skip(start).cloned().collect()
    }

    pub fn stats(&self) -> BusStats {
        let inner = self.inner.lock().unwrap();
        BusStats {
            received: inner.received,
            dropped: inner.dropped,
            buffered: inner.buffer.len(),
            capacity: inner.capacity,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn emit_assigns_monotonically_increasing_ids() {
        let bus = EventBus::new(10);
        let a = bus.emit("test.a", None, None, None);
        let b = bus.emit("test.b", None, None, None);
        assert!(b > a);
    }

    #[test]
    fn recent_returns_events_oldest_first_up_to_limit() {
        let bus = EventBus::new(10);
        bus.emit("test.1", None, None, None);
        bus.emit("test.2", None, None, None);
        bus.emit("test.3", None, None, None);

        let events = bus.recent(2);

        assert_eq!(events.len(), 2);
        assert_eq!(events[0].operation, "test.2");
        assert_eq!(events[1].operation, "test.3");
    }

    #[test]
    fn overflow_evicts_oldest_and_counts_as_dropped_not_lost_silently() {
        let bus = EventBus::new(2);
        bus.emit("test.1", None, None, None);
        bus.emit("test.2", None, None, None);
        bus.emit("test.3", None, None, None); // evicts test.1

        let stats = bus.stats();
        let events = bus.recent(10);

        assert_eq!(stats.received, 3);
        assert_eq!(stats.dropped, 1);
        assert_eq!(stats.buffered, 2);
        assert_eq!(
            events
                .iter()
                .map(|e| e.operation.as_str())
                .collect::<Vec<_>>(),
            vec!["test.2", "test.3"]
        );
    }

    #[test]
    fn zero_capacity_drops_everything_but_still_counts_it() {
        let bus = EventBus::new(0);
        bus.emit("test.1", None, None, None);

        let stats = bus.stats();
        assert_eq!(stats.received, 1);
        assert_eq!(stats.dropped, 1);
        assert_eq!(stats.buffered, 0);
        assert!(bus.recent(10).is_empty());
    }

    #[test]
    fn concurrent_emits_from_multiple_threads_lose_no_count() {
        let bus = Arc::new(EventBus::new(1000));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let bus = Arc::clone(&bus);
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        bus.emit("test.concurrent", None, None, None);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }

        let stats = bus.stats();
        assert_eq!(stats.received, 800);
        assert_eq!(stats.dropped, 0);
        assert_eq!(stats.buffered, 800);
    }

    #[test]
    fn emit_records_pid_when_the_producer_has_one() {
        let bus = EventBus::new(10);
        bus.emit("etw.process_started", Some(4242), None, None);
        bus.emit("ipc.ping", None, None, None);

        let events = bus.recent(10);

        assert_eq!(
            events[0].pid,
            Some(4242),
            "an ETW-shaped event must carry its subject's pid"
        );
        assert_eq!(
            events[1].pid, None,
            "an event about Core itself has no subject process"
        );
    }
}
