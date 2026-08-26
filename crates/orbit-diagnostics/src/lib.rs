//! Diagnostic Engine (directive §17/§18, GEN 12): resource attribution,
//! timeline reconstruction, and evidence-grounded anomaly detection over
//! the events GEN 4-8 already produce and correlate. Not a new observation
//! mechanism — a new lens over data that already exists.
//!
//! Deliberately does **not** attempt directive §17's own illustrative
//! example ("31.4s filesystem activity, 8.2s compiler execution") — that
//! needs per-operation *duration* (a start/end span), and every ETW event
//! this project produces (GEN 5-7) is a point event with a single
//! timestamp, not a span. What's real and computable from that data:
//! event *counts* and *first/last-seen timestamps* per process, and
//! rate-based anomaly detection — the same kind of reasoning this
//! project's own GEN 7/8 research already used to find and investigate a
//! real ~900 events/sec burst. Never claims causality (directive §16) —
//! only reports what happened, when, and from which process; the reader
//! infers cause. Build-specific "why is my build slow" analysis is
//! explicitly GEN 13's job, not this one — no build-start/build-end event
//! exists yet to anchor it.

use orbit_events::Event;
use std::collections::HashMap;
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub struct PidActivity {
    pub pid: u32,
    pub event_count: u64,
    pub first_seen: SystemTime,
    pub last_seen: SystemTime,
    /// Category -> count, sorted desc (ties broken alphabetically) for
    /// deterministic, readable output.
    pub by_category: Vec<(String, u64)>,
}

#[derive(Debug, Clone)]
pub struct Anomaly {
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct Explanation {
    pub workspace: Option<String>,
    pub total_events: u64,
    pub window_start: Option<SystemTime>,
    pub window_end: Option<SystemTime>,
    /// Category -> count across every event in scope, sorted desc.
    pub by_category: Vec<(String, u64)>,
    /// Sorted by `event_count` desc — the busiest process first.
    pub by_pid: Vec<PidActivity>,
    pub anomalies: Vec<Anomaly>,
}

/// Which dotted-namespace category an operation belongs to — reads the
/// same `operation` string convention `orbit_events::Event` already uses
/// (GEN 4), no new tagging.
pub fn category_of(operation: &str) -> &'static str {
    if operation.starts_with("etw.file_") {
        "file"
    } else if operation.starts_with("etw.process_") {
        "process"
    } else if operation.starts_with("etw.net_") {
        "network"
    } else if operation.starts_with("ipc.") {
        "ipc"
    } else if operation.starts_with("workspace.") {
        "workspace"
    } else if operation.starts_with("snapshot.") {
        "snapshot"
    } else if operation.starts_with("build.") {
        "build"
    } else if operation.starts_with("diagnostics.") {
        "diagnostics"
    } else if operation.starts_with("process.") || operation.starts_with("net.") {
        "query"
    } else {
        "other"
    }
}

/// A second-by-second bucket count must be at least this many events, *and*
/// at least this multiple of the window's average rate, to be flagged.
/// Both thresholds exist so a quiet window (a handful of events total)
/// doesn't get flagged just because one second happened to have slightly
/// more than another — a real, if arbitrary, judgment call, documented as
/// a heuristic, not a statistical test (directive §41).
const ANOMALY_MIN_COUNT: usize = 20;
const ANOMALY_RATE_MULTIPLE: f64 = 5.0;

/// Assemble a real, evidence-grounded `Explanation` from `events` — already
/// filtered to whatever scope the caller wants (a workspace's pids, a
/// limit, ...); this function doesn't do any filtering of its own, only
/// aggregation.
pub fn explain(events: &[Event], workspace: Option<String>) -> Explanation {
    let total_events = events.len() as u64;
    let window_start = events.iter().map(|e| e.timestamp).min();
    let window_end = events.iter().map(|e| e.timestamp).max();

    let mut by_category: HashMap<&'static str, u64> = HashMap::new();
    let mut by_pid: HashMap<u32, PidStats> = HashMap::new();

    for e in events {
        *by_category.entry(category_of(&e.operation)).or_insert(0) += 1;
        if let Some(pid) = e.pid {
            let stats = by_pid.entry(pid).or_insert_with(|| PidStats {
                first_seen: e.timestamp,
                last_seen: e.timestamp,
                by_category: HashMap::new(),
            });
            stats.first_seen = stats.first_seen.min(e.timestamp);
            stats.last_seen = stats.last_seen.max(e.timestamp);
            *stats
                .by_category
                .entry(category_of(&e.operation))
                .or_insert(0) += 1;
        }
    }

    let mut by_category_sorted: Vec<(String, u64)> = by_category
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    by_category_sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut by_pid_sorted: Vec<PidActivity> = by_pid
        .into_iter()
        .map(|(pid, stats)| {
            let event_count = stats.by_category.values().sum();
            let mut cats: Vec<(String, u64)> = stats
                .by_category
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
            cats.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            PidActivity {
                pid,
                event_count,
                first_seen: stats.first_seen,
                last_seen: stats.last_seen,
                by_category: cats,
            }
        })
        .collect();
    by_pid_sorted.sort_by(|a, b| {
        b.event_count
            .cmp(&a.event_count)
            .then_with(|| a.pid.cmp(&b.pid))
    });

    let anomalies = detect_rate_anomalies(events);

    Explanation {
        workspace,
        total_events,
        window_start,
        window_end,
        by_category: by_category_sorted,
        by_pid: by_pid_sorted,
        anomalies,
    }
}

