//! `orbit` — the CLI half of the IPC foundation (directive §24). GEN 1
//! supports exactly the commands needed to exercise every RequestBody
//! variant end to end: ping, status, workspace.

use interprocess::local_socket::{traits::Stream as _, GenericNamespaced, Stream, ToNsName};
use orbit_ipc::{read_message, write_message, Request, RequestBody, Response, ResponseBody};
use std::io::BufReader;

/// GEN 19 (directive §32, "CLI... downstream of the system, but the
/// existing one gets polished first — every other GEN 19 surface either
/// shells out to it (the VS Code extension) or reads the same status this
/// prints (the tray)"). Real usage text, always available — not just the
/// error message a bad invocation happened to produce.
const USAGE: &str = "usage: orbit [--json] <command> [args...]\n\n\
commands:\n  \
  init <path>          understand a workspace: discover + environment + services in one view\n  \
  graph <path> [--dot]   a real typed graph (nodes + edges), not just a flat composition -- --dot emits Graphviz DOT\n  \
  validate <path>       pass/fail check of declared vs. actual toolchain versions (exit 1 on mismatch)\n  \
  ping\n  \
  status\n  \
  workspace <path>\n  \
  discover <path>\n  \
  ps [workspace-path]\n  \
  process tree [workspace-path]      parent/child process tree\n  \
  process inspect <pid>              full detail for one process\n  \
  process kill <pid> [--yes]         terminate a process (prints what it would kill; --yes actually does it)\n  \
  services stop <pid> [--yes]        same as process kill, service-oriented name\n  \
  memory [limit] [workspace-path]    processes sorted by working set, largest first\n  \
  cpu [limit] [workspace-path]       processes sorted by accumulated CPU time, largest first\n  \
  fs hotspots [workspace-path] [event-limit]   recent file create/delete events aggregated by path (elevated only)\n  \
  net bandwidth [workspace-path] [event-limit] recent TCP send/receive events aggregated by pid, bytes sent/received (elevated only)\n  \
  net [workspace-path]\n  \
  env <path>\n  \
  services [workspace-path]\n  \
  services launch <cwd> -- <command> [args...]   launch and observe a service (same tracking as 'build')\n  \
  snapshot <create|list|show|diff|history|reproduce|image> ...\n  \
  events [limit] [workspace-path]\n  \
  diagnose [limit] [workspace-path]\n  \
  build <cwd> -- <command> [args...]\n  \
  trace <cwd> -- <command> [args...]     same as build, prints the raw chronological event timeline instead of the aggregate\n  \
  terminal install\n  \
  doctor [path]          real health-check report: Core reachability, telemetry, environment, toolchain presence, services\n\n\
flags:\n  \
  --json       print the raw response as JSON instead of formatted text\n  \
  --help, -h   print this message";

