//! Wire protocol between `orbit-cli` and `orbit-core`.
//!
//! Framing is one JSON object per line (newline-delimited JSON) over a local
//! socket. That's the whole framing story for GEN 1 — no length prefixes, no
//! binary encoding.
//! ponytail: JSON-per-line over a length-prefixed binary format — traffic is
//! a handful of local CLI round-trips, not a reason for a wire-efficient
//! encoding yet. Revisit if GEN 4+ pushes high-volume events over this path.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{self, BufRead, Write};

/// Bumped whenever `RequestBody`/`ResponseBody` change in an incompatible
/// way. A client and server that disagree on this must not silently
/// misinterpret each other's messages (directive: malformed/incompatible
/// messages must never crash Orbit).
pub const PROTOCOL_VERSION: u32 = 1;

/// Local-socket endpoint name `orbit-core` listens on.
pub const PIPE_NAME: &str = "orbit-core";

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub version: u32,
    pub body: RequestBody,
}

impl Request {
    pub fn new(body: RequestBody) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            body,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum RequestBody {
    /// Liveness check.
    Ping,
    /// Resolve workspace identity for a filesystem path.
    WorkspaceId { path: String },
    /// Core's own status: pid, uptime, version.
    Status,
    /// Discover the ecosystems (Git/Node/Rust/.../WSL) present at a
    /// filesystem path and assemble the initial Workspace Graph (GEN 2).
    WorkspaceDiscover { path: String },
    /// Snapshot running processes (GEN 3). `workspace: Some(path)` filters
    /// to processes whose executable lives under `path`; `None` returns
    /// every process visible to this user session.
    ProcessList { workspace: Option<String> },
    /// Read up to `limit` most recently emitted events, plus bus stats
    /// (GEN 4). `workspace: Some(path)` filters to events whose `pid`
    /// belongs to a process under `path` (GEN 8 correlation, ADR-013) —
    /// same `for_workspace` cross-reference `ProcessList`/`NetConnections`
    /// already use. `#[serde(default)]` so a client built before this field
    /// existed still parses on either end.
    Events {
        limit: usize,
        #[serde(default)]
        workspace: Option<String>,
    },
    /// Point-in-time TCP/UDP connections, owning PID included (GEN 7).
    /// `workspace: Some(path)` filters to connections owned by a process
    /// whose executable lives under `path` (same semantics as
    /// `ProcessList`'s filter, reusing the same `for_workspace` pid set);
    /// `None` returns every connection visible to this user session.
    NetConnections { workspace: Option<String> },
    /// Toolchain/package-manager detection and declared-vs-actual version
    /// status for every component `WorkspaceDiscover` would find at `path`
    /// (GEN 9).
    Environment { path: String },
    /// This workspace's own processes that are currently listening on a
    /// port — a join of `ProcessList`/`NetConnections`, not a new
    /// mechanism (GEN 9). Same `workspace` semantics as `ProcessList`.
    Services { workspace: Option<String> },
    /// Capture and persist a point-in-time snapshot of `path` (GEN 10).
    SnapshotCreate { path: String },
    /// List every snapshot id previously saved for `path`, oldest first.
    SnapshotList { path: String },
    /// Read one previously saved snapshot back.
    SnapshotShow { path: String, id: String },
    /// Compare two previously saved snapshots of the same workspace.
    SnapshotDiff {
        path: String,
        id_a: String,
        id_b: String,
    },
    /// Compare a saved snapshot against `path`'s *current* live
    /// environment and report the gap (GEN 11) — read-only, computes a
    /// plan as data, executes nothing. Safe to run through Core regardless
    /// of Core's own privilege; see `orbit-snapshot`'s module doc for why
    /// that split matters.
    SnapshotReproducePlan { path: String, id: String },
    /// Whether `path`'s root is WSL-hosted and, if so, the real
    /// `wsl --export` command that would capture its distro's entire
    /// filesystem to `out_file` (GEN 11) — read-only, computes only.
    SnapshotImageExportPlan { path: String, out_file: String },
    /// The real `wsl --import` command that would restore `in_file` as a
    /// new distro — a standalone operation, no workspace path needed.
    /// Read-only, computes only.
    SnapshotImageImportPlan {
        in_file: String,
        distro_name: String,
        install_location: String,
    },
    /// Every saved snapshot for `path`, oldest first, paired with a real
    /// diff against the one before it (GEN 15, directive §16, "Workspace
    /// Time Travel") — a timeline of *observed* changes over the only real
    /// historical corpus this project has (explicitly saved snapshots), not
    /// an automatic capture mechanism. Read-only.
    SnapshotHistory { path: String },
    /// Resource attribution, timeline reconstruction, and rate-based
    /// anomaly detection over recent events (GEN 12) — same `workspace`/
    /// `limit` semantics as `Events`, reusing its exact filter.
    Diagnose {
        workspace: Option<String>,
        limit: usize,
    },
    /// Start tracking a build's live process subtree (GEN 13) — `root_pid`
    /// is a process the *caller* already spawned (never Core; see
    /// `docs/adr/016-build-intelligence.md` for why execution deliberately
    /// stays client-side, same confused-deputy reasoning ADR-010 already
    /// established). Core grows the tracked set in real time as its own
    /// process trace reports new children.
    BuildStart { root_pid: u32 },
    /// Snapshot and stop tracking `root_pid`'s subtree, returning a real
    /// `orbit_diagnostics::Explanation` over whatever events were
    /// attributed to it.
    BuildReport { root_pid: u32 },
    /// Post-roadmap (ADR-031): a real typed graph (nodes + typed edges),
    /// not the flat, query-time-joined composition `init` already does.
    /// Directive §6 names a typed, queryable Workspace Graph as the
    /// central abstraction; this is the first genuine instance of that
    /// shape in the wire protocol — assembled from the exact same real
    /// data `WorkspaceDiscover`/`ProcessList`/`Services` already produce,
    /// not a new observation mechanism.
    Graph { path: String },
}

/// A real, typed graph node (post-roadmap, ADR-031). One variant per real
/// entity kind Orbit already observes — no "generic node with a string
/// type field," because the whole point of a typed graph is that a
/// consumer can `match` on what kind of thing it's actually looking at.
/// `id` is a stable index into `WorkspaceGraphInfo.nodes` — `GraphEdge`
/// refers to nodes by that index rather than duplicating identity.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub enum GraphNode {
    /// The workspace root itself — always node 0, the one node every other
    /// node's edges ultimately trace back to.
    Workspace {
        root: String,
    },
    Component {
        kind: String,
        evidence: String,
        detail: Option<String>,
    },
    Process {
        pid: u32,
        name: String,
    },
    Service {
        pid: u32,
        process_name: String,
        protocol: String,
        local_port: u16,
    },
}