struct PidStats {
    first_seen: SystemTime,
    last_seen: SystemTime,
    by_category: HashMap<&'static str, u64>,
}

/// Bucket `events` by second (Unix-epoch second, so ordering is trivially
/// correct) and flag any bucket whose count is both `ANOMALY_MIN_COUNT`+
/// and `ANOMALY_RATE_MULTIPLE`x the window's average. A real technique,
/// not a fabricated one — this is exactly how GEN 7/8's own real ~900
/// events/sec burst finding was reasoned about, made a reusable, general
/// check instead of a one-off manual read.
fn detect_rate_anomalies(events: &[Event]) -> Vec<Anomaly> {
    if events.is_empty() {
        return Vec::new();
    }
    let mut per_second: HashMap<u64, u64> = HashMap::new();
    for e in events {
        let secs = e
            .timestamp
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        *per_second.entry(secs).or_insert(0) += 1;
    }
    let span_secs = per_second.len().max(1) as f64;
    let average = events.len() as f64 / span_secs;

    let mut buckets: Vec<(u64, u64)> = per_second.into_iter().collect();
    buckets.sort_by_key(|(secs, _)| *secs);

    buckets
        .into_iter()
        .filter(|(_, count)| *count as usize >= ANOMALY_MIN_COUNT && (*count as f64) >= average * ANOMALY_RATE_MULTIPLE)
        .map(|(secs, count)| Anomaly {
            description: format!(
                "elevated event rate: {count} events at unix time {secs} ({:.1}x the {:.1}/s window average) — not a claim about cause, only about volume",
                count as f64 / average.max(1.0),
                average
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn event(id: u64, secs_offset: u64, operation: &str, pid: Option<u32>) -> Event {
        Event {
            id,
            timestamp: std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + secs_offset),
            operation: operation.to_string(),
            pid,
            workspace: None,
            detail: None,
        }
    }

    #[test]
    fn category_of_matches_real_operation_strings_already_used_elsewhere() {
        assert_eq!(category_of("etw.file_created"), "file");
        assert_eq!(category_of("etw.process_started"), "process");
        assert_eq!(category_of("etw.net_tcp_connect"), "network");
        assert_eq!(category_of("ipc.ping"), "ipc");
        assert_eq!(category_of("workspace.discover"), "workspace");
        assert_eq!(category_of("snapshot.create"), "snapshot");
        assert_eq!(category_of("build.start"), "build");
        assert_eq!(category_of("diagnostics.explain"), "diagnostics");
        assert_eq!(category_of("process.snapshot"), "query");
        assert_eq!(category_of("net.connections"), "query");
        assert_eq!(category_of("something.unrecognized"), "other");
    }

    #[test]
    fn explain_aggregates_counts_and_window_from_real_events() {
        let events = vec![
            event(0, 0, "etw.file_created", Some(100)),
            event(1, 1, "etw.file_created", Some(100)),
            event(2, 2, "etw.net_tcp_connect", Some(200)),
            event(3, 3, "ipc.ping", None),
        ];

        let explanation = explain(&events, Some("C:\\proj".to_string()));

        assert_eq!(explanation.total_events, 4);
        assert_eq!(explanation.window_start, Some(events[0].timestamp));
        assert_eq!(explanation.window_end, Some(events[3].timestamp));
        assert_eq!(
            explanation.by_category.first(),
            Some(&("file".to_string(), 2))
        );
        // pid-less ipc.ping doesn't attribute to any process.
        assert_eq!(explanation.by_pid.len(), 2);
        let pid100 = explanation.by_pid.iter().find(|p| p.pid == 100).unwrap();
        assert_eq!(pid100.event_count, 2);
        assert_eq!(pid100.by_category, vec![("file".to_string(), 2)]);
    }

    #[test]
    fn explain_on_empty_events_is_a_real_empty_result_not_a_panic() {
        let explanation = explain(&[], None);
        assert_eq!(explanation.total_events, 0);
        assert_eq!(explanation.window_start, None);
        assert!(explanation.by_pid.is_empty());
        assert!(explanation.anomalies.is_empty());
    }

    #[test]
    fn detect_rate_anomalies_flags_a_real_injected_burst() {
        // A quiet window (1 event/sec for 10s) then a real burst (30
        // events crammed into one second) — exactly the shape GEN 7/8's
        // own real ~900 events/sec finding had: mostly quiet, one loud
        // second.
        let mut events: Vec<Event> = (0..10)
            .map(|s| event(s, s, "etw.file_created", Some(1)))
            .collect();
        events.extend((0..30).map(|i| event(100 + i, 10, "etw.file_created", Some(1))));

        let anomalies = detect_rate_anomalies(&events);

        assert_eq!(anomalies.len(), 1, "exactly one second should be flagged");
        assert!(anomalies[0].description.contains("30 events"));
    }

    #[test]
    fn detect_rate_anomalies_is_quiet_for_a_real_steady_window() {
        let events: Vec<Event> = (0..20)
            .map(|s| event(s, s, "etw.file_created", Some(1)))
            .collect();
        assert!(
            detect_rate_anomalies(&events).is_empty(),
            "a steady one-event-per-second window has no anomaly to report"
        );
    }
}