fn main() {
    // GEN 19: `--json` can appear anywhere in the argument list (a global
    // flag, not positional) — pulled out before the existing positional
    // parsing below, which is otherwise unchanged.
    let mut raw: Vec<String> = std::env::args().skip(1).collect();
    let json = if let Some(pos) = raw.iter().position(|a| a == "--json") {
        raw.remove(pos);
        true
    } else {
        false
    };

    let mut args = raw.into_iter();
    let command = args.next();

    if matches!(
        command.as_deref(),
        Some("--help") | Some("-h") | Some("help") | None
    ) {
        println!("{USAGE}");
        std::process::exit(if command.is_none() { 1 } else { 0 });
    }

    let result = match command.as_deref() {
        Some("ping") => send(RequestBody::Ping, json),
        Some("status") => send(RequestBody::Status, json),
        Some("workspace") => match args.next() {
            Some(path) => send(RequestBody::WorkspaceId { path }, json),
            None => Err("usage: orbit workspace <path>".to_string()),
        },
        Some("discover") => match args.next() {
            Some(path) => send(RequestBody::WorkspaceDiscover { path }, json),
            None => Err("usage: orbit discover <path>".to_string()),
        },
        Some("ps") => send(RequestBody::ProcessList { workspace: args.next() }, json),
        Some("net") => match args.next().as_deref() {
            Some("bandwidth") => {
                let workspace = args.next();
                let limit = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(500);
                net_bandwidth(workspace, limit)
            }
            other => send(RequestBody::NetConnections { workspace: other.map(String::from) }, json),
        },
        Some("process") => match args.next().as_deref() {
            Some("tree") => process_tree(args.next()),
            Some("inspect") => match args.next().and_then(|s| s.parse::<u32>().ok()) {
                Some(pid) => process_inspect(pid),
                None => Err("usage: orbit process inspect <pid>".to_string()),
            },
            Some("kill") => match args.next().and_then(|s| s.parse::<u32>().ok()) {
                Some(pid) => {
                    let confirmed = args.next().as_deref() == Some("--yes");
                    process_kill(pid, confirmed)
                }
                None => Err("usage: orbit process kill <pid> [--yes]".to_string()),
            },
            _ => Err("usage: orbit process <tree|inspect|kill> ...".to_string()),
        },
        Some("memory") => {
            // Same [limit] [workspace-path] convention `events`/`diagnose`
            // already use.
            let n = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(10);
            memory_top(args.next(), n)
        }
        Some("cpu") => {
            let n = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(10);
            cpu_top(args.next(), n)
        }
        Some("fs") => match args.next().as_deref() {
            Some("hotspots") => {
                let workspace = args.next();
                let limit = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(500);
                fs_hotspots(workspace, limit)
            }
            _ => Err("usage: orbit fs hotspots [workspace-path] [event-limit]".to_string()),
        },
        Some("env") => match args.next() {
            Some(path) => send(RequestBody::Environment { path }, json),
            None => Err("usage: orbit env <path>".to_string()),
        },
        Some("services") => match args.next() {
            // GEN 20 (capstone): "launch services" is real, but it isn't a
            // new mechanism — spawning a command and tracking its live
            // process tree is exactly what GEN 13's `build` already does
            // (ADR-016), and this project doesn't guess at *which* command
            // starts a workspace's services any more than it guesses at
            // its build command (same reasoning, ADR-010's Docker-image
            // precedent). `launch` is `build` under the name this
            // workflow step actually uses.
            Some(sub) if sub == "launch" => {
                let cwd = args.next();
                let mut command_args: Vec<String> = args.collect();
                if command_args.first().map(String::as_str) == Some("--") {
                    command_args.remove(0);
                }
                match cwd {
                    Some(cwd) if !command_args.is_empty() => build(cwd, command_args, false),
                    _ => Err("usage: orbit services launch <cwd> -- <command> [args...]".to_string()),
                }
            }
            // A running service *is* a process from Orbit's own model —
            // "stop" is the service-oriented name for the same real
            // capability `process kill` exposes, not a second mechanism.
            // `restart` is deliberately not built: Orbit has no real,
            // non-guessed way to know what command would relaunch an
            // arbitrary external process (the same "don't guess a
            // canonical command" reasoning ADR-010/ADR-016 already used) —
            // it only knows how to relaunch something *it* started via
            // `services launch`/`build`, which the caller can already do
            // by just running that command again.
            Some(sub) if sub == "stop" => match args.next().and_then(|s| s.parse::<u32>().ok()) {
                Some(pid) => {
                    let confirmed = args.next().as_deref() == Some("--yes");
                    process_kill(pid, confirmed)
                }
                None => Err("usage: orbit services stop <pid> [--yes]".to_string()),
            },
            workspace => send(RequestBody::Services { workspace }, json),
        },
        Some("init") => match args.next() {
            Some(path) => init(path),
            None => Err("usage: orbit init <path>".to_string()),
        },
        Some("graph") => match args.next() {
            Some(path) => {
                let dot = args.next().as_deref() == Some("--dot");
                graph(path, dot, json)
            }
            None => Err("usage: orbit graph <path> [--dot]".to_string()),
        },
        Some("validate") => match args.next() {
            Some(path) => validate(path),
            None => Err("usage: orbit validate <path>".to_string()),
        },
        Some("snapshot") => match args.next().as_deref() {
            Some("create") => match args.next() {
                Some(path) => send(RequestBody::SnapshotCreate { path }, json),
                None => Err("usage: orbit snapshot create <path>".to_string()),
            },
            Some("list") => match args.next() {
                Some(path) => send(RequestBody::SnapshotList { path }, json),
                None => Err("usage: orbit snapshot list <path>".to_string()),
            },
            Some("show") => match (args.next(), args.next()) {
                (Some(path), Some(id)) => send(RequestBody::SnapshotShow { path, id }, json),
                _ => Err("usage: orbit snapshot show <path> <id>".to_string()),
            },
            Some("diff") => match (args.next(), args.next(), args.next()) {
                (Some(path), Some(id_a), Some(id_b)) => send(RequestBody::SnapshotDiff { path, id_a, id_b }, json),
                _ => Err("usage: orbit snapshot diff <path> <id1> <id2>".to_string()),
            },
            Some("history") => match args.next() {
                Some(path) => send(RequestBody::SnapshotHistory { path }, json),
                None => Err("usage: orbit snapshot history <path>".to_string()),
            },
            Some("reproduce") => match (args.next(), args.next()) {
                (Some(path), Some(id)) => {
                    // `--apply` is the explicit, deliberate confirmation
                    // (directive §42) — without it, this only ever prints
                    // the plan, never runs anything.
                    let apply = args.next().as_deref() == Some("--apply");
                    reproduce(path, id, apply)
                }
                _ => Err("usage: orbit snapshot reproduce <path> <id> [--apply]".to_string()),
            },
            Some("image") => match args.next().as_deref() {
                Some("export") => match (args.next(), args.next()) {
                    (Some(path), Some(out_file)) => {
                        let apply = args.next().as_deref() == Some("--apply");
                        image_export(path, out_file, apply)
                    }
                    _ => Err("usage: orbit snapshot image export <path> <out-file> [--apply]".to_string()),
                },
                Some("import") => match (args.next(), args.next(), args.next()) {
                    (Some(in_file), Some(distro_name), Some(install_location)) => {
                        let apply = args.next().as_deref() == Some("--apply");
                        image_import(in_file, distro_name, install_location, apply)
                    }
                    _ => Err("usage: orbit snapshot image import <in-file> <distro-name> <install-location> [--apply]".to_string()),
                },
                _ => Err("usage: orbit snapshot image <export|import> ...".to_string()),
            },
            _ => Err("usage: orbit snapshot <create|list|show|diff|history|reproduce|image> <path> [id ...]".to_string()),
        },
        Some("events") => {
            let limit = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(20);
            send(RequestBody::Events { limit, workspace: args.next() }, json)
        }
        Some("diagnose") => {
            let limit = args.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(200);
            send(RequestBody::Diagnose { limit, workspace: args.next() }, json)
        }
        Some("build") => {
            let cwd = args.next();
            let mut command_args: Vec<String> = args.collect();
            if command_args.first().map(String::as_str) == Some("--") {
                command_args.remove(0);
            }
            match cwd {
                Some(cwd) if !command_args.is_empty() => build(cwd, command_args, false),
                _ => Err("usage: orbit build <cwd> -- <command> [args...]".to_string()),
            }
        }
        // Post-roadmap (ADR-029): the same real spawn-track-report round
        // trip `build`/`services launch` already do — a real, honest first
        // slice of directive §17/§18's "causal timeline," not the full
        // trace/replay vision (start/stop/live/export/replay against an
        // arbitrary time window) in one pass. `trace` renders the raw,
        // chronological event sequence instead of the aggregate.
        Some("trace") => {
            let cwd = args.next();
            let mut command_args: Vec<String> = args.collect();
            if command_args.first().map(String::as_str) == Some("--") {
                command_args.remove(0);
            }
            match cwd {
                Some(cwd) if !command_args.is_empty() => build(cwd, command_args, true),
                _ => Err("usage: orbit trace <cwd> -- <command> [args...]".to_string()),
            }
        }
        Some("terminal") => match args.next().as_deref() {
            Some("install") => terminal_install(),
            _ => Err("usage: orbit terminal install".to_string()),
        },
        Some("doctor") => doctor(args.next()),
        Some(other) => Err(format!("unknown command '{other}'. Run 'orbit --help' for the full command list.")),
        // Unreachable: `command == None` is handled by the early `--help`
        // check above, before this match ever runs.
        None => unreachable!("None is handled before this match"),
    };

    if let Err(message) = result {
        eprintln!("error: {message}");
        std::process::exit(1);
    }
}

fn send(body: RequestBody, json: bool) -> Result<(), String> {
    let resp = request(body)?;
    if json {
        // Raw ResponseBody as JSON — real, useful on its own for scripting,
        // and what the GEN 19 VS Code extension consumes instead of a
        // second wire-protocol implementation in TypeScript.
        println!(
            "{}",
            serde_json::to_string(&resp).map_err(|e| e.to_string())?
        );
    } else {
        print(resp);
    }
    Ok(())
}

/// The round trip alone, response body handed back uncooked — `send` wraps
/// this with the default `print`; `reproduce` needs the structured
/// `steps` to decide what to execute, not just print, so it calls this
/// directly instead.
fn request(body: RequestBody) -> Result<ResponseBody, String> {
    let name = orbit_ipc::PIPE_NAME
        .to_string()
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| e.to_string())?;
    let mut conn = Stream::connect(name)
        .map_err(|e| format!("cannot reach orbit-core: {e} (is it running?)"))?;

    write_message(&mut conn, &Request::new(body)).map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(conn);
    let resp: Response = read_message(&mut reader)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "orbit-core closed the connection without responding".to_string())?;

    Ok(resp.body)
}

/// `orbit snapshot reproduce <path> <id> [--apply]`. Fetches a read-only
/// plan from Core (`orbit_snapshot::reproduction_plan` — computes,
/// executes nothing), then — only with `--apply`, the explicit
/// confirmation directive §42 asks for — runs each step's command itself,
/// at whatever privilege this CLI invocation actually has. This is the
/// one place in this codebase where the CLI mutates the developer's
/// machine beyond `%LOCALAPPDATA%\Orbit\`; see ADR-010 for why execution
/// belongs here and not in Core (Core may run elevated for ETW — running
/// an install command there on behalf of an unelevated caller would be a
/// confused deputy).
fn reproduce(path: String, id: String, apply: bool) -> Result<(), String> {
    let steps = match request(RequestBody::SnapshotReproducePlan { path, id })? {
        ResponseBody::SnapshotReproducePlan { steps } => steps,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };

    print_reproduction_steps(&steps);
    if steps.is_empty() {
        return Ok(());
    }

    if !apply {
        println!("\nrun again with --apply to actually run the suggested command(s) above.");
        return Ok(());
    }

    println!();
    for step in &steps {
        let Some(cmd) = &step.command else {
            println!("skipping {}: no command available", step.kind);
            continue;
        };
        run_command(cmd);
    }
    Ok(())
}

