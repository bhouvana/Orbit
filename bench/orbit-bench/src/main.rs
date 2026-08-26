//! Orbit's benchmark laboratory (directive §26/§27, GEN 14): real,
//! repeated-trial measurements of Orbit's own subsystems, not a single ad
//! hoc reading. Every prior generation's overhead numbers (ADR-007's
//! 0.73% CPU, ADR-008's one 26-second bracket) were honest for what they
//! were — real, but explicitly single-trial, and explicitly deferred to
//! "GEN 14's job" whenever cited. This is that job: run things N times,
//! report real min/mean/p50/p95/max, per directive §26's own methodology
//! ("Hypothesis → Baseline → Implementation → Controlled benchmark →
//! Measurement → Interpretation").
//!
//! Every benchmark here is unelevated-capable by design — none of them
//! depend on an ETW trace being active. Directive §27's "Orbit disabled
//! vs. observation-only vs. full telemetry" framing is only half answered
//! by this generation (the "disabled"/baseline half); the elevated
//! comparison is real, deliberately deferred future work (see
//! `docs/research/gen14-performance-lab.md`), not silently skipped.
//!
//! Hand-rolled, not a benchmarking framework (`criterion` et al.) —
//! several of these (spawning a real `orbit-core.exe`, a real IPC round
//! trip) aren't the CPU-bound micro-benchmark shape those frameworks are
//! built for; stdlib `Instant` + real repeated trials is the right-sized
//! tool (workflow step 7).

use interprocess::local_socket::{traits::Stream as _, GenericNamespaced, Stream, ToNsName};
use orbit_ipc::{read_message, write_message, Request, RequestBody, Response, ResponseBody};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug)]
struct Stats {
    n: usize,
    min: Duration,
    mean: Duration,
    p50: Duration,
    p95: Duration,
    max: Duration,
}

/// Real min/mean/p50/p95/max over real samples — computed by hand
/// (workflow step 7: no new dependency for something this small).
fn stats(mut samples: Vec<Duration>) -> Stats {
    samples.sort();
    let n = samples.len();
    let sum: Duration = samples.iter().sum();
    let mean = sum / n as u32;
    let p50 = samples[n / 2];
    let p95_idx = (((n as f64) * 0.95) as usize).min(n - 1);
    Stats {
        n,
        min: samples[0],
        mean,
        p50,
        p95: samples[p95_idx],
        max: samples[n - 1],
    }
}

fn us(d: Duration) -> String {
    format!("{}us", d.as_micros())
}

fn print_stats(label: &str, s: &Stats) {
    println!(
        "{label:<38} n={:<5} min={:>9} p50={:>9} mean={:>9} p95={:>9} max={:>9}",
        s.n,
        us(s.min),
        us(s.p50),
        us(s.mean),
        us(s.p95),
        us(s.max)
    );
}

fn orbit_core_exe_path() -> PathBuf {
    let mut p = std::env::current_exe().expect("this binary's own path must be readable");
    p.pop();
    p.push("orbit-core.exe");
    p
}

fn kill_core() {
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "orbit-core.exe"])
        .output();
}

fn ping_once() -> std::io::Result<()> {
    let name = orbit_ipc::PIPE_NAME
        .to_string()
        .to_ns_name::<GenericNamespaced>()?;
    let mut conn = Stream::connect(name)?;
    write_message(&mut conn, &Request::new(RequestBody::Ping))?;
    let mut reader = BufReader::new(conn);
    read_message::<_, Response>(&mut reader)?.ok_or_else(|| {
        std::io::Error::other("orbit-core closed the connection without responding")
    })?;
    Ok(())
}

fn status_cpu_time_ms() -> Option<u64> {
    let name = orbit_ipc::PIPE_NAME
        .to_string()
        .to_ns_name::<GenericNamespaced>()
        .ok()?;
    let mut conn = Stream::connect(name).ok()?;
    write_message(&mut conn, &Request::new(RequestBody::Status)).ok()?;
    let mut reader = BufReader::new(conn);
    let resp: Response = read_message(&mut reader).ok()??;
    match resp.body {
        ResponseBody::Status { cpu_time_ms, .. } => cpu_time_ms,
        _ => None,
    }
}

