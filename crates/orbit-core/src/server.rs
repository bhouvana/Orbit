//! IPC foundation (directive §24): the server half. One request, one
//! response, one connection — a CLI invocation connects, asks one thing,
//! gets one answer, disconnects.
//! ponytail: no persistent multi-request sessions, no async runtime.
//! Connections are handled one at a time on the accept loop's own thread —
//! no per-connection thread spawn, which is enough at GEN 1-4 CLI-invocation
//! volume. Revisit when a client needs to hold a session open (a streaming
//! `watch` command, say) or genuine concurrent load shows up.

use crate::config::Config;
use crate::workspace::Workspace;
use interprocess::local_socket::{
    traits::ListenerExt,
    GenericNamespaced, ListenerOptions, Stream, ToNsName,
};
use orbit_events::EventBus;
use orbit_ipc::{read_message, write_message, Request, RequestBody, Response, ResponseBody, PROTOCOL_VERSION};
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Run the IPC server on `pipe_name`. Blocks forever, accepting connections
/// one at a time, until the process is killed.
pub fn run(pipe_name: &str, config: &Config) -> std::io::Result<()> {
    let name = pipe_name.to_ns_name::<GenericNamespaced>()?;
    let listener = ListenerOptions::new().name(name).create_sync()?;
    let started = Instant::now();
    let pid = std::process::id();
    // `Arc` because, as of GEN 5, this is genuinely shared across threads:
    // the accept loop below, *and* the ETW callback thread `ferrisetw`
    // spawns internally for `_process_trace` (see ADR-006). `EventBus` is
    // `Sync` (Mutex-guarded, GEN 4/ADR-005), so the `Arc` clone is enough.
    let bus = Arc::new(EventBus::new(config.event_buffer_capacity));

    // GEN 5: best-effort live process trace. A non-elevated Core (the
    // common case — see docs/threat-model.md) can't start this; that must
    // degrade to "no live process events," never take Core itself down.
    // The handle is kept alive for `run`'s lifetime (which is Core's
    // lifetime — this function never returns under normal operation) so the
    // trace isn't dropped/stopped immediately after starting.
    let etw_bus = Arc::clone(&bus);
    let (_process_trace, etw_active) = match orbit_etw::run_process_trace(move |ev| {
        let operation = match ev.kind {
            orbit_etw::ProcessEventKind::Started => "etw.process_started",
            orbit_etw::ProcessEventKind::Exited => "etw.process_exited",
            orbit_etw::ProcessEventKind::AlreadyRunning => "etw.process_seen",
        };
        etw_bus.emit(operation, None, Some(format!("pid={} ppid={} {}", ev.pid, ev.ppid, ev.image_file_name.as_deref().unwrap_or("?"))));
    }) {
        Ok(trace) => {
            bus.emit("etw.started", None, None);
            (Some(trace), true)
        }
        Err(e) => {
            bus.emit("etw.unavailable", None, Some(e));
            (None, false)
        }
    };

    for conn in listener.incoming() {
        // A single bad connection attempt (e.g. the peer vanished mid-accept)
        // must not take the server down.
        if let Ok(conn) = conn {
            handle_connection(conn, pid, started, &bus, etw_active);
        }
    }
    Ok(())
}

fn handle_connection(conn: Stream, pid: u32, started: Instant, bus: &EventBus, etw_active: bool) {
    let mut reader = BufReader::new(conn);
    let outcome: std::io::Result<Option<Request>> = read_message(&mut reader);
    // Hand the connection back for writing. Any bytes still buffered beyond
    // the one line we read are dropped — GEN 1 is one request per
    // connection, so there's nothing pipelined behind it to lose.
    let mut conn = reader.into_inner();

    let resp = match outcome {
        Ok(Some(req)) if req.version == PROTOCOL_VERSION => handle_request(req.body, pid, started, bus, etw_active),
        Ok(Some(req)) => Response::error(format!("unsupported protocol version {}", req.version)),
        Ok(None) => return, // peer closed without sending anything
        Err(e) => Response::error(format!("malformed request: {e}")),
    };

    let _ = write_message(&mut conn, &resp);
}

fn handle_request(body: RequestBody, pid: u32, started: Instant, bus: &EventBus, etw_active: bool) -> Response {
    match body {
        RequestBody::Ping => {
            bus.emit("ipc.ping", None, None);
            Response::new(ResponseBody::Pong { pid, version: VERSION.to_string() })
        }
        RequestBody::WorkspaceId { path } => match Workspace::identify(Path::new(&path)) {
            Ok(ws) => {
                bus.emit("ipc.workspace_id", Some(ws.id()), None);
                Response::new(ResponseBody::WorkspaceId { id: ws.id(), root: ws.root.display().to_string() })
            }
            Err(e) => Response::error(format!("cannot identify workspace at '{path}': {e}")),
        },
        RequestBody::Status => {
            bus.emit("ipc.status", None, None);
            Response::new(ResponseBody::Status { pid, uptime_secs: started.elapsed().as_secs(), version: VERSION.to_string(), etw_active })
        }
        RequestBody::WorkspaceDiscover { path } => match orbit_workspace::discover(Path::new(&path)) {
            Ok(graph) => {
                let root = graph.root.display().to_string();
                bus.emit("workspace.discover", Some(root.clone()), Some(format!("{} component(s)", graph.components.len())));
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
        },
        RequestBody::ProcessList { workspace } => match orbit_process::snapshot() {
            Ok(graph) => {
                let procs: Vec<&orbit_process::Process> = match &workspace {
                    Some(path) => graph.for_workspace(Path::new(path)),
                    None => graph.processes.iter().collect(),
                };
                bus.emit("process.snapshot", workspace, Some(format!("{} process(es)", procs.len())));
                Response::new(ResponseBody::ProcessList {
                    processes: procs
                        .into_iter()
                        .map(|p| orbit_ipc::ProcessInfo {
                            pid: p.pid,
                            ppid: p.ppid,
                            name: p.name.clone(),
                            image_path: p.image_path.as_ref().map(|path| path.display().to_string()),
                            working_set_bytes: p.working_set_bytes,
                            thread_count: p.thread_count,
                        })
                        .collect(),
                })
            }
            Err(e) => Response::error(format!("cannot snapshot processes: {e}")),
        },
        RequestBody::Events { limit } => {
            let events = bus.recent(limit).into_iter().map(to_event_info).collect();
            let stats = bus.stats();
            // Recorded *after* reading, so this query never sees the event
            // it itself generates — a later query sees it instead.
            bus.emit("ipc.events", None, Some(format!("limit={limit}")));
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
    }
}

fn to_event_info(e: orbit_events::Event) -> orbit_ipc::EventInfo {
    let timestamp_ms = e.timestamp.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    orbit_ipc::EventInfo { id: e.id, timestamp_ms, operation: e.operation, workspace: e.workspace, detail: e.detail }
}
