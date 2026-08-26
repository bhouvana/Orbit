//! IPC foundation (directive §24): the server half. One request, one
//! response, one connection — a CLI invocation connects, asks one thing,
//! gets one answer, disconnects.
//!
//! GEN 16 (directive §29, Failure Injection) found a real bug in what used
//! to be here: connections were handled one at a time on the accept loop's
//! own thread, and `read_line` (inside `handle_connection`) has no timeout —
//! so a single client that connected and never finished sending a request
//! line blocked *every other client*, forever, not just itself. A real
//! denial-of-service, found by inspecting the code rather than waiting to
//! hit it in practice. The fix tried first — `set_recv_timeout`/manual
//! `set_nonblocking` polling — is not here: both were tested for real and
//! found genuinely unsafe on this project's actual target platform (see
//! `orbit-ipc/src/lib.rs`'s own note on that dead end, and
//! `docs/adr/019-failure-and-recovery.md`). The real fix is thread-per-
//! connection instead: each accepted connection now gets its own thread, so
//! a hung connection only ever blocks itself. Plain blocking
//! `read_message`/`write_message` (GEN 1, unchanged) are correct and
//! reliable — the earlier ponytail note about *not* spawning a thread per
//! connection is superseded by this generation's real evidence that the
//! synchronous design has a real cost, not a hypothetical one.

use crate::config::Config;
use crate::workspace::Workspace;
// GEN 17 (directive §29/§32, Security Hardening): the cross-platform
// `interprocess::local_socket` listener API used through GEN 16 has no way
// to set a security descriptor on the pipe it creates — that field exists
// on the struct but isn't exposed by any public setter (checked directly
// against `interprocess` 2.4.3's own source). Windows's own default, for a
// pipe created with no explicit security descriptor, is real and
// documented, not assumed: "grant full control to the LocalSystem account,
// administrators, and the creator owner. They also grant read access to
// members of the Everyone group and the anonymous account" (Microsoft
// Learn, CreateNamedPipeW). That's a real information-disclosure gap this
// project's own `docs/threat-model.md` already named as a GEN 1 design
// requirement ("Default IPC endpoint scoped to the current user session
// only") and never actually closed until now. The Windows-native
// `os::windows::named_pipe` API *does* expose a real setter, so the
// listener is built with it instead — the wire protocol and client side
// (`orbit-cli`, still `local_socket::Stream::connect`) are unaffected,
// since both APIs create/open the exact same kind of OS object.
use interprocess::os::windows::named_pipe::{pipe_mode, DuplexPipeStream, PipeListenerOptions};
use interprocess::os::windows::security_descriptor::SecurityDescriptor;
use orbit_events::EventBus;
use orbit_ipc::{
    read_message_bounded, write_message, Request, RequestBody, Response, ResponseBody,
    MAX_MESSAGE_BYTES, PROTOCOL_VERSION,
};
use std::collections::{HashMap, VecDeque};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bounded pid → image-path history, populated the instant a process-start
/// event fires (`ProcessEventKind::Started`/`AlreadyRunning`) via
/// `orbit_process::image_path_of`. Exists for one reason: a workspace-
/// filtered `Events` query (GEN 8, ADR-013) needs to know whether a pid
/// belongs to a workspace, but a live `ProcessGraph::for_workspace()`
/// snapshot — taken at *query* time — can never find a process that already
/// exited by then (confirmed by real elevated evidence, not theoretical;
/// see ADR-013). This is what lets a short-lived process's events still be
/// attributed after the fact. FIFO-evicted like `EventBus` (ADR-011's
/// bounded-retention discipline) — "recently seen," not "every process
/// ever observed."
struct PidHistory {
    capacity: usize,
    order: VecDeque<u32>,
    paths: HashMap<u32, PathBuf>,
}

impl PidHistory {
    fn new(capacity: usize) -> Self {
        PidHistory {
            capacity,
            order: VecDeque::new(),
            paths: HashMap::new(),
        }
    }

    fn record(&mut self, pid: u32, image_path: PathBuf) {
        if !self.paths.contains_key(&pid) {
            self.order.push_back(pid);
            while self.order.len() > self.capacity {
                if let Some(evicted) = self.order.pop_front() {
                    self.paths.remove(&evicted);
                }
            }
        }
        self.paths.insert(pid, image_path);
    }

    fn image_path(&self, pid: u32) -> Option<&Path> {
        self.paths.get(&pid).map(PathBuf::as_path)
    }
}

/// Bounded map of build-root pid → the set of pids observed as that
/// root's live descendants so far (GEN 13, ADR-016). Grown in real time by
/// the process-trace callback: a `Started` event whose `ppid` is already
/// tracked under some root joins that root's own set — a transitive
/// closure built incrementally as children actually start, not computed
/// after the fact (by the time a build finishes, its short-lived child
/// processes are usually already gone, the same "a live snapshot can't
/// find an exited process" problem `PidHistory` above exists to solve,
/// solved here for a whole subtree instead of one pid). FIFO-evicted at a
/// modest cap — a crashed CLI that never sends `BuildReport` leaks one
/// entry until evicted, the same class of "no graceful shutdown" gap
/// ADR-001 already documents elsewhere, not new to this generation.
struct BuildTracker {
    capacity: usize,
    order: VecDeque<u32>,
    roots: HashMap<u32, std::collections::HashSet<u32>>,
}

impl BuildTracker {
    fn new(capacity: usize) -> Self {
        BuildTracker {
            capacity,
            order: VecDeque::new(),
            roots: HashMap::new(),
        }
    }

    fn start(&mut self, root_pid: u32) {
        if !self.roots.contains_key(&root_pid) {
            self.order.push_back(root_pid);
            while self.order.len() > self.capacity {
                if let Some(evicted) = self.order.pop_front() {
                    self.roots.remove(&evicted);
                }
            }
        }
        self.roots
            .insert(root_pid, std::collections::HashSet::from([root_pid]));
    }

    /// Called from the process-trace callback for every real `Started`
    /// event — `O(active roots)`, not `O(all processes ever)`, since only
    /// currently-tracked roots are checked.
    fn observe_start(&mut self, pid: u32, ppid: u32) {
        for tracked in self.roots.values_mut() {
            if tracked.contains(&ppid) {
                tracked.insert(pid);
            }
        }
    }

    fn snapshot(&self, root_pid: u32) -> std::collections::HashSet<u32> {
        self.roots.get(&root_pid).cloned().unwrap_or_default()
    }

    fn stop(&mut self, root_pid: u32) {
        self.roots.remove(&root_pid);
        self.order.retain(|p| *p != root_pid);
    }
}