/// `orbit snapshot image export <path> <out-file> [--apply]`. Real
/// bit-for-bit guarantee, stronger than `reproduce`'s toolchain-only one:
/// the entire filesystem of the WSL distro `path` lives in, when it does
/// (see `orbit_snapshot`'s image-export module doc for why Docker image
/// capture is a real, deliberately deferred sibling, not built here).
fn image_export(path: String, out_file: String, apply: bool) -> Result<(), String> {
    let (distro, command) = match request(RequestBody::SnapshotImageExportPlan { path, out_file })?
    {
        ResponseBody::SnapshotImageExportPlan { distro, command } => (distro, command),
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };
    let Some(distro) = distro else {
        println!(
            r"this workspace isn't WSL-hosted (root isn't under \\wsl$\<distro>\... or \\wsl.localhost\<distro>\...) — nothing to export."
        );
        return Ok(());
    };
    let Some(cmd) = command else {
        println!("workspace lives in WSL distro '{distro}', but wsl.exe wasn't found on PATH — cannot export.");
        return Ok(());
    };
    println!("workspace lives in WSL distro '{distro}'.");
    println!(
        "suggested: {} (bit-for-bit — full distro filesystem)",
        cmd.join(" ")
    );
    if !apply {
        println!("\nrun again with --apply to actually run this command.");
        return Ok(());
    }
    println!();
    run_command(&cmd);
    Ok(())
}

/// `orbit snapshot image import <in-file> <distro-name> <install-location> [--apply]`.
/// Restores a tar `image export` produced as a brand-new distro — doesn't
/// touch or need an existing workspace, so unlike every other `snapshot`
/// subcommand this one takes no workspace path.
fn image_import(
    in_file: String,
    distro_name: String,
    install_location: String,
    apply: bool,
) -> Result<(), String> {
    let command = match request(RequestBody::SnapshotImageImportPlan {
        in_file,
        distro_name,
        install_location,
    })? {
        ResponseBody::SnapshotImageImportPlan { command } => command,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };
    let Some(cmd) = command else {
        println!("wsl.exe wasn't found on PATH — cannot import.");
        return Ok(());
    };
    println!("suggested: {}", cmd.join(" "));
    if !apply {
        println!("\nrun again with --apply to actually run this command.");
        return Ok(());
    }
    println!();
    run_command(&cmd);
    Ok(())
}

/// Runs one already-planned command and prints the real result. Never a
/// shell (`Command::new` + `args`, not `cmd /C ...`): any user-influenced
/// text in `cmd` (a version, a path) is an argv element, never
/// shell-interpolated text, so there is no injection surface here.
fn run_command(cmd: &[String]) {
    println!("running: {}", cmd.join(" "));
    match std::process::Command::new(&cmd[0]).args(&cmd[1..]).status() {
        Ok(status) if status.success() => println!("  ok"),
        Ok(status) => println!("  failed: {status}"),
        Err(e) => println!("  could not run '{}': {e}", cmd[0]),
    }
}

/// `orbit build <cwd> -- <command> [args...]`. The one place besides
/// `reproduce`/`image` this CLI spawns a process on the developer's
/// behalf, and the *only* one that isn't itself the point (here, the
/// user's own build command is the point — Orbit spawns it, waits for it,
/// and reports on what happened during it). Orbit never chooses this
/// command (see `docs/adr/016-build-intelligence.md`); it only launches
/// exactly what was asked, `Command::new` + `args`, never a shell.
/// `orbit process kill <pid> [--yes]` / `orbit services stop <pid> [--yes]`
/// (post-roadmap; explicitly authorized by the user after being flagged as
/// a real, mutating, safety-relevant capability — ADR-025's own "not built
/// without separate confirmation"). Real safety guards, not cosmetic:
///
/// - **Dry-run by default.** Without `--yes`, this only ever looks up and
///   prints what it *would* kill — the same "plan first" pattern
///   `snapshot reproduce`/`--apply` already established (ADR-010).
/// - **Refuses pid 0 and pid 4 unconditionally** — the System Idle Process
///   and the System process, real well-known Windows pids, never a
///   legitimate target.
/// - **Refuses to kill this CLI's own pid**, and **refuses to kill
///   Core's own pid** (resolved fresh via a real `Status` request, not
///   assumed) — a process-kill tool that can kill the thing reporting its
///   own result, or itself mid-operation, is a real, avoidable footgun.
/// - **Executes `TerminateProcess` from the CLI itself, never through
///   Core** — the same confused-deputy avoidance every other mutating
///   Orbit operation already uses (ADR-010): Core may run elevated (ETW),
///   so a process-kill must run at the *caller's* real privilege, not
///   Core's. `PROCESS_TERMINATE` is the real, minimal access right
///   `TerminateProcess` needs — verified against Microsoft's own "Process
///   Security and Access Rights" reference before writing this, not
///   assumed.
fn process_kill(pid: u32, confirmed: bool) -> Result<(), String> {
    if pid == 0 || pid == 4 {
        return Err(format!("refusing to touch pid {pid} — a well-known Windows system process, never a real target"));
    }
    if pid == std::process::id() {
        return Err("refusing to kill this CLI's own process".to_string());
    }
    if let Ok(ResponseBody::Status { pid: core_pid, .. }) = request(RequestBody::Status) {
        if pid == core_pid {
            return Err(format!(
                "refusing to kill orbit-core.exe itself (pid {core_pid})"
            ));
        }
    }

    // Resolve what this pid actually is before doing anything — real
    // evidence for the confirmation, not a bare number. Best-effort: Core
    // being unreachable shouldn't block killing an unrelated process.
    let target = match request(RequestBody::ProcessList { workspace: None }) {
        Ok(ResponseBody::ProcessList { processes }) => processes.into_iter().find(|p| p.pid == pid),
        _ => None,
    };
    match &target {
        Some(p) => println!("target: pid={} name={} path={}", p.pid, p.name, p.image_path.as_deref().unwrap_or("?")),
        None => println!("target: pid={pid} (not currently visible to this session — may have already exited, or belongs to another user)"),
    }

    if !confirmed {
        println!("dry run only — pass --yes to actually terminate this process");
        return Ok(());
    }

    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|e| format!("cannot open pid {pid}: {e}"))?;
        let result = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        result.map_err(|e| format!("cannot terminate pid {pid}: {e}"))?;
    }
    println!("terminated pid {pid}");
    Ok(())
}

