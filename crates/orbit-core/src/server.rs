//! IPC foundation (directive §24): the server half. One request, one
//! response, one connection — a CLI invocation connects, asks one thing,
//! gets one answer, disconnects.
//! ponytail: no persistent multi-request sessions, no async runtime, one
//! thread per connection. GEN 1 traffic is a handful of local CLI
//! invocations. Revisit when a client needs to hold a session open (a
//! streaming `watch` command, say).

use crate::config::Config;
use crate::workspace::Workspace;
use interprocess::local_socket::{
    traits::ListenerExt,
    GenericNamespaced, ListenerOptions, Stream, ToNsName,
};
use orbit_ipc::{read_message, write_message, Request, RequestBody, Response, ResponseBody, PROTOCOL_VERSION};
use std::io::BufReader;
use std::path::Path;
use std::time::Instant;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Run the IPC server on `pipe_name`. Blocks forever, accepting connections
/// one at a time, until the process is killed.
pub fn run(pipe_name: &str, _config: &Config) -> std::io::Result<()> {
    let name = pipe_name.to_ns_name::<GenericNamespaced>()?;
    let listener = ListenerOptions::new().name(name).create_sync()?;
    let started = Instant::now();
    let pid = std::process::id();

    for conn in listener.incoming() {
        // A single bad connection attempt (e.g. the peer vanished mid-accept)
        // must not take the server down.
        if let Ok(conn) = conn {
            handle_connection(conn, pid, started);
        }
    }
    Ok(())
}

fn handle_connection(conn: Stream, pid: u32, started: Instant) {
    let mut reader = BufReader::new(conn);
    let outcome: std::io::Result<Option<Request>> = read_message(&mut reader);
    // Hand the connection back for writing. Any bytes still buffered beyond
    // the one line we read are dropped — GEN 1 is one request per
    // connection, so there's nothing pipelined behind it to lose.
    let mut conn = reader.into_inner();

    let resp = match outcome {
        Ok(Some(req)) if req.version == PROTOCOL_VERSION => handle_request(req.body, pid, started),
        Ok(Some(req)) => Response::error(format!("unsupported protocol version {}", req.version)),
        Ok(None) => return, // peer closed without sending anything
        Err(e) => Response::error(format!("malformed request: {e}")),
    };

    let _ = write_message(&mut conn, &resp);
}

fn handle_request(body: RequestBody, pid: u32, started: Instant) -> Response {
    match body {
        RequestBody::Ping => Response::new(ResponseBody::Pong { pid, version: VERSION.to_string() }),
        RequestBody::WorkspaceId { path } => match Workspace::identify(Path::new(&path)) {
            Ok(ws) => Response::new(ResponseBody::WorkspaceId { id: ws.id(), root: ws.root.display().to_string() }),
            Err(e) => Response::error(format!("cannot identify workspace at '{path}': {e}")),
        },
        RequestBody::Status => Response::new(ResponseBody::Status {
            pid,
            uptime_secs: started.elapsed().as_secs(),
            version: VERSION.to_string(),
        }),
        RequestBody::WorkspaceDiscover { path } => match orbit_workspace::discover(Path::new(&path)) {
            Ok(graph) => Response::new(ResponseBody::WorkspaceGraph {
                root: graph.root.display().to_string(),
                components: graph
                    .components
                    .into_iter()
                    .map(|c| orbit_ipc::ComponentInfo {
                        kind: c.kind.as_str().to_string(),
                        evidence: c.evidence.display().to_string(),
                        detail: c.detail,
                    })
                    .collect(),
            }),
            Err(e) => Response::error(format!("cannot discover workspace at '{path}': {e}")),
        },
        RequestBody::ProcessList { workspace } => match orbit_process::snapshot() {
            Ok(graph) => {
                let procs: Vec<&orbit_process::Process> = match &workspace {
                    Some(path) => graph.for_workspace(Path::new(path)),
                    None => graph.processes.iter().collect(),
                };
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
    }
}