/// Everything a connection handler needs that isn't per-request. Introduced
/// GEN 6 when a second `etw_*_active` flag made passing loose parameters
/// through `handle_connection`/`handle_request` unwieldy — a small `&`-passed
/// struct instead of five-plus positional bools/primitives. `bus` stays an
/// `Arc` here (not unwrapped) because the ETW trace callbacks hold their own
/// clones of it for Core's whole lifetime; `pid_history` for the same reason
/// (GEN 8) plus needing `Mutex` since it's actually mutated, not just read,
/// from that callback thread.
struct ServerState {
    pid: u32,
    started: Instant,
    bus: Arc<EventBus>,
    pid_history: Arc<Mutex<PidHistory>>,
    build_tracker: Arc<Mutex<BuildTracker>>,
    etw_process_active: bool,
    etw_file_active: bool,
    etw_network_active: bool,
    /// Post-roadmap (ADR-030): the real, named gap GEN 16's thread-per-
    /// connection fix left open — one hung connection can no longer block
    /// everyone, but nothing bounded how many connections could pile up at
    /// once. A flood of simultaneous connections could still exhaust
    /// threads. Counted here; `run()`'s accept loop rejects a connection
    /// outright, before spawning a thread for it, once `MAX_CONCURRENT_CONNECTIONS`
    /// is already in flight.
    active_connections: std::sync::atomic::AtomicUsize,
}

/// A generous cap for this project's real usage pattern (occasional CLI
/// invocations, `orbit build`/`services launch` tracking, the tray polling
/// every few seconds) — not a tight budget. Real, not guessed at a round
/// number for its own sake: GEN 14 never measured more than a handful of
/// concurrent clients in any real session this project has run; 64 is
/// generous headroom above that, not a number picked to sound safe.
const MAX_CONCURRENT_CONNECTIONS: usize = 64;

/// RAII guard: decrements `active_connections` when a connection's thread
/// finishes, on every exit path (normal return, or a panic inside
/// `handle_connection` unwinding past this scope) — the same "can't forget
/// to release" reasoning `HandleGuard` already uses elsewhere in this
/// codebase for OS handles, applied here to a logical resource instead.
struct ConnectionSlot<'a>(&'a std::sync::atomic::AtomicUsize);
impl Drop for ConnectionSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Same containment answer `ProcessGraph::for_workspace` gives for a
/// currently-running process, extended to a pid that's since exited via
/// `pid_history` — GEN 8's actual fix for the gap ADR-013 documented.
/// `live_pids` is computed once per query (not per event — `for_workspace`
/// itself does a full process snapshot, too expensive to repeat per event).
fn pid_belongs_to_workspace(
    pid: u32,
    live_pids: &std::collections::HashSet<u32>,
    pid_history: &Mutex<PidHistory>,
    workspace_root: &str,
) -> bool {
    if live_pids.contains(&pid) {
        return true;
    }
    pid_history
        .lock()
        .unwrap()
        .image_path(pid)
        .is_some_and(|img| orbit_process::path_is_under(img, Path::new(workspace_root)))
}

/// The up-to-`limit` most recent real (not yet wire-converted) events in
/// scope for `workspace` — GEN 8's exact pid-set/`PidHistory` cross-
/// reference, extracted here (GEN 12) so `Events` and the new `Diagnose`
/// request share one filter instead of two copies of the same logic.
fn filtered_events(
    state: &ServerState,
    limit: usize,
    workspace: &Option<String>,
) -> Vec<orbit_events::Event> {
    let live_pids: Option<std::collections::HashSet<u32>> = workspace.as_deref().map(|path| {
        orbit_process::snapshot()
            .map(|graph| {
                graph
                    .for_workspace(Path::new(path))
                    .iter()
                    .map(|p| p.pid)
                    .collect()
            })
            .unwrap_or_default()
    });
    state
        .bus
        .recent(limit)
        .into_iter()
        .filter(|e| match (workspace, e.pid) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(path), Some(pid)) => {
                pid_belongs_to_workspace(pid, live_pids.as_ref().unwrap(), &state.pid_history, path)
            }
        })
        .collect()
}

/// The pipe's DACL (GEN 17): full control to the real owner (`OW`, "Owner
/// Rights" — resolves to whoever actually owns this specific pipe object,
/// i.e. the user Core is running as, not a static template SID), to Local
/// System (`SY`), and to Built-in Administrators (`BA`). Deliberately
/// **not** present: Everyone (`WD`), Authenticated Users (`AU`), or
/// anonymous — the Windows default this replaces grants Everyone and
/// anonymous real access, which is exactly the gap this fixes. SID string
/// constants verified against Microsoft Learn's "SID Strings" reference,
/// not assumed from memory.
const PIPE_DACL_SDDL: &str = "D:(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)";

/// The connection type `handle_connection` and `ServerState`-adjacent code
/// works with — a duplex, byte-mode named pipe stream from the Windows-
/// native listener API (see this module's doc comment for why that's used
/// instead of the cross-platform `local_socket` listener).
type Conn = DuplexPipeStream<pipe_mode::Bytes>;