/// `show_timeline`: `false` for `orbit build`/`orbit services launch`
/// (print the aggregate `Explanation`, existing GEN 13/20 behavior,
/// unchanged); `true` for `orbit trace` (post-roadmap, ADR-029) — print
/// the raw chronological event sequence instead. Both come from the exact
/// same `BuildStart`/`BuildReport` round trip and the exact same tracked
/// pid set; this parameter only changes what gets rendered, not what
/// Core does.
fn build(cwd: String, command_args: Vec<String>, show_timeline: bool) -> Result<(), String> {
    let program = &command_args[0];
    let mut child = std::process::Command::new(program)
        .args(&command_args[1..])
        .current_dir(&cwd)
        .spawn()
        .map_err(|e| format!("cannot start '{program}': {e}"))?;
    let root_pid = child.id();

    let tracking = match request(RequestBody::BuildStart { root_pid })? {
        ResponseBody::BuildStarted { tracking } => tracking,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            false
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };
    println!(
        "started '{program}' (pid {root_pid}); process-tree tracking: {}",
        if tracking {
            "active"
        } else {
            "unavailable (not running elevated)"
        }
    );

    // Measured here, not by Core — the CLI's own wall clock around
    // spawn/wait is real span data with no clock-sync question, and needs
    // no elevation at all. The first real build-duration number this
    // project has ever produced (docs/adr/016-build-intelligence.md).
    let start = std::time::Instant::now();
    let status = child
        .wait()
        .map_err(|e| format!("failed waiting for '{program}': {e}"))?;
    let elapsed = start.elapsed();
    println!(
        "finished in {:.2}s — exit status: {status}",
        elapsed.as_secs_f64()
    );

    match request(RequestBody::BuildReport { root_pid })? {
        ResponseBody::BuildReported {
            explanation,
            tracked_pid_count,
            elevated,
            timeline,
        } => {
            println!("tracked {tracked_pid_count} process(es) (elevated={elevated})");
            if show_timeline {
                print_timeline(&timeline);
            } else {
                print_explanation(&explanation);
            }
        }
        ResponseBody::Error { message } => eprintln!("orbit-core error: {message}"),
        other => return Err(format!("unexpected response: {other:?}")),
    }
    Ok(())
}

/// `orbit init <path>` (GEN 20, the capstone): "understand" a workspace in
/// one view — real composition of three requests every one of which
/// already existed (`WorkspaceDiscover` GEN 2, `Environment` GEN 9,
/// `Services` GEN 9), not a new mechanism. Three real IPC round trips
/// (~200µs each, GEN 14/17) rather than one new combined Core-side
/// request: the added Core-side surface a combined request would need
/// isn't worth ~0.5ms saved (ponytail: reuse over rebuild). Each section
/// reuses `print`'s existing formatting verbatim — no output logic
/// duplicated here.
fn init(path: String) -> Result<(), String> {
    println!("=== {path} ===");

    println!("\n-- workspace --");
    match request(RequestBody::WorkspaceDiscover { path: path.clone() })? {
        ResponseBody::Error { message } => eprintln!("  error: {message}"),
        body => print(body),
    }

    println!("\n-- environment --");
    match request(RequestBody::Environment { path: path.clone() })? {
        ResponseBody::Error { message } => eprintln!("  error: {message}"),
        body => print(body),
    }

    println!("\n-- services --");
    match request(RequestBody::Services {
        workspace: Some(path.clone()),
    })? {
        ResponseBody::Error { message } => eprintln!("  error: {message}"),
        body => print(body),
    }

    println!("\nnext: 'orbit validate {path}' to check the environment, 'orbit snapshot create {path}' to capture this state.");
    Ok(())
}

/// `orbit graph <path> [--dot]` (post-roadmap, ADR-031): a real typed
/// node+edge `WorkspaceGraphInfo` from Core — directive §6's Workspace
/// Graph, previously only a flat composition of separate requests (`init`
/// above). No new observation mechanism: Core assembles it from
/// `orbit_workspace::discover`, `orbit_process::snapshot`/`for_workspace`,
/// and `orbit_process::snapshot_connections`, all of which already exist.
fn graph(path: String, dot: bool, json: bool) -> Result<(), String> {
    if dot {
        match request(RequestBody::Graph { path })? {
            ResponseBody::Graph { graph } => {
                print_graph_dot(&graph);
                Ok(())
            }
            ResponseBody::Error { message } => Err(message),
            other => {
                print(other);
                Ok(())
            }
        }
    } else {
        send(RequestBody::Graph { path }, json)
    }
}

fn print_graph(g: &orbit_ipc::WorkspaceGraphInfo) {
    println!("workspace root: {}", g.root);
    if g.nodes.len() <= 1 {
        println!("  (no components, processes, or listening services found)");
        return;
    }
    for edge in &g.edges {
        if edge.from != 0 {
            continue;
        }
        print_graph_node(g, edge.to, edge, 1);
    }
}

fn print_graph_node(
    g: &orbit_ipc::WorkspaceGraphInfo,
    idx: usize,
    via: &orbit_ipc::GraphEdge,
    depth: usize,
) {
    let indent = "  ".repeat(depth);
    let label = match &g.nodes[idx] {
        orbit_ipc::GraphNode::Workspace { root } => format!("workspace {root}"),
        orbit_ipc::GraphNode::Component {
            kind,
            evidence,
            detail,
        } => match detail {
            Some(d) => format!("{kind} ({evidence}, {d})"),
            None => format!("{kind} ({evidence})"),
        },
        orbit_ipc::GraphNode::Process { pid, name } => format!("process {name} (pid {pid})"),
        orbit_ipc::GraphNode::Service {
            pid,
            process_name,
            protocol,
            local_port,
        } => {
            format!("{protocol} :{local_port} (pid {pid}, {process_name})")
        }
    };
    println!("{indent}[{}] {label}", via.kind);
    for edge in &g.edges {
        if edge.from == idx {
            print_graph_node(g, edge.to, edge, depth + 1);
        }
    }
}

fn print_graph_dot(g: &orbit_ipc::WorkspaceGraphInfo) {
    println!("digraph orbit_workspace {{");
    for (i, node) in g.nodes.iter().enumerate() {
        let (label, shape) = match node {
            orbit_ipc::GraphNode::Workspace { root } => (root.clone(), "box"),
            orbit_ipc::GraphNode::Component { kind, evidence, .. } => {
                (format!("{kind}\\n{evidence}"), "ellipse")
            }
            orbit_ipc::GraphNode::Process { pid, name } => {
                (format!("{name}\\npid {pid}"), "diamond")
            }
            orbit_ipc::GraphNode::Service {
                protocol,
                local_port,
                ..
            } => (format!("{protocol} :{local_port}"), "hexagon"),
        };
        println!(
            "  n{i} [label=\"{}\", shape={shape}];",
            label.replace('"', "'")
        );
    }
    for edge in &g.edges {
        println!(
            "  n{} -> n{} [label=\"{}\"];",
            edge.from, edge.to, edge.kind
        );
    }
    println!("}}");
}