/// Poll `ping_once` until it succeeds or `timeout` passes. Real waiting, no
/// arbitrary fixed sleep — the actual signal a caller needs ("is Core
/// ready to serve") not a guessed delay.
fn wait_for_ready(timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if ping_once().is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

// --- In-process benchmarks (no Core, no IPC) ---

fn bench_event_bus(n: usize) -> Stats {
    let bus = orbit_events::EventBus::new(n + 10);
    let samples = (0..n)
        .map(|i| {
            let start = Instant::now();
            bus.emit("bench.emit", None, None, Some(format!("i={i}")));
            start.elapsed()
        })
        .collect();
    stats(samples)
}

fn bench_workspace_discover(root: &Path, n: usize) -> Stats {
    let samples = (0..n)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_workspace::discover(root);
            start.elapsed()
        })
        .collect();
    stats(samples)
}

fn bench_process_snapshot(n: usize) -> Stats {
    let samples = (0..n)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_process::snapshot();
            start.elapsed()
        })
        .collect();
    stats(samples)
}

fn bench_connection_snapshot(n: usize) -> Stats {
    let samples = (0..n)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_process::snapshot_connections();
            start.elapsed()
        })
        .collect();
    stats(samples)
}

fn bench_snapshot_create(root: &Path, n: usize) -> Stats {
    let samples = (0..n)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_snapshot::create(root);
            start.elapsed()
        })
        .collect();
    stats(samples)
}

fn bench_snapshot_diff(root: &Path, n: usize) -> Option<Stats> {
    let a = orbit_snapshot::create(root).ok()?;
    let b = orbit_snapshot::create(root).ok()?;
    let samples = (0..n)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_snapshot::diff(&a, &b);
            start.elapsed()
        })
        .collect();
    Some(stats(samples))
}

// --- Real-process / real-IPC benchmarks ---

fn bench_core_startup(n: usize) -> Stats {
    let exe = orbit_core_exe_path();
    let mut samples = Vec::with_capacity(n);
    for _ in 0..n {
        kill_core();
        std::thread::sleep(Duration::from_millis(300)); // let the named pipe actually free up
        let start = Instant::now();
        let mut child = std::process::Command::new(&exe)
            .spawn()
            .expect("spawn orbit-core.exe — build the workspace first");
        let ready = wait_for_ready(Duration::from_secs(10));
        let elapsed = start.elapsed();
        assert!(ready, "orbit-core.exe did not respond to Ping within 10s");
        samples.push(elapsed);
        let _ = child.kill();
        let _ = child.wait();
    }
    stats(samples)
}

fn bench_ipc_ping(n: usize) -> Stats {
    let samples = (0..n)
        .map(|_| {
            let start = Instant::now();
            let _ = ping_once();
            start.elapsed()
        })
        .collect();
    stats(samples)
}

/// Real bracket: Core's own `self_cpu_time_ms` (ADR-007's instrument)
/// before and after a controlled real IPC load window — the first time
/// this codebase has used it as a genuine bracket instead of a single
/// before/after reading.
fn bench_core_cpu_overhead(n_pings: usize) -> Option<(u64, u64, Duration)> {
    let before = status_cpu_time_ms()?;
    let start = Instant::now();
    for _ in 0..n_pings {
        let _ = ping_once();
    }
    let elapsed = start.elapsed();
    let after = status_cpu_time_ms()?;
    Some((before, after, elapsed))
}

// --- GEN 18: Large-Scale Workspace Graph ---

/// `workspace.discover` under the case that actually stresses its
/// non-recursive design (its own doc comment, GEN 2): thousands of
/// *top-level* entries in one directory, not files nested in subdirectories
/// (which `discover()` never even looks at).
fn bench_workspace_discover_wide(n_files: usize, trials: usize) -> (Duration, Stats) {
    let dir = std::env::temp_dir().join(format!("orbit-gen18-wide-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create a real temp directory");

    let setup_start = Instant::now();
    for i in 0..n_files {
        std::fs::write(dir.join(format!("file{i}.txt")), b"x")
            .expect("write a real top-level file");
    }
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n")
        .expect("write a real marker file");
    let setup_elapsed = setup_start.elapsed();

    let samples = (0..trials)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_workspace::discover(&dir);
            start.elapsed()
        })
        .collect();

    let _ = std::fs::remove_dir_all(&dir);
    (setup_elapsed, stats(samples))
}