/// Run the IPC server on `pipe_name`. Blocks forever, accepting connections
/// one at a time, until the process is killed.
pub fn run(pipe_name: &str, config: &Config) -> std::io::Result<()> {
    // `PipeListenerOptions::path` needs the full `\\.\pipe\...` form —
    // unlike `local_socket`'s `GenericNamespaced`, this lower-level API
    // does not add the prefix itself (its own doc comment says so).
    let path = format!(r"\\.\pipe\{pipe_name}");
    let sddl = widestring::U16CString::from_str(PIPE_DACL_SDDL)
        .expect("PIPE_DACL_SDDL is a fixed, valid SDDL string with no interior NUL");
    let security_descriptor = SecurityDescriptor::deserialize(&sddl)?;
    let listener = PipeListenerOptions::new()
        .path(path)
        .mode(interprocess::os::windows::named_pipe::PipeMode::Bytes)
        .security_descriptor(Some(security_descriptor))
        .create_duplex::<pipe_mode::Bytes>()?;
    // `Arc` because, as of GEN 5, `bus` is genuinely shared across threads:
    // the accept loop below, plus the ETW callback thread(s) `ferrisetw`
    // spawns internally for each trace (see ADR-006/ADR-007). `EventBus` is
    // `Sync` (Mutex-guarded, GEN 4/ADR-005), so the `Arc` clone is enough.
    let bus = Arc::new(EventBus::new(config.event_buffer_capacity));
    // ponytail: fixed capacity, not a `Config` field like the event bus's —
    // nothing yet needs this tuned independently. Revisit together if real
    // usage shows the event bus's own capacity needs to grow (ADR-007/008
    // already flagged that as unresolved) and this should scale with it.
    let pid_history = Arc::new(Mutex::new(PidHistory::new(512)));
    // ponytail: fixed capacity, not Config-tunable — a developer runs a
    // handful of concurrent `orbit build` invocations at most, not
    // hundreds. Revisit together with the other fixed caps here if real
    // usage ever needs more.
    let build_tracker = Arc::new(Mutex::new(BuildTracker::new(64)));

    // GEN 5/6: best-effort live process/file traces. A non-elevated Core
    // (the common case — see docs/threat-model.md) can't start these; that
    // must degrade to "no live events from that trace," never take Core
    // itself down. Each handle is kept alive for `run`'s lifetime (which is
    // Core's lifetime — this function never returns under normal operation)
    // so neither trace is dropped/stopped immediately after starting. Two
    // independent `KernelTrace` sessions, so one can fail without the other.
    let process_bus = Arc::clone(&bus);
    let process_pid_history = Arc::clone(&pid_history);
    let process_build_tracker = Arc::clone(&build_tracker);
    let (_process_trace, etw_process_active) = match orbit_etw::run_process_trace(move |ev| {
        let operation = match ev.kind {
            orbit_etw::ProcessEventKind::Started => "etw.process_started",
            orbit_etw::ProcessEventKind::Exited => "etw.process_exited",
            orbit_etw::ProcessEventKind::AlreadyRunning => "etw.process_seen",
        };
        process_bus.emit(
            operation,
            Some(ev.pid),
            None,
            Some(format!(
                "pid={} ppid={} {}",
                ev.pid,
                ev.ppid,
                ev.image_file_name.as_deref().unwrap_or("?")
            )),
        );

        // GEN 13 (ADR-016): grow any tracked build's live descendant set
        // the instant a real child actually starts — the only way to
        // catch a short-lived build child, which is usually gone by the
        // time anyone could look for it after the fact.
        if matches!(ev.kind, orbit_etw::ProcessEventKind::Started) {
            process_build_tracker
                .lock()
                .unwrap()
                .observe_start(ev.pid, ev.ppid);
        }

        // GEN 8 (ADR-013): the event above only ever carries a bare
        // filename (`ev.image_file_name`), never a path — nothing to check
        // workspace containment against later. Resolve the real path now,
        // while the process is presumably still alive (`Started`/
        // `AlreadyRunning` only — an `Exited` process can't be opened
        // anymore, and by then it's too late to matter anyway). Best-effort:
        // a process that already exited in this race window just doesn't
        // get cached, same as every other "can't enrich this one" case in
        // `orbit-process`.
        if !matches!(ev.kind, orbit_etw::ProcessEventKind::Exited) {
            if let Some(path) = orbit_process::image_path_of(ev.pid) {
                process_pid_history.lock().unwrap().record(ev.pid, path);
            }
        }
    }) {
        Ok(trace) => {
            bus.emit("etw.process_started_tracing", None, None, None);
            (Some(trace), true)
        }
        Err(e) => {
            bus.emit("etw.process_unavailable", None, None, Some(e));
            (None, false)
        }
    };

    let file_bus = Arc::clone(&bus);
    let (_file_trace, etw_file_active) = match orbit_etw::run_file_trace(move |ev| {
        // ponytail: `Other(opcode)` is GEN 6's first-measurement-pass
        // diagnostic (ADR-007) — surfaces whatever the trace actually
        // delivers, since the documented Created/Deleted opcodes alone
        // produced zero live events in the first elevated run.
        let (operation, detail) = match ev.kind {
            orbit_etw::FileEventKind::Created => (
                "etw.file_created",
                format!("pid={} {}", ev.pid, ev.file_name.as_deref().unwrap_or("?")),
            ),
            orbit_etw::FileEventKind::Deleted => (
                "etw.file_deleted",
                format!("pid={} {}", ev.pid, ev.file_name.as_deref().unwrap_or("?")),
            ),
            orbit_etw::FileEventKind::Other(opcode) => (
                "etw.file_other",
                format!(
                    "pid={} opcode={opcode} {}",
                    ev.pid,
                    ev.file_name.as_deref().unwrap_or("?")
                ),
            ),
        };
        file_bus.emit(operation, Some(ev.pid), None, Some(detail));
    }) {
        Ok(trace) => {
            bus.emit("etw.file_started_tracing", None, None, None);
            (Some(trace), true)
        }
        Err(e) => {
            bus.emit("etw.file_unavailable", None, None, Some(e));
            (None, false)
        }
    };

    let network_bus = Arc::clone(&bus);
    let (_network_trace, etw_network_active) = match orbit_etw::run_network_trace(move |ev| {
        let (operation, detail) = match ev.kind {
            orbit_etw::NetworkEventKind::TcpConnectAttempted => (
                "etw.net_tcp_connect",
                format!(
                    "pid={} {}:{} -> {}:{}",
                    ev.pid,
                    ev.local_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.local_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string())
                ),
            ),
            orbit_etw::NetworkEventKind::TcpDisconnectIssued => (
                "etw.net_tcp_disconnect",
                format!(
                    "pid={} {}:{} -> {}:{}",
                    ev.pid,
                    ev.local_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.local_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string())
                ),
            ),
            // Post-roadmap: event IDs 10/11 were already arriving through
            // this same trace's existing keyword subscription — real
            // parsing of a field that was previously discarded into
            // `Other(10)`/`Other(11)`, not a new mechanism. See
            // `NetworkEventKind::TcpDataSent`'s doc comment.
            orbit_etw::NetworkEventKind::TcpDataSent => (
                "etw.net_data_sent",
                format!(
                    "pid={} {}:{} -> {}:{} bytes={}",
                    ev.pid,
                    ev.local_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.local_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.bytes
                        .map(|b| b.to_string())
                        .unwrap_or_else(|| "?".to_string())
                ),
            ),
            orbit_etw::NetworkEventKind::TcpDataReceived => (
                "etw.net_data_received",
                format!(
                    "pid={} {}:{} -> {}:{} bytes={}",
                    ev.pid,
                    ev.local_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.local_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.remote_port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "?".to_string()),
                    ev.bytes
                        .map(|b| b.to_string())
                        .unwrap_or_else(|| "?".to_string())
                ),
            ),
            orbit_etw::NetworkEventKind::Other(opcode) => {
                ("etw.net_other", format!("pid={} opcode={opcode}", ev.pid))
            }
        };
        network_bus.emit(operation, Some(ev.pid), None, Some(detail));
    }) {
        Ok(trace) => {
            bus.emit("etw.net_started_tracing", None, None, None);
            (Some(trace), true)
        }
        Err(e) => {
            bus.emit("etw.net_unavailable", None, None, Some(e));
            (None, false)
        }
    };

    // GEN 16: `Arc` so each connection's own thread (below) can hold a real,
    // owned handle to the shared state instead of borrowing across a thread
    // boundary that has no lifetime tying it back to `run`'s stack frame.
    let state = Arc::new(ServerState {
        pid: std::process::id(),
        started: Instant::now(),
        bus,
        pid_history,
        build_tracker,
        etw_process_active,
        etw_file_active,
        etw_network_active,
        active_connections: std::sync::atomic::AtomicUsize::new(0),
    });

    // `.flatten()`: a single bad connection attempt (e.g. the peer vanished
    // mid-accept) must not take the server down — silently skipped, same as
    // the `if let Ok(...) = conn` this replaced.
    for mut conn in listener.incoming().flatten() {
        // Post-roadmap (ADR-030): real backpressure — a connection
        // count check *before* spawning its thread, so a flood of
        // simultaneous connections gets a real, immediate `Error`
        // response and a closed connection instead of an unbounded
        // pile of threads. `fetch_add` first, then check: if it would
        // exceed the cap, back it out immediately (no window where a
        // burst of concurrent accepts could all pass a check-then-add
        // race and blow past the cap).
        let count = state
            .active_connections
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        if count > MAX_CONCURRENT_CONNECTIONS {
            state
                .active_connections
                .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            let resp = Response::error(format!("server busy: {MAX_CONCURRENT_CONNECTIONS} connections already in flight, try again"));
            let _ = write_message(&mut conn, &resp);
            continue;
        }

        // GEN 16: one thread per connection — see this module's doc
        // comment for why. A hung connection (or a slow one, or a
        // connection whose peer never reads its response) now only
        // ever blocks its own thread, never the accept loop, so the
        // next connection is accepted and served immediately
        // regardless of what any earlier connection is doing.
        let state = Arc::clone(&state);
        std::thread::spawn(move || {
            let _slot = ConnectionSlot(&state.active_connections);
            handle_connection(conn, &state);
        });
    }
    Ok(())
}