/// `orbit validate <path>` (GEN 20): the same `Environment` request `orbit
/// env`/`orbit init` already use, interpreted as a real pass/fail instead
/// of a status listing — no new Core-side logic, this is purely a CLI-side
/// reading of `ToolchainStatusInfo.matches`. Real, scriptable exit code:
/// 0 only when every component with a declared version constraint actually
/// matches what's on `PATH`; 1 on any real mismatch or a declared
/// constraint whose toolchain isn't installed at all. A component with no
/// declared constraint is not a failure — nothing to validate against.
fn validate(path: String) -> Result<(), String> {
    let statuses = match request(RequestBody::Environment { path: path.clone() })? {
        ResponseBody::Environment { statuses, .. } => statuses,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };

    let mut failed = false;
    for s in &statuses {
        let verdict = match (s.declared.as_deref(), s.matches) {
            (None, _) => "skip   (no declared version constraint)".to_string(),
            (Some(_), Some(true)) => "ok".to_string(),
            (Some(d), Some(false)) => {
                failed = true;
                format!(
                    "FAIL   declared {d}, actual {}",
                    s.actual.as_deref().unwrap_or("?")
                )
            }
            (Some(d), None) => {
                failed = true;
                format!("FAIL   declared {d}, not found on PATH")
            }
        };
        println!("  {:<8} {verdict}", s.kind);
    }

    if failed {
        println!("\nvalidation FAILED for {path}");
        std::process::exit(1);
    }
    println!(
        "\nvalidation OK for {path} — {} component(s) checked",
        statuses.len()
    );
    Ok(())
}

