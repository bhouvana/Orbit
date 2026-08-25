//! `orbit` — the CLI half of the IPC foundation (directive §24). GEN 1
//! supports exactly the commands needed to exercise every RequestBody
//! variant end to end: ping, status, workspace.

use interprocess::local_socket::{traits::Stream as _, GenericNamespaced, Stream, ToNsName};
use orbit_ipc::{read_message, write_message, Request, RequestBody, Response, ResponseBody};
use std::io::BufReader;

fn main() {
    let mut args = std::env::args().skip(1);
    let command = args.next();

    let result = match command.as_deref() {
        Some("ping") => send(RequestBody::Ping),
        Some("status") => send(RequestBody::Status),
        Some("workspace") => match args.next() {
            Some(path) => send(RequestBody::WorkspaceId { path }),
            None => Err("usage: orbit workspace <path>".to_string()),
        },
        Some("discover") => match args.next() {
            Some(path) => send(RequestBody::WorkspaceDiscover { path }),
            None => Err("usage: orbit discover <path>".to_string()),
        },
        Some("ps") => send(RequestBody::ProcessList { workspace: args.next() }),
        Some("net") => send(RequestBody::NetConnections { workspace: args.next() }),
        Some("env") => match args.next() {
            Some(path) => send(RequestBody::Environment { path }),
            None => Err("usage: orbit env <path>".to_string()),
        },
        Some("services") => send(RequestBody::Services { workspace: args.next() }),
        Some("events") => {
            let limit = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(20);
            send(RequestBody::Events { limit, workspace: args.next() })
        }
        Some(other) => Err(format!(
            "unknown command '{other}'. Try: ping | status | workspace <path> | discover <path> | ps [workspace-path] | net [workspace-path] | env <path> | services [workspace-path] | events [limit] [workspace-path]"
        )),
        None => Err("usage: orbit <ping|status|workspace <path>|discover <path>|ps [workspace-path]|net [workspace-path]|env <path>|services [workspace-path]|events [limit] [workspace-path]>".to_string()),
    };

    if let Err(message) = result {
        eprintln!("error: {message}");
        std::process::exit(1);
    }
}

fn send(body: RequestBody) -> Result<(), String> {
    let name = orbit_ipc::PIPE_NAME
        .to_string()
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| e.to_string())?;
    let mut conn = Stream::connect(name).map_err(|e| format!("cannot reach orbit-core: {e} (is it running?)"))?;

    write_message(&mut conn, &Request::new(body)).map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(conn);
    let resp: Response = read_message(&mut reader)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "orbit-core closed the connection without responding".to_string())?;

    print(resp.body);
    Ok(())
}

fn print(body: ResponseBody) {
    match body {
        ResponseBody::Pong { pid, version } => println!("pong from orbit-core (pid {pid}, v{version})"),
        ResponseBody::WorkspaceId { id, root } => println!("workspace id: {id}\n         root: {root}"),
        ResponseBody::Status { pid, uptime_secs, version, etw_process_active, etw_file_active, etw_network_active, cpu_time_ms } => {
            let fmt = |active: bool| if active { "active" } else { "unavailable (not running elevated)" };
            let cpu = cpu_time_ms.map(|ms| format!("{ms}ms")).unwrap_or_else(|| "?".to_string());
            println!(
                "orbit-core pid={pid} version={version} uptime={uptime_secs}s cpu_time={cpu} etw.process={} etw.file={} etw.net={}",
                fmt(etw_process_active),
                fmt(etw_file_active),
                fmt(etw_network_active)
            );
        }
        ResponseBody::WorkspaceGraph { root, components } => {
            println!("workspace root: {root}");
            if components.is_empty() {
                println!("  (no recognized components)");
            }
            for c in components {
                match c.detail {
                    Some(d) => println!("  {:<8} {} ({d})", c.kind, c.evidence),
                    None => println!("  {:<8} {}", c.kind, c.evidence),
                }
            }
        }
        ResponseBody::ProcessList { processes } => {
            println!("{:<8} {:<8} {:<7} {:<24} {:>10}  PATH", "PID", "PPID", "THREADS", "NAME", "RSS");
            for p in processes {
                let rss = p.working_set_bytes.map(|b| format!("{}K", b / 1024)).unwrap_or_else(|| "?".to_string());
                println!(
                    "{:<8} {:<8} {:<7} {:<24} {:>10}  {}",
                    p.pid,
                    p.ppid,
                    p.thread_count,
                    p.name,
                    rss,
                    p.image_path.as_deref().unwrap_or("?")
                );
            }
        }
        ResponseBody::NetConnections { connections } => {
            println!("{:<5} {:<8} {:<21} {:<21} {:<12}  ", "PROTO", "PID", "LOCAL", "REMOTE", "STATE");
            for c in connections {
                let local = format!("{}:{}", c.local_addr, c.local_port);
                let remote = match (c.remote_addr, c.remote_port) {
                    (Some(a), Some(p)) => format!("{a}:{p}"),
                    _ => "-".to_string(),
                };
                println!("{:<5} {:<8} {:<21} {:<21} {:<12}", c.protocol, c.pid, local, remote, c.state.as_deref().unwrap_or("-"));
            }
        }
        ResponseBody::Environment { root, statuses } => {
            println!("environment for: {root}");
            if statuses.is_empty() {
                println!("  (no recognized components)");
            }
            for s in statuses {
                let declared = s.declared.as_deref().unwrap_or("-");
                let actual = s.actual.as_deref().unwrap_or("not found on PATH");
                let verdict = match s.matches {
                    Some(true) => "match",
                    Some(false) => "mismatch",
                    None => "unknown",
                };
                let pm = s.package_manager.map(|pm| format!(" pm={pm}")).unwrap_or_default();
                println!("  {:<8} declared={:<12} actual={:<40} {}{}", s.kind, declared, actual, verdict, pm);
            }
        }
        ResponseBody::Services { services } => {
            println!("{:<8} {:<24} {:<5} {}", "PID", "PROCESS", "PROTO", "LISTENING ON");
            for s in services {
                println!("{:<8} {:<24} {:<5} {}:{}", s.pid, s.process_name, s.protocol, s.local_addr, s.local_port);
            }
        }
        ResponseBody::Events { events, stats } => {
            println!("events: received={} dropped={} buffered={}/{}", stats.received, stats.dropped, stats.buffered, stats.capacity);
            if stats.dropped > 0 {
                println!("  warning: {} event(s) evicted before being read (buffer too small, or drained too rarely)", stats.dropped);
            }
            for e in events {
                let ws = e.workspace.as_deref().unwrap_or("-");
                let pid = e.pid.map(|p| p.to_string()).unwrap_or_else(|| "-".to_string());
                let detail = e.detail.as_deref().unwrap_or("");
                println!("  [{:>5}] {:<24} pid={:<8} ws={:<20} {}", e.id, e.operation, pid, ws, detail);
            }
        }
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
    }
}