fn handle_connection(conn: Conn, state: &ServerState) {
    let mut reader = BufReader::new(conn);
    let outcome: std::io::Result<Option<Request>> =
        read_message_bounded(&mut reader, MAX_MESSAGE_BYTES);
    // Hand the connection back for writing. Any bytes still buffered beyond
    // the one line we read are dropped — GEN 1 is one request per
    // connection, so there's nothing pipelined behind it to lose.
    let mut conn = reader.into_inner();

    let resp = match outcome {
        Ok(Some(req)) if req.version == PROTOCOL_VERSION => handle_request(req.body, state),
        Ok(Some(req)) => Response::error(format!("unsupported protocol version {}", req.version)),
        Ok(None) => return, // peer closed without sending anything
        Err(e) => Response::error(format!("malformed request: {e}")),
    };

    let _ = write_message(&mut conn, &resp);
}

fn handle_request(body: RequestBody, state: &ServerState) -> Response {
    let bus = &state.bus;
    match body {
        RequestBody::Ping => {
            bus.emit("ipc.ping", None, None, None);
            Response::new(ResponseBody::Pong {
                pid: state.pid,
                version: VERSION.to_string(),
            })
        }
        RequestBody::WorkspaceId { path } => match Workspace::identify(Path::new(&path)) {
            Ok(ws) => {
                bus.emit("ipc.workspace_id", None, Some(ws.id()), None);
                Response::new(ResponseBody::WorkspaceId {
                    id: ws.id(),
                    root: ws.root.display().to_string(),
                })
            }
            Err(e) => Response::error(format!("cannot identify workspace at '{path}': {e}")),
        },
        RequestBody::Status => {
            bus.emit("ipc.status", None, None, None);
            Response::new(ResponseBody::Status {
                pid: state.pid,
                uptime_secs: state.started.elapsed().as_secs(),
                version: VERSION.to_string(),
                etw_process_active: state.etw_process_active,
                etw_file_active: state.etw_file_active,
                etw_network_active: state.etw_network_active,
                cpu_time_ms: orbit_process::self_cpu_time_ms(),
            })
        }
        RequestBody::WorkspaceDiscover { path } => {
            match orbit_workspace::discover(Path::new(&path)) {
                Ok(graph) => {
                    let root = graph.root.display().to_string();
                    bus.emit(
                        "workspace.discover",
                        None,
                        Some(root.clone()),
                        Some(format!("{} component(s)", graph.components.len())),
                    );
                    Response::new(ResponseBody::WorkspaceGraph {
                        root,
                        components: graph
                            .components
                            .into_iter()
                            .map(|c| orbit_ipc::ComponentInfo {
                                kind: c.kind.as_str().to_string(),
                                evidence: c.evidence.display().to_string(),
                                detail: c.detail,
                            })
                            .collect(),
                    })
                }
                Err(e) => Response::error(format!("cannot discover workspace at '{path}': {e}")),
            }
        }
        RequestBody::ProcessList { workspace } => match orbit_process::snapshot() {
            Ok(graph) => {
                let procs: Vec<&orbit_process::Process> = match &workspace {
                    Some(path) => graph.for_workspace(Path::new(path)),
                    None => graph.processes.iter().collect(),
                };
                bus.emit(
                    "process.snapshot",
                    None,
                    workspace,
                    Some(format!("{} process(es)", procs.len())),
                );
                Response::new(ResponseBody::ProcessList {
                    processes: procs
                        .into_iter()
                        .map(|p| orbit_ipc::ProcessInfo {
                            pid: p.pid,
                            ppid: p.ppid,
                            name: p.name.clone(),
                            image_path: p
                                .image_path
                                .as_ref()
                                .map(|path| path.display().to_string()),
                            working_set_bytes: p.working_set_bytes,
                            thread_count: p.thread_count,
                            cpu_time_ms: p.cpu_time_ms,
                        })
                        .collect(),
                })
            }
            Err(e) => Response::error(format!("cannot snapshot processes: {e}")),
        },
        RequestBody::NetConnections { workspace } => match orbit_process::snapshot_connections() {
            Ok(connections) => {
                // Same client-side filter `ProcessList` already applies:
                // no workspace-scoping in the mechanism itself (ADR-008's
                // open item, same as ADR-007's for the file trace), so
                // cross-reference against a fresh process snapshot's own
                // `for_workspace` pid set. A `None` workspace or a snapshot
                // failure (best-effort, not fatal to this request) just
                // means "don't filter."
                let pids: Option<std::collections::HashSet<u32>> =
                    workspace.as_deref().map(|path| {
                        orbit_process::snapshot()
                            .map(|graph| {
                                graph
                                    .for_workspace(Path::new(path))
                                    .iter()
                                    .map(|p| p.pid)
                                    .collect()
                            })
                            .unwrap_or_default()
                    });
                let filtered: Vec<&orbit_process::Connection> = connections
                    .iter()
                    .filter(|c| pids.as_ref().is_none_or(|pids| pids.contains(&c.pid)))
                    .collect();
                bus.emit(
                    "net.connections",
                    None,
                    workspace,
                    Some(format!("{} connection(s)", filtered.len())),
                );
                Response::new(ResponseBody::NetConnections {
                    connections: filtered
                        .into_iter()
                        .map(|c| orbit_ipc::ConnectionInfo {
                            protocol: c.protocol.as_str().to_string(),
                            pid: c.pid,
                            local_addr: c.local_addr.to_string(),
                            local_port: c.local_port,
                            remote_addr: c.remote_addr.map(|a| a.to_string()),
                            remote_port: c.remote_port,
                            state: c.state.map(|s| s.as_str().to_string()),
                        })
                        .collect(),
                })
            }
            Err(e) => Response::error(format!("cannot snapshot connections: {e}")),
        },
        RequestBody::Environment { path } => match orbit_workspace::discover(Path::new(&path)) {
            Ok(graph) => {
                let statuses = orbit_workspace::environment(&graph);
                let root = graph.root.display().to_string();
                bus.emit(
                    "workspace.environment",
                    None,
                    Some(root.clone()),
                    Some(format!("{} component(s)", statuses.len())),
                );
                Response::new(ResponseBody::Environment {
                    root,
                    statuses: statuses
                        .into_iter()
                        .map(|s| orbit_ipc::ToolchainStatusInfo {
                            kind: s.kind.as_str().to_string(),
                            declared: s.declared,
                            actual: s.actual,
                            matches: s.matches,
                            package_manager: s.package_manager,
                        })
                        .collect(),
                })
            }
            Err(e) => Response::error(format!("cannot discover workspace at '{path}': {e}")),
        },
        RequestBody::Services { workspace } => {
            // Not a new mechanism: a join of ProcessList (GEN 3) and
            // NetConnections (GEN 7), filtered to Listen — "this
            // workspace's processes, and the ports they're listening on
            // right now." A connection whose pid isn't in `pid_names`
            // (either genuinely not this workspace's, or the process
            // snapshot's best-effort enrichment couldn't resolve it) is
            // silently excluded rather than shown with an unknown name —
            // same conservative default as `for_workspace` itself.
            match (
                orbit_process::snapshot(),
                orbit_process::snapshot_connections(),
            ) {
                (Ok(pgraph), Ok(connections)) => {
                    let procs: Vec<&orbit_process::Process> = match &workspace {
                        Some(path) => pgraph.for_workspace(Path::new(path)),
                        None => pgraph.processes.iter().collect(),
                    };
                    let pid_names: std::collections::HashMap<u32, &str> =
                        procs.iter().map(|p| (p.pid, p.name.as_str())).collect();
                    let services: Vec<orbit_ipc::ServiceInfo> = connections
                        .iter()
                        .filter(|c| c.state == Some(orbit_process::TcpState::Listen))
                        .filter_map(|c| {
                            pid_names.get(&c.pid).map(|name| orbit_ipc::ServiceInfo {
                                pid: c.pid,
                                process_name: name.to_string(),
                                protocol: c.protocol.as_str().to_string(),
                                local_addr: c.local_addr.to_string(),
                                local_port: c.local_port,
                            })
                        })
                        .collect();
                    bus.emit(
                        "workspace.services",
                        None,
                        workspace,
                        Some(format!("{} service(s)", services.len())),
                    );
                    Response::new(ResponseBody::Services { services })
                }
                (Err(e), _) | (_, Err(e)) => {
                    Response::error(format!("cannot discover services: {e}"))
                }
            }
        }
        // Post-roadmap (ADR-031): a real typed graph — nodes plus typed
        // edges — assembled from exactly the same real data
        // `WorkspaceDiscover`/`ProcessList`/`Services` already produce.
        // No new observation mechanism; a genuine graph *shape* over data
        // that already existed as three separately-composed responses
        // (`init`, GEN 20). Node 0 is always the workspace root; every
        // other node's edge traces back to it or to the process that owns
        // it (`Service` nodes hang off their owning `Process` node, not
        // off the root directly — the real relationship, not a flattened
        // one).
        RequestBody::Graph { path } => match orbit_workspace::discover(Path::new(&path)) {
            Ok(wgraph) => {
                let root = wgraph.root.display().to_string();
                let mut nodes: Vec<orbit_ipc::GraphNode> =
                    vec![orbit_ipc::GraphNode::Workspace { root: root.clone() }];
                let mut edges: Vec<orbit_ipc::GraphEdge> = Vec::new();

                for c in &wgraph.components {
                    let idx = nodes.len();
                    nodes.push(orbit_ipc::GraphNode::Component {
                        kind: c.kind.as_str().to_string(),
                        evidence: c.evidence.display().to_string(),
                        detail: c.detail.clone(),
                    });
                    edges.push(orbit_ipc::GraphEdge {
                        from: 0,
                        to: idx,
                        kind: "has_component".to_string(),
                    });
                }

                // Best-effort, same as `Services`: a process/connection
                // snapshot failure degrades to "no process/service nodes"
                // rather than failing the whole graph.
                if let Ok(pgraph) = orbit_process::snapshot() {
                    let procs = pgraph.for_workspace(Path::new(&path));
                    let connections = orbit_process::snapshot_connections().unwrap_or_default();
                    let mut process_node_idx: std::collections::HashMap<u32, usize> =
                        std::collections::HashMap::new();
                    for p in &procs {
                        let idx = nodes.len();
                        nodes.push(orbit_ipc::GraphNode::Process {
                            pid: p.pid,
                            name: p.name.clone(),
                        });
                        edges.push(orbit_ipc::GraphEdge {
                            from: 0,
                            to: idx,
                            kind: "has_process".to_string(),
                        });
                        process_node_idx.insert(p.pid, idx);
                    }
                    for c in connections
                        .iter()
                        .filter(|c| c.state == Some(orbit_process::TcpState::Listen))
                    {
                        if let Some(&proc_idx) = process_node_idx.get(&c.pid) {
                            let svc_idx = nodes.len();
                            let name = procs
                                .iter()
                                .find(|p| p.pid == c.pid)
                                .map(|p| p.name.clone())
                                .unwrap_or_default();
                            nodes.push(orbit_ipc::GraphNode::Service {
                                pid: c.pid,
                                process_name: name,
                                protocol: c.protocol.as_str().to_string(),
                                local_port: c.local_port,
                            });
                            edges.push(orbit_ipc::GraphEdge {
                                from: proc_idx,
                                to: svc_idx,
                                kind: "listens_on".to_string(),
                            });
                        }
                    }
                }

                bus.emit(
                    "workspace.graph",
                    None,
                    Some(root.clone()),
                    Some(format!("{} node(s) {} edge(s)", nodes.len(), edges.len())),
                );
                Response::new(ResponseBody::Graph {
                    graph: orbit_ipc::WorkspaceGraphInfo { root, nodes, edges },
                })
            }
            Err(e) => Response::error(format!("cannot discover workspace at '{path}': {e}")),
        },
        RequestBody::SnapshotCreate { path } => match orbit_snapshot::create(Path::new(&path)) {
            Ok(snapshot) => {
                let canonical = Path::new(&path)
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from(&path));
                let dir = orbit_snapshot::default_storage_dir(&canonical);
                match orbit_snapshot::save(&snapshot, &dir) {
                    Ok(file) => {
                        bus.emit(
                            "snapshot.create",
                            None,
                            Some(snapshot.workspace_root.clone()),
                            Some(format!("id={}", snapshot.id)),
                        );
                        Response::new(ResponseBody::SnapshotCreated {
                            path: file.display().to_string(),
                            snapshot: to_snapshot_info(snapshot),
                        })
                    }
                    Err(e) => Response::error(format!("cannot save snapshot: {e}")),
                }
            }
            Err(e) => Response::error(format!("cannot create snapshot for '{path}': {e}")),
        },
        RequestBody::SnapshotList { path } => match Path::new(&path).canonicalize() {
            Ok(canonical) => match orbit_snapshot::list_for_workspace(
                &orbit_snapshot::default_storage_dir(&canonical),
            ) {
                Ok(ids) => Response::new(ResponseBody::SnapshotList { ids }),
                Err(e) => Response::error(format!("cannot list snapshots: {e}")),
            },
            Err(e) => Response::error(format!("cannot resolve workspace at '{path}': {e}")),
        },
        RequestBody::SnapshotShow { path, id } => match Path::new(&path).canonicalize() {
            Ok(canonical) => {
                match orbit_snapshot::load(&orbit_snapshot::default_storage_dir(&canonical), &id) {
                    Ok(snapshot) => Response::new(ResponseBody::SnapshotShown {
                        snapshot: to_snapshot_info(snapshot),
                    }),
                    Err(e) => Response::error(format!("cannot load snapshot '{id}': {e}")),
                }
            }
            Err(e) => Response::error(format!("cannot resolve workspace at '{path}': {e}")),
        },
        RequestBody::SnapshotDiff { path, id_a, id_b } => match Path::new(&path).canonicalize() {
            Ok(canonical) => {
                let dir = orbit_snapshot::default_storage_dir(&canonical);
                match (
                    orbit_snapshot::load(&dir, &id_a),
                    orbit_snapshot::load(&dir, &id_b),
                ) {
                    (Ok(a), Ok(b)) => {
                        bus.emit(
                            "snapshot.diff",
                            None,
                            Some(canonical.display().to_string()),
                            Some(format!("{id_a}..{id_b}")),
                        );
                        Response::new(ResponseBody::SnapshotDiffed {
                            diff: to_diff_info(orbit_snapshot::diff(&a, &b)),
                        })
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        Response::error(format!("cannot load snapshots to diff: {e}"))
                    }
                }
            }
            Err(e) => Response::error(format!("cannot resolve workspace at '{path}': {e}")),
        },
        RequestBody::SnapshotReproducePlan { path, id } => match Path::new(&path).canonicalize() {
            Ok(canonical) => {
                match orbit_snapshot::load(&orbit_snapshot::default_storage_dir(&canonical), &id) {
                    Ok(snapshot) => {
                        match orbit_snapshot::reproduction_plan(&snapshot, &canonical) {
                            Ok(plan) => {
                                bus.emit(
                                    "snapshot.reproduce_plan",
                                    None,
                                    Some(canonical.display().to_string()),
                                    Some(format!("id={id} steps={}", plan.steps.len())),
                                );
                                Response::new(ResponseBody::SnapshotReproducePlan {
                                    steps: plan
                                        .steps
                                        .into_iter()
                                        .map(|s| orbit_ipc::ReproductionStepInfo {
                                            kind: s.kind,
                                            snapshot_version: s.snapshot_version,
                                            current_version: s.current_version,
                                            command: s.command.map(|(program, args)| {
                                                std::iter::once(program).chain(args).collect()
                                            }),
                                            exact: s.exact,
                                        })
                                        .collect(),
                                })
                            }
                            Err(e) => {
                                Response::error(format!("cannot compute reproduction plan: {e}"))
                            }
                        }
                    }
                    Err(e) => Response::error(format!("cannot load snapshot '{id}': {e}")),
                }
            }
            Err(e) => Response::error(format!("cannot resolve workspace at '{path}': {e}")),
        },
        RequestBody::SnapshotImageExportPlan { path, out_file } => {
            // Real bug, caught by running the actual binary against a real
            // WSL distro (docs/adr/010-environment-reproduction.md's GEN
            // 11 continuation): `canonicalize()` rewrites a `\\wsl$\...`
            // UNC path into Windows's verbatim form
            // (`\\?\UNC\wsl$\Ubuntu\...`), which `wsl_distro_of`'s
            // `\\wsl$\`/`\\wsl.localhost\` prefix check doesn't recognize —
            // canonicalizing *before* checking silently broke detection
            // for every WSL-hosted workspace. Fix: check the distro
            // against the path exactly as given; canonicalize separately,
            // only to validate the path actually resolves.
            let distro = orbit_workspace::wsl_distro_of(Path::new(&path));
            match Path::new(&path).canonicalize() {
                Ok(_) => {
                    let command = distro.as_deref().and_then(|d| {
                        orbit_snapshot::image_export_command(d, Path::new(&out_file))
                    });
                    bus.emit(
                        "snapshot.image_export_plan",
                        None,
                        Some(path.clone()),
                        Some(format!("distro={distro:?}")),
                    );
                    Response::new(ResponseBody::SnapshotImageExportPlan {
                        distro,
                        command: command
                            .map(|(program, args)| std::iter::once(program).chain(args).collect()),
                    })
                }
                Err(e) => Response::error(format!("cannot resolve workspace at '{path}': {e}")),
            }
        }
        RequestBody::SnapshotImageImportPlan {
            in_file,
            distro_name,
            install_location,
        } => {
            let command = orbit_snapshot::image_import_command(
                &distro_name,
                Path::new(&install_location),
                Path::new(&in_file),
            );
            bus.emit(
                "snapshot.image_import_plan",
                None,
                None,
                Some(format!("distro={distro_name}")),
            );
            Response::new(ResponseBody::SnapshotImageImportPlan {
                command: command
                    .map(|(program, args)| std::iter::once(program).chain(args).collect()),
            })
        }
        RequestBody::SnapshotHistory { path } => match Path::new(&path).canonicalize() {
            Ok(canonical) => {
                match orbit_snapshot::history(&orbit_snapshot::default_storage_dir(&canonical)) {
                    Ok(entries) => {
                        bus.emit(
                            "snapshot.history",
                            None,
                            Some(canonical.display().to_string()),
                            Some(format!("{} transition(s)", entries.len())),
                        );
                        Response::new(ResponseBody::SnapshotHistory {
                            entries: entries
                                .into_iter()
                                .map(|e| orbit_ipc::SnapshotHistoryEntryInfo {
                                    from_id: e.from_id,
                                    to_id: e.to_id,
                                    diff: to_diff_info(e.diff),
                                })
                                .collect(),
                        })
                    }
                    Err(e) => Response::error(format!("cannot compute snapshot history: {e}")),
                }
            }
            Err(e) => Response::error(format!("cannot resolve workspace at '{path}': {e}")),
        },
        RequestBody::Events { limit, workspace } => {
            let events = filtered_events(state, limit, &workspace)
                .into_iter()
                .map(|e| to_event_info(e, workspace.as_deref()))
                .collect();
            let stats = bus.stats();
            // Recorded *after* reading, so this query never sees the event
            // it itself generates — a later query sees it instead.
            bus.emit("ipc.events", None, None, Some(format!("limit={limit}")));
            Response::new(ResponseBody::Events {
                events,
                stats: orbit_ipc::BusStatsInfo {
                    received: stats.received,
                    dropped: stats.dropped,
                    buffered: stats.buffered,
                    capacity: stats.capacity,
                },
            })
        }
        RequestBody::Diagnose { workspace, limit } => {
            let events = filtered_events(state, limit, &workspace);
            let explanation = orbit_diagnostics::explain(&events, workspace.clone());
            let names = live_process_names();
            bus.emit(
                "diagnostics.explain",
                None,
                workspace.clone(),
                Some(format!(
                    "{} events, {} anomalies",
                    explanation.total_events,
                    explanation.anomalies.len()
                )),
            );
            Response::new(ResponseBody::Diagnosis {
                explanation: to_explanation_info(explanation, &names),
            })
        }
        RequestBody::BuildStart { root_pid } => {
            state.build_tracker.lock().unwrap().start(root_pid);
            bus.emit("build.start", Some(root_pid), None, None);
            // Honest up front: unelevated, the process trace never fires,
            // so the tracked set can never grow past the root pid itself —
            // told to the caller now rather than only discovered from a
            // suspiciously small report later.
            Response::new(ResponseBody::BuildStarted {
                tracking: state.etw_process_active,
            })
        }
        RequestBody::BuildReport { root_pid } => {
            let tracked = state.build_tracker.lock().unwrap().snapshot(root_pid);
            state.build_tracker.lock().unwrap().stop(root_pid);
            // A very large limit, not "all" (the bus has no such API) —
            // cheap or not, a build's own events are almost certainly
            // still in the buffer, `recent` already bounds by the bus's
            // own capacity regardless of what's asked for.
            let events: Vec<orbit_events::Event> = bus
                .recent(1_000_000)
                .into_iter()
                .filter(|e| e.pid.is_some_and(|pid| tracked.contains(&pid)))
                .collect();
            let explanation = orbit_diagnostics::explain(&events, None);
            let names = live_process_names();
            // Post-roadmap (`orbit trace`, ADR-029): the raw, chronological
            // (`bus.recent` is already oldest-first) event sequence for
            // this tracked pid set — the real, honest first slice of
            // directive §17/§18's "causal timeline." Not a new
            // correlation-id mechanism: the tracked pid set `BuildTracker`
            // already computes (GEN 13, ADR-016) *is* the correlation key,
            // reused rather than reinvented. `explanation` (the aggregate)
            // is unchanged and still returned alongside it — `trace` and
            // `build`/`services launch` share one request/response, just
            // render different parts of the same real data.
            let timeline: Vec<orbit_ipc::EventInfo> =
                events.into_iter().map(|e| to_event_info(e, None)).collect();
            bus.emit(
                "build.report",
                Some(root_pid),
                None,
                Some(format!(
                    "tracked={} events={}",
                    tracked.len(),
                    explanation.total_events
                )),
            );
            Response::new(ResponseBody::BuildReported {
                explanation: to_explanation_info(explanation, &names),
                tracked_pid_count: tracked.len(),
                elevated: state.etw_process_active,
                timeline,
            })
        }
    }
}