/// `orbit doctor [path]` — post-roadmap (`plans/PLAN-doctor.md`, not a new
/// numbered generation). A real health-check report, not a new mechanism:
/// composes existing requests (`Ping`, `Status`, `Environment`, `Services`)
/// plus a real, direct toolchain-presence check (git/docker/wsl via
/// `--version`) — the exact same non-mutating presence probe
/// `orbit-snapshot` already uses for `rustup`/`wsl` (ADR-010), reused a
/// third time, not reinvented. Deliberately does **not** attempt
/// port-conflict detection against a "well-known ports" list or
/// filesystem-scan for "installed but not on PATH" tools — both would be
/// exactly the kind of unverified, ecosystem-specific guessing this
/// project's own history (ADR-010's Docker-image-name case, ADR-016's
/// build-command case) has repeatedly found wrong without a real manifest
/// to source it from. Each check is independent and best-effort: one
/// failing check doesn't stop the rest from running.
fn doctor(path: Option<String>) -> Result<(), String> {
    println!("=== Orbit Doctor ===\n");
    let mut issues = 0usize;

    println!("-- core --");
    match request(RequestBody::Ping) {
        Ok(ResponseBody::Pong { pid, version }) => {
            println!("  OK   orbit-core reachable (pid={pid} v{version})");
            match request(RequestBody::Status) {
                Ok(ResponseBody::Status {
                    etw_process_active,
                    etw_file_active,
                    etw_network_active,
                    ..
                }) => {
                    if etw_process_active || etw_file_active || etw_network_active {
                        println!("  OK   telemetry active (process={etw_process_active} file={etw_file_active} net={etw_network_active})");
                    } else {
                        println!("  INFO telemetry inactive (usually not running elevated; see 'orbit events' for the real reported cause) — process/file/network events unavailable");
                    }
                }
                _ => println!("  WARN could not read Core status"),
            }
        }
        _ => {
            issues += 1;
            println!("  FAIL orbit-core not reachable — start it: orbit-core.exe");
        }
    }

    println!("\n-- toolchain presence --");
    for name in ["git", "docker", "wsl"] {
        let found = std::process::Command::new(name)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        println!("  {:<4} {name}", if found { "OK" } else { "-" });
    }

    if let Some(path) = &path {
        println!("\n-- environment: {path} --");
        match request(RequestBody::Environment { path: path.clone() }) {
            Ok(ResponseBody::Environment { statuses, .. }) => {
                for s in &statuses {
                    let verdict = match (s.declared.as_deref(), s.matches) {
                        (None, _) => "skip".to_string(),
                        (Some(_), Some(true)) => "OK".to_string(),
                        (Some(d), Some(false)) => {
                            issues += 1;
                            format!(
                                "FAIL declared {d}, actual {}",
                                s.actual.as_deref().unwrap_or("?")
                            )
                        }
                        (Some(d), None) => {
                            issues += 1;
                            format!("FAIL declared {d}, not found on PATH")
                        }
                    };
                    println!("  {:<8} {verdict}", s.kind);
                }
            }
            Ok(ResponseBody::Error { message }) => println!("  FAIL {message}"),
            _ => println!("  WARN could not read environment"),
        }

        println!("\n-- services: {path} --");
        match request(RequestBody::Services {
            workspace: Some(path.clone()),
        }) {
            Ok(ResponseBody::Services { services }) => {
                if services.is_empty() {
                    println!("  (nothing listening)");
                } else {
                    for s in &services {
                        println!("  {} {} :{}", s.process_name, s.protocol, s.local_port);
                    }
                }
            }
            _ => println!("  WARN could not read services"),
        }
    }

    println!(
        "\n{}",
        if issues == 0 {
            "no issues found".to_string()
        } else {
            format!("{issues} issue(s) found")
        }
    );
    if issues > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// `orbit process tree [workspace-path]` — real composition over the
/// existing `ProcessList` request, not a new mechanism: `orbit_process`
/// already has a `children_of()` parent/child query (GEN 3) internally,
/// never before surfaced as a real tree view. Built client-side from the
/// same flat pid/ppid list `ps` already prints, same "reuse over rebuild"
/// precedent every prior generation's CLI composition has used.
fn process_tree(workspace: Option<String>) -> Result<(), String> {
    let processes = match request(RequestBody::ProcessList { workspace })? {
        ResponseBody::ProcessList { processes } => processes,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };

    let pids: std::collections::HashSet<u32> = processes.iter().map(|p| p.pid).collect();
    // A root is any process whose parent isn't in this same list — either
    // truly top-level or its parent is outside the current filter/already
    // exited (§36's "parent already exited is not an inconsistency",
    // applied identically here).
    let mut roots: Vec<&orbit_ipc::ProcessInfo> = processes
        .iter()
        .filter(|p| !pids.contains(&p.ppid) || p.ppid == p.pid)
        .collect();
    roots.sort_by_key(|p| p.pid);

    fn print_node(
        p: &orbit_ipc::ProcessInfo,
        all: &[orbit_ipc::ProcessInfo],
        depth: usize,
        seen: &mut std::collections::HashSet<u32>,
    ) {
        if !seen.insert(p.pid) {
            return; // guards against a malformed/self-referential ppid cycle
        }
        println!("{}{} (pid={})", "  ".repeat(depth), p.name, p.pid);
        let mut children: Vec<&orbit_ipc::ProcessInfo> = all
            .iter()
            .filter(|c| c.ppid == p.pid && c.pid != p.pid)
            .collect();
        children.sort_by_key(|c| c.pid);
        for c in children {
            print_node(c, all, depth + 1, seen);
        }
    }

    let mut seen = std::collections::HashSet::new();
    for r in roots {
        print_node(r, &processes, 0, &mut seen);
    }
    Ok(())
}

/// `orbit process inspect <pid>` — real, filters the existing
/// `ProcessList` response to one pid client-side rather than adding a new
/// Core-side single-pid request; the cost is the same `ps` already pays.
fn process_inspect(pid: u32) -> Result<(), String> {
    let processes = match request(RequestBody::ProcessList { workspace: None })? {
        ResponseBody::ProcessList { processes } => processes,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };

    match processes.iter().find(|p| p.pid == pid) {
        Some(p) => {
            println!("pid:         {}", p.pid);
            println!("ppid:        {}", p.ppid);
            println!("name:        {}", p.name);
            println!("threads:     {}", p.thread_count);
            println!(
                "working set: {}",
                p.working_set_bytes
                    .map(|b| format!("{}K", b / 1024))
                    .unwrap_or_else(|| "?".to_string())
            );
            println!(
                "cpu time:    {}",
                p.cpu_time_ms
                    .map(|ms| format!("{ms}ms"))
                    .unwrap_or_else(|| "?".to_string())
            );
            println!("image path:  {}", p.image_path.as_deref().unwrap_or("?"));
            let children: Vec<&orbit_ipc::ProcessInfo> = processes
                .iter()
                .filter(|c| c.ppid == pid && c.pid != pid)
                .collect();
            if children.is_empty() {
                println!("children:    (none)");
            } else {
                println!(
                    "children:    {}",
                    children
                        .iter()
                        .map(|c| format!("{} (pid={})", c.name, c.pid))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            Ok(())
        }
        None => {
            eprintln!("no process with pid {pid} is currently visible to this session");
            std::process::exit(1);
        }
    }
}

/// `orbit memory [limit] [workspace-path]` — real, sorts the existing
/// `ProcessList` response by `working_set_bytes` descending client-side.
/// No new mechanism: `orbit_process::enrich()` (GEN 3) has always captured
/// working-set size, never before surfaced sorted/ranked.
fn memory_top(workspace: Option<String>, n: usize) -> Result<(), String> {
    let mut processes = match request(RequestBody::ProcessList { workspace })? {
        ResponseBody::ProcessList { processes } => processes,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };
    processes.sort_by_key(|p| std::cmp::Reverse(p.working_set_bytes.unwrap_or(0)));

    println!("{:<10} {:<8} {:<24} PATH", "WORKING SET", "PID", "NAME");
    for p in processes.into_iter().take(n) {
        let rss = p
            .working_set_bytes
            .map(|b| format!("{}K", b / 1024))
            .unwrap_or_else(|| "?".to_string());
        println!(
            "{:<10} {:<8} {:<24} {}",
            rss,
            p.pid,
            p.name,
            p.image_path.as_deref().unwrap_or("?")
        );
    }
    Ok(())
}

/// `orbit cpu [limit] [workspace-path]` — real, sorts the existing
/// `ProcessList` response by `cpu_time_ms` descending client-side. Real,
/// new *data*, not a new mechanism at the CLI layer: `orbit_process`
/// (post-roadmap, ADR-025's continuation) now captures accumulated
/// kernel+user CPU time for every process it can open, via the same
/// `GetProcessTimes` call `self_cpu_time_ms` already used for Core's own
/// process — verified against Microsoft's own docs that
/// `PROCESS_QUERY_LIMITED_INFORMATION` (the access right `enrich()`
/// already opens every handle with) is sufficient, not assumed.
/// **Real, honest limitation**: this is *accumulated* time since process
/// start, not a live "% CPU right now" rate — a rate needs two readings
/// and a wall-clock delta (the same bracket pattern GEN 14's own CPU
/// overhead measurement used), not attempted here.
fn cpu_top(workspace: Option<String>, n: usize) -> Result<(), String> {
    let mut processes = match request(RequestBody::ProcessList { workspace })? {
        ResponseBody::ProcessList { processes } => processes,
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };
    processes.sort_by_key(|p| std::cmp::Reverse(p.cpu_time_ms.unwrap_or(0)));

    println!("{:<12} {:<8} {:<24} PATH", "CPU TIME", "PID", "NAME");
    for p in processes.into_iter().take(n) {
        let cpu = p
            .cpu_time_ms
            .map(|ms| format!("{ms}ms"))
            .unwrap_or_else(|| "?".to_string());
        println!(
            "{:<12} {:<8} {:<24} {}",
            cpu,
            p.pid,
            p.name,
            p.image_path.as_deref().unwrap_or("?")
        );
    }
    Ok(())
}

/// `orbit fs hotspots [workspace-path] [event-limit]` — real aggregation
/// over the existing `Events` request (GEN 4/6), the same "aggregate what
/// already exists, no new telemetry" precedent GEN 12's diagnostics engine
/// established. Filesystem events only exist when Core's file ETW trace is
/// active (elevated, GEN 6) — an empty result unelevated is expected, not
/// a bug, same as every other elevated-only feature in this codebase.
/// **Real, honest limitation**: the path is extracted as the last
/// whitespace-separated token of the event's freeform `detail` text (no
/// structured path field exists on the wire yet) — a real, working
/// approximation, but wrong for a path containing a space. Named here, not
/// hidden.
fn fs_hotspots(workspace: Option<String>, limit: usize) -> Result<(), String> {
    let events = match request(RequestBody::Events { limit, workspace })? {
        ResponseBody::Events { events, stats } => {
            if stats.dropped > 0 {
                println!("(warning: {} event(s) dropped from the buffer before this query — counts below are a lower bound)", stats.dropped);
            }
            events
        }
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };

    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for e in &events {
        // Only the three real file-activity events carry a path in
        // `detail` — NOT `etw.file_started_tracing`/`etw.file_unavailable`
        // (startup diagnostics, no path). A real bug caught by running
        // this against a live Core (workflow discipline): a loose
        // `starts_with("etw.file")` prefix matched `etw.file_unavailable`
        // too, and its error text got counted as a "path."
        if !matches!(
            e.operation.as_str(),
            "etw.file_created" | "etw.file_deleted" | "etw.file_other"
        ) {
            continue;
        }
        // Real bug caught running the actual binary against this dev
        // machine (workflow discipline): `detail` is `"pid={pid} {path}"`,
        // and Windows paths routinely contain spaces ("C:\Program Files\...").
        // `split_whitespace().last()` silently truncated those to their
        // trailing fragment ("Files\BraveSoftware\..."). Split on the
        // *first* space only — pid is never renumbered mid-string, so
        // everything after it is the real path, spaces and all.
        if let Some(path) = e
            .detail
            .as_deref()
            .and_then(|d| d.split_once(' ').map(|(_, rest)| rest))
        {
            *counts.entry(path.to_string()).or_insert(0) += 1;
        }
    }

    if counts.is_empty() {
        println!("no filesystem events in the current buffer (needs an elevated Core — see 'orbit status')");
        return Ok(());
    }

    let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
    ranked.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    println!("{:<8} PATH", "COUNT");
    for (path, count) in ranked.into_iter().take(20) {
        println!("{count:<8} {path}");
    }
    Ok(())
}

/// `orbit net bandwidth [workspace-path] [event-limit]` — real aggregation
/// over the existing `Events` request, same precedent as `fs_hotspots`.
/// Real, previously-untapped data (post-roadmap): `etw.net_data_sent`/
/// `etw.net_data_received` events were already flowing through Core's
/// existing network trace (GEN 7) — the trace's own keyword subscription
/// always included them, they were just discarded before this addition
/// (see `orbit_etw::NetworkEventKind::TcpDataSent`'s doc comment). Sums
/// bytes per pid over whatever's currently in the bounded event buffer —
/// a real, bounded window, not a cumulative "total since connection
/// start" the way a dedicated bandwidth monitor might present it, same
/// honest framing `fs_hotspots` already uses for its own window.
fn net_bandwidth(workspace: Option<String>, limit: usize) -> Result<(), String> {
    let events = match request(RequestBody::Events { limit, workspace })? {
        ResponseBody::Events { events, stats } => {
            if stats.dropped > 0 {
                println!("(warning: {} event(s) dropped from the buffer before this query — counts below are a lower bound)", stats.dropped);
            }
            events
        }
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
        other => return Err(format!("unexpected response: {other:?}")),
    };

    #[derive(Default)]
    struct Totals {
        sent: u64,
        received: u64,
    }
    let mut by_pid: std::collections::HashMap<u32, Totals> = std::collections::HashMap::new();

    for e in &events {
        let sent = e.operation == "etw.net_data_sent";
        let received = e.operation == "etw.net_data_received";
        if !sent && !received {
            continue;
        }
        let Some(pid) = e.pid else { continue };
        let bytes: u64 = e
            .detail
            .as_deref()
            .and_then(|d| {
                d.split_whitespace()
                    .find_map(|tok| tok.strip_prefix("bytes="))
            })
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let entry = by_pid.entry(pid).or_default();
        if sent {
            entry.sent += bytes;
        } else {
            entry.received += bytes;
        }
    }

    if by_pid.is_empty() {
        println!("no network data-transfer events in the current buffer (needs an elevated Core — see 'orbit status')");
        return Ok(());
    }

    let mut ranked: Vec<(u32, Totals)> = by_pid.into_iter().collect();
    ranked.sort_by_key(|(_, t)| std::cmp::Reverse(t.sent + t.received));
    println!("{:<8} {:>12} {:>12}", "PID", "SENT (B)", "RECV (B)");
    for (pid, t) in ranked {
        println!("{:<8} {:>12} {:>12}", pid, t.sent, t.received);
    }
    Ok(())
}

fn print(body: ResponseBody) {
    match body {
        ResponseBody::Pong { pid, version } => {
            println!("pong from orbit-core (pid {pid}, v{version})")
        }
        ResponseBody::WorkspaceId { id, root } => {
            println!("workspace id: {id}\n         root: {root}")
        }
        ResponseBody::Status {
            pid,
            uptime_secs,
            version,
            etw_process_active,
            etw_file_active,
            etw_network_active,
            cpu_time_ms,
        } => {
            // Not always "not running elevated" — a stale ETW session left
            // behind by a force-killed prior Core can also cause this
            // (orbit-etw now self-heals that one case automatically; see
            // its `is_already_exist` comment). If it's still inactive after
            // that, "orbit events" carries the real reported cause.
            let fmt = |active: bool| {
                if active {
                    "active"
                } else {
                    "unavailable (see 'orbit events' for the real cause)"
                }
            };
            let cpu = cpu_time_ms
                .map(|ms| format!("{ms}ms"))
                .unwrap_or_else(|| "?".to_string());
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
            println!(
                "{:<8} {:<8} {:<7} {:<24} {:>10}  PATH",
                "PID", "PPID", "THREADS", "NAME", "RSS"
            );
            for p in processes {
                let rss = p
                    .working_set_bytes
                    .map(|b| format!("{}K", b / 1024))
                    .unwrap_or_else(|| "?".to_string());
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
            println!(
                "{:<5} {:<8} {:<21} {:<21} {:<12}  ",
                "PROTO", "PID", "LOCAL", "REMOTE", "STATE"
            );
            for c in connections {
                let local = format!("{}:{}", c.local_addr, c.local_port);
                let remote = match (c.remote_addr, c.remote_port) {
                    (Some(a), Some(p)) => format!("{a}:{p}"),
                    _ => "-".to_string(),
                };
                println!(
                    "{:<5} {:<8} {:<21} {:<21} {:<12}",
                    c.protocol,
                    c.pid,
                    local,
                    remote,
                    c.state.as_deref().unwrap_or("-")
                );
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
                let pm = s
                    .package_manager
                    .map(|pm| format!(" pm={pm}"))
                    .unwrap_or_default();
                println!(
                    "  {:<8} declared={:<12} actual={:<40} {}{}",
                    s.kind, declared, actual, verdict, pm
                );
            }
        }
        ResponseBody::Services { services } => {
            println!("{:<8} {:<24} {:<5} LISTENING ON", "PID", "PROCESS", "PROTO");
            for s in services {
                println!(
                    "{:<8} {:<24} {:<5} {}:{}",
                    s.pid, s.process_name, s.protocol, s.local_addr, s.local_port
                );
            }
        }
        ResponseBody::SnapshotCreated { snapshot, path } => {
            println!("snapshot {} saved to {path}", snapshot.id);
            print_snapshot(&snapshot);
        }
        ResponseBody::SnapshotList { ids } => {
            if ids.is_empty() {
                println!("(no snapshots yet)");
            }
            for id in ids {
                println!("  {id}");
            }
        }
        ResponseBody::SnapshotShown { snapshot } => print_snapshot(&snapshot),
        ResponseBody::SnapshotReproducePlan { steps } => print_reproduction_steps(&steps),
        ResponseBody::SnapshotImageExportPlan { distro, command } => {
            println!(
                "distro: {}",
                distro.as_deref().unwrap_or("(not WSL-hosted)")
            );
            println!(
                "command: {}",
                command
                    .map(|c| c.join(" "))
                    .unwrap_or_else(|| "(none available)".to_string())
            );
        }
        ResponseBody::SnapshotImageImportPlan { command } => {
            println!(
                "command: {}",
                command
                    .map(|c| c.join(" "))
                    .unwrap_or_else(|| "(none available)".to_string())
            );
        }
        ResponseBody::SnapshotDiffed { diff } => print_diff(&diff),
        ResponseBody::SnapshotHistory { entries } => {
            if entries.is_empty() {
                println!("(fewer than two snapshots saved — nothing to compare yet)");
            }
            for e in entries {
                println!("{} -> {}", e.from_id, e.to_id);
                print_diff(&e.diff);
            }
        }
        ResponseBody::Diagnosis { explanation } => print_explanation(&explanation),
        ResponseBody::BuildStarted { tracking } => println!("tracking: {tracking}"),
        ResponseBody::BuildReported {
            explanation,
            tracked_pid_count,
            elevated,
            ..
        } => {
            println!("tracked {tracked_pid_count} process(es) (elevated={elevated})");
            print_explanation(&explanation);
        }
        ResponseBody::Events { events, stats } => {
            println!(
                "events: received={} dropped={} buffered={}/{}",
                stats.received, stats.dropped, stats.buffered, stats.capacity
            );
            if stats.dropped > 0 {
                println!("  warning: {} event(s) evicted before being read (buffer too small, or drained too rarely)", stats.dropped);
            }
            for e in events {
                let ws = e.workspace.as_deref().unwrap_or("-");
                let pid = e
                    .pid
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "-".to_string());
                let detail = e.detail.as_deref().unwrap_or("");
                println!(
                    "  [{:>5}] {:<24} pid={:<8} ws={:<20} {}",
                    e.id, e.operation, pid, ws, detail
                );
            }
        }
        ResponseBody::Graph { graph } => print_graph(&graph),
        ResponseBody::Error { message } => {
            eprintln!("orbit-core error: {message}");
            std::process::exit(1);
        }
    }
}

fn print_reproduction_steps(steps: &[orbit_ipc::ReproductionStepInfo]) {
    if steps.is_empty() {
        println!("already matches the snapshot — nothing to reproduce.");
        return;
    }
    for step in steps {
        println!(
            "{}: snapshot had {}, you have {}",
            step.kind,
            step.snapshot_version.as_deref().unwrap_or("-"),
            step.current_version.as_deref().unwrap_or("-")
        );
        match &step.command {
            Some(cmd) if step.exact => println!(
                "  suggested: {} (bit-for-bit — pinned exact release)",
                cmd.join(" ")
            ),
            Some(cmd) => println!("  suggested: {}", cmd.join(" ")),
            None => {
                println!("  (no known safe command for this ecosystem yet — reproduce manually)")
            }
        }
    }
}

fn print_explanation(e: &orbit_ipc::ExplanationInfo) {
    println!(
        "diagnosis for workspace: {}",
        e.workspace
            .as_deref()
            .unwrap_or("(unfiltered — every process)")
    );
    println!("total events: {}", e.total_events);
    if let (Some(start), Some(end)) = (e.window_start_ms, e.window_end_ms) {
        println!("window: {start}ms .. {end}ms (unix epoch)");
    }
    if !e.by_category.is_empty() {
        println!("by category:");
        for (cat, count) in &e.by_category {
            println!("  {cat:<10} {count}");
        }
    }
    if !e.by_pid.is_empty() {
        println!("by process:");
        for p in &e.by_pid {
            let name = p.process_name.as_deref().unwrap_or("?");
            let cats = p
                .by_category
                .iter()
                .map(|(c, n)| format!("{c}={n}"))
                .collect::<Vec<_>>()
                .join(", ");
            println!(
                "  pid={:<8} {:<20} {:>5} events ({cats})",
                p.pid, name, p.event_count
            );
        }
    }
    if e.anomalies.is_empty() {
        println!("anomalies: none");
    } else {
        println!("anomalies:");
        for a in &e.anomalies {
            println!("  - {a}");
        }
    }
}

/// `orbit trace`'s own view of `BuildReported.timeline` (post-roadmap,
/// ADR-029) — the raw, chronological sequence, no aggregation. Real,
/// honest labeling: this is *observed correlation* (same tracked pid set
/// `build`/`services launch` already use), never a causal claim between
/// rows (directive §16/§17).
fn print_timeline(events: &[orbit_ipc::EventInfo]) {
    if events.is_empty() {
        println!("(no events recorded for this window)");
        return;
    }
    let t0 = events[0].timestamp_ms;
    println!("{:<8} {:<8} {:<24} DETAIL", "T+MS", "PID", "OPERATION");
    for e in events {
        let pid = e
            .pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{:<8} {:<8} {:<24} {}",
            e.timestamp_ms.saturating_sub(t0),
            pid,
            e.operation,
            e.detail.as_deref().unwrap_or("")
        );
    }
}

fn print_snapshot(s: &orbit_ipc::SnapshotInfo) {
    println!("  root:   {}", s.workspace_root);
    println!("  branch: {}", s.git_branch.as_deref().unwrap_or("-"));
    println!("  commit: {}", s.git_commit.as_deref().unwrap_or("-"));
    for c in &s.components {
        let pm = c
            .package_manager
            .as_deref()
            .map(|pm| format!(" pm={pm}"))
            .unwrap_or_default();
        println!(
            "  {:<8} declared={:<12} actual={:<40}{}",
            c.kind,
            c.declared_version.as_deref().unwrap_or("-"),
            c.actual_version.as_deref().unwrap_or("-"),
            pm
        );
    }
    for p in &s.processes {
        println!("  process pid={:<8} {}", p.pid, p.name);
    }
    for sv in &s.services {
        println!(
            "  service {} {} :{}",
            sv.process_name, sv.protocol, sv.local_port
        );
    }
    for (name, hash) in &s.lockfiles {
        println!("  lockfile {name} {hash}");
    }
}

/// `orbit terminal install` (GEN 19, directive §32's "Terminal integration").
/// Writes a real Windows Terminal *dynamic profile fragment* — Microsoft's
/// own documented extension mechanism (not assumed: verified against
/// Microsoft Learn's "JSON Fragment Extensions" page before writing this).
/// A fragment is auto-detected from a well-known folder; no `settings.json`
/// editing, no admin rights, nothing to uninstall beyond deleting the file.
/// Per-user install path (`%LOCALAPPDATA%\Microsoft\Windows Terminal\
/// Fragments\Orbit\profile.json`) — the "installed from the web" case
/// Microsoft's docs describe, since Orbit isn't Store-packaged.
fn terminal_install() -> Result<(), String> {
    let local_app_data =
        std::env::var("LOCALAPPDATA").map_err(|_| "LOCALAPPDATA is not set".to_string())?;
    let dir = std::path::Path::new(&local_app_data)
        .join("Microsoft")
        .join("Windows Terminal")
        .join("Fragments")
        .join("Orbit");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;

    // A profile that opens a normal shell but shows Orbit's live status the
    // instant the tab opens — real, useful on its own, not just decorative
    // branding. No `icon` field: no bundled icon file to point at yet
    // (Microsoft's docs support one via a file alongside this fragment,
    // real future addition, not guessed at here).
    let fragment = serde_json::json!({
        "profiles": [
            {
                "name": "Orbit",
                "commandline": "cmd.exe /K orbit status",
            }
        ]
    });
    let path = dir.join("profile.json");
    let json = serde_json::to_string_pretty(&fragment).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| format!("cannot write '{}': {e}", path.display()))?;

    println!("wrote {}", path.display());
    println!("Windows Terminal picks up fragment files automatically — open a new tab's dropdown and look for \"Orbit\".");
    Ok(())
}

fn print_diff(diff: &orbit_ipc::SnapshotDiffInfo) {
    fn print_change(label: &str, change: &Option<(Option<String>, Option<String>)>) {
        match change {
            Some((before, after)) => println!(
                "  {label}: {} -> {}",
                before.as_deref().unwrap_or("-"),
                after.as_deref().unwrap_or("-")
            ),
            None => println!("  {label}: unchanged"),
        }
    }
    fn print_list(label: &str, items: &[String]) {
        if !items.is_empty() {
            println!("  {label}: {}", items.join(", "));
        }
    }
    print_change("branch", &diff.git_branch);
    print_change("commit", &diff.git_commit);
    print_list("components added", &diff.components_added);
    print_list("components removed", &diff.components_removed);
    print_list("processes added", &diff.processes_added);
    print_list("processes removed", &diff.processes_removed);
    print_list("services added", &diff.services_added);
    print_list("services removed", &diff.services_removed);
    print_list("dependencies changed", &diff.dependencies_changed);
}