/// `process.snapshot` while a real batch of additional processes is alive
/// and visible — this machine's own real background-process count (GEN 14:
/// 150+) plus a real, bounded, self-cleaning-up addition, not a simulated
/// count. Returns the real visible process count alongside the latency
/// stats, so the number being measured against is itself real evidence.
fn bench_process_snapshot_under_real_churn(extra: usize, trials: usize) -> (Stats, usize) {
    let mut children: Vec<std::process::Child> = Vec::with_capacity(extra);
    for _ in 0..extra {
        if let Ok(child) = std::process::Command::new("cmd")
            .args(["/C", "timeout", "/t", "10", "/nobreak"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            children.push(child);
        }
    }
    let visible = orbit_process::snapshot()
        .map(|g| g.processes.len())
        .unwrap_or(0);

    let samples = (0..trials)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_process::snapshot();
            start.elapsed()
        })
        .collect();

    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
    (stats(samples), visible)
}

/// Post-roadmap (ADR-030): the real follow-up GEN 18's own ADR-021 named —
/// `bench_process_snapshot_under_real_churn` above conflates two real
/// variables (elevated process *count* and active spawn *churn*) because
/// it measures immediately after spawning, while all 200 extra processes
/// are still starting up. This variant spawns the exact same real batch,
/// then waits for a real settle window before measuring anything — the
/// same processes, the same elevated count, but genuinely quiescent
/// (already running, not actively being created) during every trial.
/// Comparing this benchmark's numbers against the churn one directly
/// answers GEN 18's open question: is the tail-latency blowup from count,
/// or from churn?
fn bench_process_snapshot_quiescent(extra: usize, trials: usize) -> (Stats, usize) {
    let mut children: Vec<std::process::Child> = Vec::with_capacity(extra);
    for _ in 0..extra {
        if let Ok(child) = std::process::Command::new("cmd")
            .args(["/C", "timeout", "/t", "15", "/nobreak"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            children.push(child);
        }
    }
    // Real settle time — let every spawn actually finish starting up
    // before any measurement begins, isolating count from churn.
    std::thread::sleep(Duration::from_secs(2));

    let visible = orbit_process::snapshot()
        .map(|g| g.processes.len())
        .unwrap_or(0);
    let samples = (0..trials)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_process::snapshot();
            start.elapsed()
        })
        .collect();

    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
    (stats(samples), visible)
}

/// `process.snapshot_connections` (IP Helper) against a real large service
/// graph — real bound TCP listeners, not a simulated connection table.
/// Returns the real listener count actually achieved alongside the stats.
fn bench_connections_at_scale(n_listeners: usize, trials: usize) -> (Stats, usize) {
    let mut listeners = Vec::with_capacity(n_listeners);
    for _ in 0..n_listeners {
        if let Ok(l) = std::net::TcpListener::bind("127.0.0.1:0") {
            listeners.push(l);
        }
    }
    let count = listeners.len();

    let samples = (0..trials)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_process::snapshot_connections();
            start.elapsed()
        })
        .collect();

    drop(listeners);
    (stats(samples), count)
}

/// `orbit_snapshot::list_for_workspace`/`history` against a real, large
/// saved-snapshot corpus. Built via `save()` directly, not `create()` —
/// `create()`'s own cost (real `rustc --version` spawn, real process
/// snapshot) is already GEN 14's measurement; this generation's real target
/// is the listing/history-walking code path at a real large file count, not
/// re-measuring creation N times over.
fn bench_snapshot_persistence_at_scale(n: usize) -> (Duration, Stats, Stats) {
    let dir = std::env::temp_dir().join(format!("orbit-gen18-scale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create a real temp directory");
    let storage = dir.join("storage");

    let setup_start = Instant::now();
    for i in 0..n {
        let snapshot = orbit_snapshot::Snapshot {
            id: format!("{i:010}"),
            taken_at_unix: i as u64,
            workspace_root: dir.display().to_string(),
            git_branch: Some("main".to_string()),
            git_commit: Some(format!("commit{i}")),
            components: vec![],
            processes: vec![],
            services: vec![],
            lockfiles: vec![],
        };
        orbit_snapshot::save(&snapshot, &storage).expect("save a real snapshot file");
    }
    let setup_elapsed = setup_start.elapsed();

    let list_samples = (0..20)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_snapshot::list_for_workspace(&storage);
            start.elapsed()
        })
        .collect();

    let history_samples = (0..5)
        .map(|_| {
            let start = Instant::now();
            let _ = orbit_snapshot::history(&storage);
            start.elapsed()
        })
        .collect();

    let _ = std::fs::remove_dir_all(&dir);
    (setup_elapsed, stats(list_samples), stats(history_samples))
}