/// `matched_workspace` is the path a workspace-filtered `Events` query
/// matched this event against (GEN 8) — stamped onto the wire row so
/// `orbit events <limit> <path>` actually shows something in the `ws=`
/// column instead of `-`, without mutating the stored `Event` (the bus
/// itself has no notion of "this event belongs to this workspace," only
/// the query does). `None` (no filter, or an event whose own `workspace`
/// a producer already set — `workspace.discover` etc., GEN 4) leaves
/// `e.workspace` as recorded.
fn to_event_info(e: orbit_events::Event, matched_workspace: Option<&str>) -> orbit_ipc::EventInfo {
    let timestamp_ms = to_millis(e.timestamp);
    let workspace = e
        .workspace
        .or_else(|| matched_workspace.map(str::to_string));
    orbit_ipc::EventInfo {
        id: e.id,
        timestamp_ms,
        operation: e.operation,
        pid: e.pid,
        workspace,
        detail: e.detail,
    }
}

/// Best-effort pid -> name from a live process snapshot, cosmetic not
/// load-bearing (same "`None` for a pid that's since exited" contract as
/// every other pid-to-name lookup in this codebase) — one Toolhelp
/// snapshot, shared by `Diagnose` and `BuildReport` instead of two copies.
fn live_process_names() -> std::collections::HashMap<u32, String> {
    orbit_process::snapshot()
        .map(|g| g.processes.into_iter().map(|p| (p.pid, p.name)).collect())
        .unwrap_or_default()
}