/// A real, typed edge — `kind` is a fixed, small vocabulary
/// (`"has_component"`, `"has_process"`, `"listens_on"`), not a free-form
/// string, even though it's carried as one on the wire (same "one string
/// field beats mirroring an enum" reasoning `ComponentInfo::kind` already
/// uses) — real edges Orbit can actually derive from data it has, not a
/// speculative general-purpose relationship type.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GraphEdge {
    pub from: usize,
    pub to: usize,
    pub kind: String,
}

/// The real graph itself (post-roadmap, ADR-031) — nodes plus typed edges,
/// not a flat list. Assembled from the same real `WorkspaceDiscover`/
/// `ProcessList`/`Services` data `init` already composes; this is a
/// genuine graph *shape* over that same data, not a new observation.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct WorkspaceGraphInfo {
    pub root: String,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

/// Wire form of `orbit_workspace::Component`. `orbit-ipc` intentionally does
/// not depend on `orbit-workspace` — same boundary as `WorkspaceId` above,
/// which doesn't reuse `orbit_core::Workspace` either. `kind` is the
/// `ComponentKind::as_str()` value (e.g. `"rust"`, `"git"`), not a mirrored
/// enum: one string field beats keeping two enums in sync for ten variants.
#[derive(Debug, Serialize, Deserialize)]
pub struct ComponentInfo {
    pub kind: String,
    pub evidence: String,
    pub detail: Option<String>,
}