fn main() {
    println!(
        "Orbit Performance Lab (GEN 14) — real, repeated-trial measurements on this machine\n"
    );

    println!("=== In-process (no Core, no IPC) ===");
    print_stats("event_bus.emit (n=2000)", &bench_event_bus(2000));

    let repo_root = std::env::current_dir().expect("readable current directory");
    print_stats(
        "workspace.discover (this repo)",
        &bench_workspace_discover(&repo_root, 30),
    );
    print_stats("process.snapshot (Toolhelp)", &bench_process_snapshot(20));
    print_stats(
        "process.snapshot_connections (IP Helper)",
        &bench_connection_snapshot(20),
    );
    print_stats(
        "snapshot.create (this repo)",
        &bench_snapshot_create(&repo_root, 10),
    );
    if let Some(s) = bench_snapshot_diff(&repo_root, 50) {
        print_stats("snapshot.diff", &s);
    }

    println!("\n=== Core startup (real orbit-core.exe spawn -> first successful ping, n=5) ===");
    print_stats("core.startup", &bench_core_startup(5));

    println!("\n=== IPC round trip (real named-pipe Ping, Core already running, n=200) ===");
    let exe = orbit_core_exe_path();
    let mut core = std::process::Command::new(&exe)
        .spawn()
        .expect("spawn orbit-core.exe for the IPC benchmarks");
    if !wait_for_ready(Duration::from_secs(10)) {
        panic!("orbit-core.exe did not become ready");
    }
    print_stats("ipc.ping", &bench_ipc_ping(200));

    println!(
        "\n=== Core steady-state CPU overhead (real self_cpu_time_ms bracket, n=500 pings) ==="
    );
    match bench_core_cpu_overhead(500) {
        Some((before, after, elapsed)) => {
            let delta = after.saturating_sub(before);
            println!(
                "cpu_time_ms: before={before}ms after={after}ms delta={delta}ms over {:.3}s wall clock ({:.2}% average CPU during the window)",
                elapsed.as_secs_f64(),
                (delta as f64 / elapsed.as_secs_f64().max(0.001)) / 10.0
            );
        }
        None => println!(
            "could not read cpu_time_ms (unexpected — Status should always answer this unelevated)"
        ),
    }

    let _ = core.kill();
    let _ = core.wait();

    println!("\n=== Large-scale (GEN 18) ===");
    let (setup, s) = bench_workspace_discover_wide(5000, 10);
    println!(
        "discover.wide setup: {} real top-level files in {:.3}s",
        5000,
        setup.as_secs_f64()
    );
    print_stats("workspace.discover (5000 top-level entries)", &s);

    let (s, visible) = bench_process_snapshot_under_real_churn(200, 10);
    println!("process.snapshot under churn: {visible} real processes visible during the run");
    print_stats(
        "process.snapshot (+200 real processes, actively spawning)",
        &s,
    );

    let (s, visible) = bench_process_snapshot_quiescent(200, 10);
    println!("process.snapshot quiescent: {visible} real processes visible during the run (post-roadmap, ADR-030 -- isolates count from churn)");
    print_stats(
        "process.snapshot (+200 real processes, settled/quiescent)",
        &s,
    );

    let (s, count) = bench_connections_at_scale(500, 10);
    println!("connections.scale: {count} real TCP listeners bound");
    print_stats("process.snapshot_connections (500 real listeners)", &s);

    let (setup, list_s, history_s) = bench_snapshot_persistence_at_scale(300);
    println!(
        "snapshot.persistence setup: 300 real saved snapshots in {:.3}s",
        setup.as_secs_f64()
    );
    print_stats("snapshot.list_for_workspace (300 saved)", &list_s);
    print_stats("snapshot.history (300 saved, 299 diffs)", &history_s);

    println!("\ndone.");
}