fn to_millis(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn to_explanation_info(
    e: orbit_diagnostics::Explanation,
    names: &std::collections::HashMap<u32, String>,
) -> orbit_ipc::ExplanationInfo {
    orbit_ipc::ExplanationInfo {
        workspace: e.workspace,
        total_events: e.total_events,
        window_start_ms: e.window_start.map(to_millis),
        window_end_ms: e.window_end.map(to_millis),
        by_category: e.by_category,
        by_pid: e
            .by_pid
            .into_iter()
            .map(|p| orbit_ipc::PidActivityInfo {
                pid: p.pid,
                process_name: names.get(&p.pid).cloned(),
                event_count: p.event_count,
                first_seen_ms: to_millis(p.first_seen),
                last_seen_ms: to_millis(p.last_seen),
                by_category: p.by_category,
            })
            .collect(),
        anomalies: e.anomalies.into_iter().map(|a| a.description).collect(),
    }
}

fn to_snapshot_info(s: orbit_snapshot::Snapshot) -> orbit_ipc::SnapshotInfo {
    orbit_ipc::SnapshotInfo {
        id: s.id,
        taken_at_unix: s.taken_at_unix,
        workspace_root: s.workspace_root,
        git_branch: s.git_branch,
        git_commit: s.git_commit,
        components: s
            .components
            .into_iter()
            .map(|c| orbit_ipc::ComponentSnapshotInfo {
                kind: c.kind,
                declared_version: c.declared_version,
                actual_version: c.actual_version,
                package_manager: c.package_manager,
            })
            .collect(),
        processes: s
            .processes
            .into_iter()
            .map(|p| orbit_ipc::ProcessSnapshotInfo {
                pid: p.pid,
                name: p.name,
                image_path: p.image_path,
            })
            .collect(),
        services: s
            .services
            .into_iter()
            .map(|sv| orbit_ipc::ServiceSnapshotInfo {
                process_name: sv.process_name,
                protocol: sv.protocol,
                local_port: sv.local_port,
            })
            .collect(),
        lockfiles: s.lockfiles,
    }
}

fn to_diff_info(d: orbit_snapshot::SnapshotDiff) -> orbit_ipc::SnapshotDiffInfo {
    orbit_ipc::SnapshotDiffInfo {
        git_branch: d.git_branch,
        git_commit: d.git_commit,
        components_added: d.components_added,
        components_removed: d.components_removed,
        processes_added: d.processes_added,
        processes_removed: d.processes_removed,
        services_added: d.services_added,
        services_removed: d.services_removed,
        dependencies_changed: d.dependencies_changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_belongs_to_workspace_finds_a_pid_only_in_history_not_live_pids() {
        // The real GEN 8 fix (ADR-013): a pid that already exited (so it's
        // absent from `live_pids`, exactly like `for_workspace` would
        // report for it now) must still be attributable via `pid_history` —
        // real image path, not a fabricated one.
        let path = orbit_process::image_path_of(std::process::id())
            .expect("this process can resolve its own path");
        let exe_dir = path.parent().unwrap().to_str().unwrap();
        let history = Mutex::new(PidHistory::new(10));
        history
            .lock()
            .unwrap()
            .record(std::process::id(), path.clone());
        let live_pids = std::collections::HashSet::new(); // empty: "not currently running" per the live snapshot

        assert!(pid_belongs_to_workspace(
            std::process::id(),
            &live_pids,
            &history,
            exe_dir
        ));
        assert!(
            !pid_belongs_to_workspace(999_999_999, &live_pids, &history, exe_dir),
            "an unrecorded pid must not match"
        );
    }

    #[test]
    fn pid_history_evicts_oldest_past_capacity() {
        let mut history = PidHistory::new(2);
        history.record(1, PathBuf::from(r"C:\a"));
        history.record(2, PathBuf::from(r"C:\b"));
        history.record(3, PathBuf::from(r"C:\c")); // evicts pid 1

        assert!(history.image_path(1).is_none());
        assert!(history.image_path(2).is_some());
        assert!(history.image_path(3).is_some());
    }

    #[test]
    fn build_tracker_grows_the_transitive_closure_as_children_start() {
        let mut tracker = BuildTracker::new(10);
        tracker.start(100); // root

        tracker.observe_start(200, 100); // child of root
        tracker.observe_start(300, 200); // grandchild, via the child
        tracker.observe_start(999, 12345); // unrelated process, must not join

        let tracked = tracker.snapshot(100);

        assert_eq!(tracked, std::collections::HashSet::from([100, 200, 300]));
    }

    #[test]
    fn build_tracker_keeps_separate_roots_independent() {
        let mut tracker = BuildTracker::new(10);
        tracker.start(1);
        tracker.start(2);

        tracker.observe_start(11, 1);
        tracker.observe_start(22, 2);

        assert_eq!(
            tracker.snapshot(1),
            std::collections::HashSet::from([1, 11])
        );
        assert_eq!(
            tracker.snapshot(2),
            std::collections::HashSet::from([2, 22])
        );
    }

    #[test]
    fn build_tracker_stop_removes_the_root_and_its_set() {
        let mut tracker = BuildTracker::new(10);
        tracker.start(1);
        tracker.observe_start(11, 1);

        tracker.stop(1);

        assert!(tracker.snapshot(1).is_empty());
    }

    #[test]
    fn build_tracker_evicts_oldest_root_past_capacity() {
        let mut tracker = BuildTracker::new(2);
        tracker.start(1);
        tracker.start(2);
        tracker.start(3); // evicts root 1

        assert!(tracker.snapshot(1).is_empty());
        assert!(!tracker.snapshot(2).is_empty());
        assert!(!tracker.snapshot(3).is_empty());
    }

    fn raw_event(pid: Option<u32>, workspace: Option<&str>) -> orbit_events::Event {
        orbit_events::Event {
            id: 0,
            timestamp: std::time::SystemTime::now(),
            operation: "etw.process_started".to_string(),
            pid,
            workspace: workspace.map(str::to_string),
            detail: None,
        }
    }

    #[test]
    fn to_event_info_stamps_the_matched_workspace_onto_a_pid_only_event() {
        // The real GEN 8 case: an ETW-sourced event has a pid but no
        // workspace of its own (nothing sets one at emit time) — a
        // workspace-filtered query's match should show up on the wire.
        let info = to_event_info(raw_event(Some(4242), None), Some(r"C:\some\workspace"));
        assert_eq!(info.pid, Some(4242));
        assert_eq!(info.workspace.as_deref(), Some(r"C:\some\workspace"));
    }

    #[test]
    fn to_event_info_never_overwrites_a_workspace_a_producer_already_set() {
        // e.g. `workspace.discover` already stamps the discovered root
        // directly (GEN 4) — an unrelated query-time match must not clobber
        // that with a different path.
        let info = to_event_info(
            raw_event(None, Some(r"C:\real\root")),
            Some(r"C:\query\path"),
        );
        assert_eq!(info.workspace.as_deref(), Some(r"C:\real\root"));
    }

    #[test]
    fn to_event_info_leaves_workspace_none_when_neither_source_has_one() {
        let info = to_event_info(raw_event(None, None), None);
        assert_eq!(info.workspace, None);
    }
}