/// Wire form of `orbit_process::Process`. Same boundary reasoning as
/// `ComponentInfo`: `orbit-ipc` doesn't depend on `orbit-process`.
#[derive(Debug, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub image_path: Option<String>,
    pub working_set_bytes: Option<u64>,
    pub thread_count: u32,
    /// Accumulated kernel+user CPU time in milliseconds, GEN 3 extended
    /// post-roadmap (ADR-025's continuation). `#[serde(default)]` so an
    /// older client parsing a newer server's response — or a newer client
    /// parsing an older one — still succeeds, same pattern `EventInfo::pid`
    /// already established.
    #[serde(default)]
    pub cpu_time_ms: Option<u64>,
}

/// Wire form of `orbit_events::Event`. Timestamp is milliseconds since the
/// Unix epoch — a plain `u64`, not `SystemTime`, so this stays a flat DTO
/// like `ComponentInfo`/`ProcessInfo` (`orbit-ipc` doesn't depend on
/// `orbit-events` either).
#[derive(Debug, Serialize, Deserialize)]
pub struct EventInfo {
    pub id: u64,
    pub timestamp_ms: u64,
    pub operation: String,
    /// The event's subject process, when it has one — GEN 8, `#[serde(default)]`
    /// so an older server's response (no such field) still parses.
    #[serde(default)]
    pub pid: Option<u32>,
    pub workspace: Option<String>,
    pub detail: Option<String>,
}

/// Wire form of `orbit_process::Connection`. Same boundary reasoning as
/// `ProcessInfo`: `orbit-ipc` doesn't depend on `orbit-process`. `protocol`
/// and `state` are the `.as_str()` values (e.g. `"tcp"`, `"established"`),
/// same "one string field beats mirroring an enum" reasoning as
/// `ComponentInfo::kind`.
#[derive(Debug, Serialize, Deserialize)]
pub struct ConnectionInfo {
    pub protocol: String,
    pub pid: u32,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: Option<String>,
    pub remote_port: Option<u16>,
    pub state: Option<String>,
}

/// Wire form of `orbit_workspace::ToolchainStatus`. `kind` is the
/// `ComponentKind::as_str()` value, same "one string field" reasoning as
/// `ComponentInfo::kind`.
#[derive(Debug, Serialize, Deserialize)]
pub struct ToolchainStatusInfo {
    pub kind: String,
    pub declared: Option<String>,
    pub actual: Option<String>,
    pub matches: Option<bool>,
    pub package_manager: Option<String>,
}

/// One listening service: a workspace process, joined against its own
/// listening connection (GEN 9) — not a wire form of any single
/// `orbit-process` type, since it's assembled from two (`Process` +
/// `Connection`) by the `Services` handler itself.
#[derive(Debug, Serialize, Deserialize)]
pub struct ServiceInfo {
    pub pid: u32,
    pub process_name: String,
    pub protocol: String,
    pub local_addr: String,
    pub local_port: u16,
}

/// Wire forms of `orbit_snapshot`'s types (GEN 10). `orbit-ipc` doesn't
/// depend on `orbit-snapshot`, same boundary reasoning as every other
/// `*Info` type here.
#[derive(Debug, Serialize, Deserialize)]
pub struct SnapshotInfo {
    pub id: String,
    pub taken_at_unix: u64,
    pub workspace_root: String,
    pub git_branch: Option<String>,
    pub git_commit: Option<String>,
    pub components: Vec<ComponentSnapshotInfo>,
    pub processes: Vec<ProcessSnapshotInfo>,
    pub services: Vec<ServiceSnapshotInfo>,
    /// `(lockfile name, content hash)` pairs, GEN 15. `#[serde(default)]`
    /// so a client parsing an older server's response (no such field)
    /// still succeeds — same pattern `EventInfo::pid` already established.
    #[serde(default)]
    pub lockfiles: Vec<(String, String)>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ComponentSnapshotInfo {
    pub kind: String,
    pub declared_version: Option<String>,
    pub actual_version: Option<String>,
    pub package_manager: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProcessSnapshotInfo {
    pub pid: u32,
    pub name: String,
    pub image_path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ServiceSnapshotInfo {
    pub process_name: String,
    pub protocol: String,
    pub local_port: u16,
}

/// Wire form of `orbit_snapshot::ReproductionStep` (GEN 11). `command` is
/// flattened from `(program, args)` into one `Vec<String>` (`args[0]` is
/// the program) — the CLI passes it straight to
/// `std::process::Command::new(&command[0]).args(&command[1..])`, never a
/// shell, so a version string in there is never a shell-injection surface.
#[derive(Debug, Serialize, Deserialize)]
pub struct ReproductionStepInfo {
    pub kind: String,
    pub snapshot_version: Option<String>,
    pub current_version: Option<String>,
    pub command: Option<Vec<String>>,
    /// True only when `command` pins a full `major.minor.patch` version via
    /// a manager (currently: `rustup`) that distributes byte-identical
    /// signed release artifacts per version — a real, evidenced bit-for-bit
    /// guarantee for that one binary, not the whole environment. See
    /// `orbit_snapshot::ReproductionStep::exact` and
    /// `docs/adr/010-environment-reproduction.md`.
    pub exact: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SnapshotDiffInfo {
    pub git_branch: Option<(Option<String>, Option<String>)>,
    pub git_commit: Option<(Option<String>, Option<String>)>,
    pub components_added: Vec<String>,
    pub components_removed: Vec<String>,
    pub processes_added: Vec<String>,
    pub processes_removed: Vec<String>,
    pub services_added: Vec<String>,
    pub services_removed: Vec<String>,
    /// Lockfile names whose content changed, GEN 15. `#[serde(default)]`,
    /// same reasoning as `SnapshotInfo::lockfiles`.
    #[serde(default)]
    pub dependencies_changed: Vec<String>,
}

/// Wire form of `orbit_snapshot::SnapshotHistoryEntry` (GEN 15).
#[derive(Debug, Serialize, Deserialize)]
pub struct SnapshotHistoryEntryInfo {
    pub from_id: String,
    pub to_id: String,
    pub diff: SnapshotDiffInfo,
}

/// Wire forms of `orbit_diagnostics`'s types (GEN 12). `orbit-ipc` doesn't
/// depend on `orbit-diagnostics`, same boundary every other `*Info` type
/// here already follows.
#[derive(Debug, Serialize, Deserialize)]
pub struct ExplanationInfo {
    pub workspace: Option<String>,
    pub total_events: u64,
    pub window_start_ms: Option<u64>,
    pub window_end_ms: Option<u64>,
    /// Category -> count, sorted desc.
    pub by_category: Vec<(String, u64)>,
    /// Sorted by `event_count` desc — the busiest process first.
    pub by_pid: Vec<PidActivityInfo>,
    /// Human-readable descriptions — a real, evidenced observation about
    /// volume, never a claim about cause (directive §16).
    pub anomalies: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PidActivityInfo {
    pub pid: u32,
    /// Best-effort, from a live process snapshot — `None` for a pid
    /// that's since exited, same "cosmetic, not load-bearing" contract as
    /// every other best-effort name lookup in this codebase.
    pub process_name: Option<String>,
    pub event_count: u64,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub by_category: Vec<(String, u64)>,
}

/// Wire form of `orbit_events::BusStats`.
#[derive(Debug, Serialize, Deserialize)]
pub struct BusStatsInfo {
    pub received: u64,
    pub dropped: u64,
    pub buffered: usize,
    pub capacity: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub version: u32,
    pub body: ResponseBody,
}

impl Response {
    pub fn new(body: ResponseBody) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            body,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::new(ResponseBody::Error {
            message: message.into(),
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ResponseBody {
    Pong {
        pid: u32,
        version: String,
    },
    WorkspaceId {
        id: String,
        root: String,
    },
    Status {
        pid: u32,
        uptime_secs: u64,
        version: String,
        /// Whether the GEN 5 kernel process trace is actually running —
        /// `false` when Core wasn't started elevated (`SeSystemProfilePrivilege`
        /// required). `#[serde(default)]` so a client built against this
        /// field never fails to parse a response from a server built before
        /// it existed.
        #[serde(default)]
        etw_process_active: bool,
        /// Same as `etw_process_active`, for the GEN 6 file-activity trace.
        /// Gated by the same privilege, so in practice these two agree —
        /// tracked separately because each trace is its own `KernelTrace`
        /// session and can fail independently (ADR-007).
        #[serde(default)]
        etw_file_active: bool,
        /// Same as `etw_process_active`, for the GEN 7 network-connection
        /// trace — its own independent `UserTrace` session (ADR-008), can
        /// fail on its own.
        #[serde(default)]
        etw_network_active: bool,
        /// This process's own accumulated CPU time in milliseconds — see
        /// `orbit_process::self_cpu_time_ms`. `None` only if the underlying
        /// Win32 call fails. `#[serde(default)]` for the same forward-
        /// compatibility reason as the `etw_*` fields.
        #[serde(default)]
        cpu_time_ms: Option<u64>,
    },
    WorkspaceGraph {
        root: String,
        components: Vec<ComponentInfo>,
    },
    ProcessList {
        processes: Vec<ProcessInfo>,
    },
    Events {
        events: Vec<EventInfo>,
        stats: BusStatsInfo,
    },
    NetConnections {
        connections: Vec<ConnectionInfo>,
    },
    Environment {
        root: String,
        statuses: Vec<ToolchainStatusInfo>,
    },
    Services {
        services: Vec<ServiceInfo>,
    },
    SnapshotCreated {
        snapshot: SnapshotInfo,
        path: String,
    },
    SnapshotList {
        ids: Vec<String>,
    },
    SnapshotShown {
        snapshot: SnapshotInfo,
    },
    SnapshotDiffed {
        diff: SnapshotDiffInfo,
    },
    SnapshotHistory {
        entries: Vec<SnapshotHistoryEntryInfo>,
    },
    SnapshotReproducePlan {
        steps: Vec<ReproductionStepInfo>,
    },
    /// `distro: None` means `path`'s root isn't WSL-hosted at all;
    /// `distro: Some(_)` with `command: None` means it is, but `wsl.exe`
    /// wasn't found on `PATH`.
    SnapshotImageExportPlan {
        distro: Option<String>,
        command: Option<Vec<String>>,
    },
    SnapshotImageImportPlan {
        command: Option<Vec<String>>,
    },
    Diagnosis {
        explanation: ExplanationInfo,
    },
    /// `tracking: false` means the process trace isn't active (unelevated)
    /// — the tracked set will never grow past the root pid itself. Told
    /// up front, not discovered from a suspiciously empty report later.
    BuildStarted {
        tracking: bool,
    },
    BuildReported {
        explanation: ExplanationInfo,
        tracked_pid_count: usize,
        elevated: bool,
        /// The raw, chronological event sequence for the tracked pid set —
        /// post-roadmap (`orbit trace`, ADR-029). `#[serde(default)]` so an
        /// older client parsing a newer server's response still succeeds,
        /// same pattern `EventInfo::pid` already established.
        #[serde(default)]
        timeline: Vec<EventInfo>,
    },
    Graph {
        graph: WorkspaceGraphInfo,
    },
    /// The request was well-formed but couldn't be satisfied, or was
    /// malformed/unsupported-version. Never a crash, always this instead.
    Error {
        message: String,
    },
}

/// Write one message as a single `\n`-terminated JSON line.
pub fn write_message<W: Write, T: Serialize>(mut w: W, msg: &T) -> io::Result<()> {
    let mut json =
        serde_json::to_string(msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    json.push('\n');
    w.write_all(json.as_bytes())
}

/// Read one JSON line and deserialize it.
///
/// Returns `Ok(None)` on a clean EOF (the peer closed the connection without
/// sending anything) so callers can tell that apart from `Err` (the peer
/// sent bytes that aren't valid — a malformed message, handled as data, not
/// as a reason to crash).
pub fn read_message<R: BufRead, T: DeserializeOwned>(mut r: R) -> io::Result<Option<T>> {
    let mut line = String::new();
    let n = r.read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    serde_json::from_str(&line)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// A real ceiling on a single request line (GEN 17, directive §29/`docs/
/// threat-model.md`'s IPC "Denial of service" row: "Bound message size...").
/// Vastly larger than any real request this project has ever produced (GEN
/// 14's biggest measured payload was a few KB) — exists only so a
/// misbehaving or malicious same-user process's unterminated write hits a
/// real limit instead of growing Core's memory without bound.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024; // 16 MiB

/// Bounded twin of `read_message`, used by `orbit-core`'s server side (the
/// side actually exposed to another local process's input — see this
/// function's own reasoning above `MAX_MESSAGE_BYTES`). Manually walks
/// `fill_buf`/`consume` (the primitives `BufRead::read_line` itself is
/// built on) instead of calling `read_line`, because `read_line` has no way
/// to abort partway through an oversized, still-unterminated line.
pub fn read_message_bounded<R: BufRead, T: DeserializeOwned>(
    mut r: R,
    max_bytes: usize,
) -> io::Result<Option<T>> {
    let mut buf = Vec::new();
    loop {
        let chunk = r.fill_buf()?;
        if chunk.is_empty() {
            break; // clean EOF
        }
        match chunk.iter().position(|&b| b == b'\n') {
            Some(pos) => {
                buf.extend_from_slice(&chunk[..=pos]);
                r.consume(pos + 1);
                break;
            }
            None => {
                let n = chunk.len();
                if buf.len() + n > max_bytes {
                    r.consume(n); // drain what's buffered; the connection is about to be dropped anyway
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("request exceeds the {max_bytes}-byte message size limit"),
                    ));
                }
                buf.extend_from_slice(chunk);
                r.consume(n);
            }
        }
    }
    if buf.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

// GEN 16 (directive §29) tried a deadline-bounded variant of these two
// functions here, built on `set_nonblocking` + a manual poll loop, after
// finding that `set_recv_timeout`/`set_send_timeout` are hard `Unsupported`
// on this project's actual target platform (verified against `interprocess`
// 2.4.3's own source). That attempt is **not** here: real testing (the
// exact discipline this whole project has followed since GEN 5) found it
// genuinely unreliable — `interprocess`'s Windows nonblocking mode is built
// on the legacy `PIPE_NOWAIT` flag (`SetNamedPipeHandleState`), which
// produced real, reproducible truncated-read and broken-pipe failures under
// this suite's own real IPC tests. Not a tuning problem; the underlying
// primitive itself isn't safe to build on here. Reverted in favor of a
// thread-per-connection fix on the server side instead (`orbit-core`'s
// `server::run`) — plain blocking `read_message`/`write_message`, unchanged,
// remain correct and reliable. See `docs/adr/019-failure-and-recovery.md`.

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn read_message_bounded_parses_a_real_message_under_the_limit() {
        let cursor = Cursor::new(b"{\"version\":1,\"body\":\"Ping\"}\n".to_vec());
        let msg: Option<Request> = read_message_bounded(cursor, 1024).unwrap();
        assert!(matches!(
            msg,
            Some(Request {
                body: RequestBody::Ping,
                ..
            })
        ));
    }

    #[test]
    fn read_message_bounded_returns_none_on_clean_eof() {
        let cursor = Cursor::new(Vec::<u8>::new());
        let msg: Option<Request> = read_message_bounded(cursor, 1024).unwrap();
        assert!(msg.is_none());
    }

    #[test]
    fn read_message_bounded_rejects_an_unterminated_line_past_the_limit() {
        let cursor = Cursor::new(vec![b'x'; 2048]); // no newline, well past a small limit
        let result: io::Result<Option<Request>> = read_message_bounded(cursor, 1024);
        assert!(
            result.is_err(),
            "an oversized, still-unterminated line must be rejected, not read forever"
        );
    }

    #[test]
    fn read_message_bounded_accepts_a_line_exactly_at_the_limit() {
        let line = b"{\"version\":1,\"body\":\"Ping\"}\n".to_vec();
        let cursor = Cursor::new(line.clone());
        let msg: Option<Request> = read_message_bounded(cursor, line.len()).unwrap();
        assert!(
            msg.is_some(),
            "a line whose total length equals the limit must still be accepted"
        );
    }
}
