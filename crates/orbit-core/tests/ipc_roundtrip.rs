//! Integration tests for the IPC foundation: a real server thread, a real
//! local-socket client, real (de)serialization. Each test picks a unique
//! pipe name so parallel `cargo test` threads don't collide.

use interprocess::local_socket::{traits::Stream as _, GenericNamespaced, Stream, ToNsName};
use orbit_core::config::Config;
use orbit_ipc::{read_message, write_message, Request, RequestBody, Response, ResponseBody};
use std::io::{BufReader, Write};
use std::time::Duration;

fn unique_pipe_name(test: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("orbit-core-test-{test}-{}-{nanos}", std::process::id())
}

/// Spawn the real server on a background thread and give the listener a
/// moment to bind before the caller connects. GEN 1 has no server-ready
/// signal to wait on instead — see server.rs's ponytail note on lifecycle.
fn start_server(name: String) {
    std::thread::spawn(move || {
        let _ = orbit_core::server::run(&name, &Config::default());
    });
    std::thread::sleep(Duration::from_millis(150));
}

fn connect(name: &str) -> Stream {
    let ns = name.to_string().to_ns_name::<GenericNamespaced>().unwrap();
    Stream::connect(ns).expect("connect to test server")
}

fn roundtrip(name: &str, req: Request) -> Response {
    let mut conn = connect(name);
    write_message(&mut conn, &req).unwrap();
    let mut reader = BufReader::new(conn);
    read_message(&mut reader)
        .unwrap()
        .expect("server closed without responding")
}

#[test]
fn ping_returns_pong_with_server_pid() {
    let name = unique_pipe_name("ping");
    start_server(name.clone());

    let resp = roundtrip(&name, Request::new(RequestBody::Ping));

    match resp.body {
        ResponseBody::Pong { pid, .. } => assert_eq!(pid, std::process::id()),
        other => panic!("expected Pong, got {other:?}"),
    }
}

#[test]
fn status_reports_the_running_server() {
    let name = unique_pipe_name("status");
    start_server(name.clone());

    let resp = roundtrip(&name, Request::new(RequestBody::Status));

    match resp.body {
        ResponseBody::Status { pid, .. } => assert_eq!(pid, std::process::id()),
        other => panic!("expected Status, got {other:?}"),
    }
}

#[test]
fn workspace_id_is_stable_across_equivalent_path_spellings() {
    let name = unique_pipe_name("workspace");
    start_server(name.clone());
    let dir = std::env::temp_dir();

    let resp1 = roundtrip(
        &name,
        Request::new(RequestBody::WorkspaceId {
            path: dir.display().to_string(),
        }),
    );
    let dotted = dir.join(".").display().to_string();
    let resp2 = roundtrip(
        &name,
        Request::new(RequestBody::WorkspaceId { path: dotted }),
    );

    let id1 = match resp1.body {
        ResponseBody::WorkspaceId { id, .. } => id,
        other => panic!("expected WorkspaceId, got {other:?}"),
    };
    let id2 = match resp2.body {
        ResponseBody::WorkspaceId { id, .. } => id,
        other => panic!("expected WorkspaceId, got {other:?}"),
    };
    assert_eq!(
        id1, id2,
        "same directory via different path spellings must yield the same workspace id"
    );
}

#[test]
fn workspace_id_for_a_missing_path_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("workspace-missing");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::WorkspaceId {
            path: "Z:\\definitely-does-not-exist-8f3c1a".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
fn malformed_request_gets_an_error_response_and_the_server_keeps_serving() {
    let name = unique_pipe_name("malformed");
    start_server(name.clone());

    let mut conn = connect(&name);
    conn.write_all(b"not json\n").unwrap();
    let mut reader = BufReader::new(conn);
    let resp: Response = read_message(&mut reader)
        .unwrap()
        .expect("server closed without responding");
    assert!(matches!(resp.body, ResponseBody::Error { .. }));

    // The server must still accept new connections after a malformed one.
    let resp2 = roundtrip(&name, Request::new(RequestBody::Ping));
    assert!(matches!(resp2.body, ResponseBody::Pong { .. }));
}

#[test]
fn workspace_discover_reports_components_for_a_recognized_workspace() {
    let name = unique_pipe_name("discover");
    start_server(name.clone());
    let dir = std::env::temp_dir().join(format!("orbit-gen2-ipc-discover-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::WorkspaceDiscover {
            path: dir.display().to_string(),
        }),
    );
    std::fs::remove_dir_all(&dir).ok();

    match resp.body {
        ResponseBody::WorkspaceGraph { components, .. } => {
            assert!(components.iter().any(|c| c.kind == "rust"));
        }
        other => panic!("expected WorkspaceGraph, got {other:?}"),
    }
}

#[test]
fn workspace_discover_for_a_missing_path_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("discover-missing");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::WorkspaceDiscover {
            path: "Z:\\definitely-does-not-exist-8f3c1a".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
fn graph_reports_a_typed_workspace_node_plus_component_node_for_a_recognized_workspace() {
    let name = unique_pipe_name("graph");
    start_server(name.clone());
    let dir = std::env::temp_dir().join(format!("orbit-graph-ipc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Graph {
            path: dir.display().to_string(),
        }),
    );
    std::fs::remove_dir_all(&dir).ok();

    match resp.body {
        ResponseBody::Graph { graph } => {
            assert!(
                matches!(graph.nodes[0], orbit_ipc::GraphNode::Workspace { .. }),
                "node 0 must be the workspace root"
            );
            let has_rust_component = graph.nodes.iter().any(
                |n| matches!(n, orbit_ipc::GraphNode::Component { kind, .. } if kind == "rust"),
            );
            assert!(
                has_rust_component,
                "expected a rust Component node, got {:?}",
                graph.nodes
            );
            let has_root_edge = graph
                .edges
                .iter()
                .any(|e| e.from == 0 && e.kind == "has_component");
            assert!(
                has_root_edge,
                "expected a has_component edge from the root node, got {:?}",
                graph.edges
            );
        }
        other => panic!("expected Graph, got {other:?}"),
    }
}

#[test]
fn graph_for_a_missing_path_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("graph-missing");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Graph {
            path: "Z:\\definitely-does-not-exist-8f3c1a".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
fn process_list_includes_this_test_process() {
    let name = unique_pipe_name("ps");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::ProcessList { workspace: None }),
    );

    match resp.body {
        ResponseBody::ProcessList { processes } => {
            assert!(processes.iter().any(|p| p.pid == std::process::id()));
        }
        other => panic!("expected ProcessList, got {other:?}"),
    }
}

#[test]
fn process_list_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error() {
    let name = unique_pipe_name("ps-bogus");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::ProcessList {
            workspace: Some("Z:\\definitely-does-not-exist-8f3c1a".to_string()),
        }),
    );

    match resp.body {
        ResponseBody::ProcessList { processes } => assert!(processes.is_empty()),
        other => panic!("expected an empty ProcessList, got {other:?}"),
    }
}

#[test]
fn events_reports_recorded_ipc_activity() {
    let name = unique_pipe_name("events");
    start_server(name.clone());

    let _ = roundtrip(&name, Request::new(RequestBody::Ping));
    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Events {
            // Same real elevated-CI burst-crowding risk already fixed
            // elsewhere in this file (see
            // an_events_query_does_not_observe_its_own_event) — a small
            // window can miss the one real event this test cares about.
            limit: 5000,
            workspace: None,
        }),
    );

    match resp.body {
        ResponseBody::Events { events, stats } => {
            assert!(events.iter().any(|e| e.operation == "ipc.ping"));
            assert!(stats.received >= 1);
        }
        other => panic!("expected Events, got {other:?}"),
    }
}

#[test]
fn an_events_query_does_not_observe_its_own_event() {
    let name = unique_pipe_name("events-self");
    start_server(name.clone());

    // Real finding (same class as diagnose_reports_real_ipc_activity_it_
    // generates_itself's fix): a small `limit` here was flaky on an
    // elevated CI runner — a real process-trace startup burst (one
    // AlreadyRunning event per already-running system process, GEN 5's
    // documented behavior) can crowd the "ipc.events" event this test
    // actually cares about out of a 10-event window between the two
    // back-to-back queries. This test's real claim is about ordering, not
    // about surviving inside the smallest possible window.
    let first = roundtrip(
        &name,
        Request::new(RequestBody::Events {
            limit: 5000,
            workspace: None,
        }),
    );
    let first_events = match first.body {
        ResponseBody::Events { events, .. } => events,
        other => panic!("expected Events, got {other:?}"),
    };
    assert!(
        !first_events.iter().any(|e| e.operation == "ipc.events"),
        "a query must not see the event it itself generates"
    );

    let second = roundtrip(
        &name,
        Request::new(RequestBody::Events {
            limit: 5000,
            workspace: None,
        }),
    );
    match second.body {
        ResponseBody::Events { events, .. } => {
            assert!(
                events.iter().any(|e| e.operation == "ipc.events"),
                "a later query must see the earlier query's recorded event"
            );
        }
        other => panic!("expected Events, got {other:?}"),
    }
}

#[test]
fn etw_traces_unavailable_without_elevation_are_reported_not_a_crash() {
    let name = unique_pipe_name("etw-status");
    start_server(name.clone());

    let resp = roundtrip(&name, Request::new(RequestBody::Status));
    // Real finding, not a hypothetical, and a two-round one: this test
    // originally hardcoded "always unelevated" (true on this project's own
    // dev machine). Round 1 on GitHub Actions' `windows-latest` CI runner
    // failed that: the runner's default account carries an elevated token.
    // The obvious fix — assert `etw_process_active == is_elevated()` —
    // itself failed on round 2, with real, decisive evidence why: this
    // integration suite starts a fresh in-thread `Core` per test
    // (`start_server`), and `cargo test` runs tests in *parallel* by
    // default — but the ETW session names (`OrbitProcessTrace` etc.) are
    // process-wide *global* names, not per-test-instance. On this
    // project's own unelevated dev machine that collision never mattered
    // (every trace attempt fails immediately regardless). On an elevated
    // CI runner, multiple concurrent test threads' `Core` instances now
    // genuinely race for the same global session name — ADR-032's own
    // self-heal can (correctly, by its own design) steal a session out
    // from under a still-running concurrent test. So even real, honest
    // elevation state doesn't predict a single test's outcome here — the
    // only assertion that's actually correct across every environment is
    // structural: the response is well-formed, not a specific boolean.
    let (etw_process_active, etw_file_active, etw_network_active) = match resp.body {
        ResponseBody::Status {
            cpu_time_ms,
            etw_process_active,
            etw_file_active,
            etw_network_active,
            ..
        } => {
            assert!(
                cpu_time_ms.is_some(),
                "Core must always be able to read its own CPU time"
            );
            (etw_process_active, etw_file_active, etw_network_active)
        }
        other => panic!("expected Status, got {other:?}"),
    };

    let events_resp = roundtrip(
        &name,
        Request::new(RequestBody::Events {
            limit: 50,
            workspace: None,
        }),
    );
    // Self-consistency against this same instance's own reported state,
    // deterministic half only: when a trace is *inactive*, "*_unavailable"
    // is the one and only event that trace's setup ever logs, so it can
    // never be evicted by anything else — safe to assert unconditionally.
    // When a trace *is* active, real, elevated CI evidence showed the
    // opposite isn't safe to assert: a successful process trace fires a
    // real burst of one `AlreadyRunning` event per already-running system
    // process (GEN 5's own documented behavior) immediately afterward,
    // which can evict the earlier "*_started_tracing" diagnostic from the
    // bounded 1024-event bus (`Config::default`) before this test's own
    // `Events` query ever runs — the same real bus-capacity limitation
    // ADR-007/008/013 already documented elsewhere in this project, not a
    // new bug to chase down further here.
    let want_unavailable =
        |active: bool, unavailable: &str| (!active).then(|| unavailable.to_string());
    let wants = [
        want_unavailable(etw_process_active, "etw.process_unavailable"),
        want_unavailable(etw_file_active, "etw.file_unavailable"),
        want_unavailable(etw_network_active, "etw.net_unavailable"),
    ];
    match events_resp.body {
        ResponseBody::Events { events, .. } => {
            for want in wants.iter().flatten() {
                assert!(
                    events.iter().any(|e| &e.operation == want),
                    "Core must record '{want}' (matching its own reported Status), not stay silent"
                );
            }
        }
        other => panic!("expected Events, got {other:?}"),
    }
}

#[test]
fn net_connections_includes_a_listener_this_test_opens() {
    let name = unique_pipe_name("net");
    start_server(name.clone());
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind a real ephemeral listener");
    let port = listener.local_addr().unwrap().port();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::NetConnections { workspace: None }),
    );

    match resp.body {
        ResponseBody::NetConnections { connections } => {
            assert!(
                connections.iter().any(|c| c.pid == std::process::id()
                    && c.local_port == port
                    && c.protocol == "tcp"),
                "this test's own listener on port {port} must appear in NetConnections"
            );
        }
        other => panic!("expected NetConnections, got {other:?}"),
    }
}

#[test]
fn net_connections_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error() {
    let name = unique_pipe_name("net-bogus");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::NetConnections {
            workspace: Some("Z:\\definitely-does-not-exist-8f3c1a".to_string()),
        }),
    );

    match resp.body {
        ResponseBody::NetConnections { connections } => assert!(connections.is_empty()),
        other => panic!("expected an empty NetConnections, got {other:?}"),
    }
}

#[test]
fn events_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error() {
    // GEN 8 correlation (ADR-013): same shape as the ProcessList/
    // NetConnections bogus-workspace tests above, applied to Events. A
    // bogus path matches no process, so its pid set is empty — every
    // event, including pid-less ones like the `ipc.ping` just recorded,
    // must be filtered out, not error.
    let name = unique_pipe_name("events-bogus");
    start_server(name.clone());
    let _ = roundtrip(&name, Request::new(RequestBody::Ping));

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Events {
            limit: 50,
            workspace: Some("Z:\\definitely-does-not-exist-8f3c1a".to_string()),
        }),
    );

    match resp.body {
        ResponseBody::Events { events, .. } => assert!(events.is_empty()),
        other => panic!("expected an empty Events, got {other:?}"),
    }
}

#[test]
fn environment_reports_a_real_rust_toolchain_status_for_this_repo() {
    let name = unique_pipe_name("env");
    start_server(name.clone());
    // This repo's own root is a real Rust workspace — real data, not a
    // fixture built for the test.
    let root = std::env::current_dir().unwrap();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Environment {
            path: root.display().to_string(),
        }),
    );

    match resp.body {
        ResponseBody::Environment { statuses, .. } => {
            let rust = statuses
                .iter()
                .find(|s| s.kind == "rust")
                .expect("this repo's own Cargo.toml must be detected");
            assert!(
                rust.actual.is_some(),
                "this dev machine really has rustc installed"
            );
        }
        other => panic!("expected Environment, got {other:?}"),
    }
}

#[test]
fn environment_for_a_missing_path_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("env-missing");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Environment {
            path: "Z:\\definitely-does-not-exist-8f3c1a".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
fn services_includes_a_real_listener_this_test_opens() {
    let name = unique_pipe_name("services");
    start_server(name.clone());
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind a real ephemeral listener");
    let port = listener.local_addr().unwrap().port();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Services { workspace: None }),
    );

    match resp.body {
        ResponseBody::Services { services } => {
            assert!(
                services
                    .iter()
                    .any(|s| s.pid == std::process::id() && s.local_port == port),
                "this test's own listener must appear as a service, named after its owning process"
            );
        }
        other => panic!("expected Services, got {other:?}"),
    }
}

#[test]
fn services_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error() {
    let name = unique_pipe_name("services-bogus");
    start_server(name.clone());
    let _listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Services {
            workspace: Some("Z:\\definitely-does-not-exist-8f3c1a".to_string()),
        }),
    );

    match resp.body {
        ResponseBody::Services { services } => assert!(services.is_empty()),
        other => panic!("expected an empty Services, got {other:?}"),
    }
}

fn temp_snapshot_workspace(test: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "orbit-gen10-ipc-{test}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn snapshot_create_then_list_then_show_round_trips_over_real_ipc() {
    let name = unique_pipe_name("snap-create");
    start_server(name.clone());
    let dir = temp_snapshot_workspace("create");
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();

    let create_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotCreate {
            path: dir.display().to_string(),
        }),
    );
    let (id, path) = match create_resp.body {
        ResponseBody::SnapshotCreated { snapshot, path } => {
            assert!(snapshot.components.iter().any(|c| c.kind == "rust"));
            (snapshot.id, path)
        }
        other => panic!("expected SnapshotCreated, got {other:?}"),
    };
    assert!(
        std::path::Path::new(&path).is_file(),
        "the snapshot must really be written to disk at the reported path"
    );

    let list_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotList {
            path: dir.display().to_string(),
        }),
    );
    match list_resp.body {
        ResponseBody::SnapshotList { ids } => assert_eq!(ids, vec![id.clone()]),
        other => panic!("expected SnapshotList, got {other:?}"),
    }

    let show_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotShow {
            path: dir.display().to_string(),
            id: id.clone(),
        }),
    );
    match show_resp.body {
        ResponseBody::SnapshotShown { snapshot } => assert_eq!(snapshot.id, id),
        other => panic!("expected SnapshotShown, got {other:?}"),
    }
}

#[test]
fn snapshot_create_for_a_missing_path_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("snap-missing");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotCreate {
            path: "Z:\\definitely-does-not-exist-8f3c1a".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
fn snapshot_show_of_an_unknown_id_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("snap-show-missing");
    start_server(name.clone());
    let dir = temp_snapshot_workspace("show-missing");

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotShow {
            path: dir.display().to_string(),
            id: "99999999999".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
fn snapshot_diff_reports_a_real_component_change_between_two_saved_snapshots() {
    let name = unique_pipe_name("snap-diff");
    start_server(name.clone());
    let dir = temp_snapshot_workspace("diff");

    // First snapshot: no components yet.
    let first = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotCreate {
            path: dir.display().to_string(),
        }),
    );
    let id_a = match first.body {
        ResponseBody::SnapshotCreated { snapshot, .. } => snapshot.id,
        other => panic!("expected SnapshotCreated, got {other:?}"),
    };

    // A real change to the workspace, then a second, independently-created
    // snapshot with a distinct id (writing directly via orbit_snapshot,
    // already a real dependency of orbit-core, to avoid a same-second
    // timestamp collision with the first IPC-created snapshot rather than
    // sleeping in a test).
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
    let mut second = orbit_snapshot::create(&dir).unwrap();
    second.id = format!("{id_a}1"); // guaranteed distinct from id_a
    let storage_dir = orbit_snapshot::default_storage_dir(&dir.canonicalize().unwrap());
    orbit_snapshot::save(&second, &storage_dir).unwrap();

    let diff_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotDiff {
            path: dir.display().to_string(),
            id_a: id_a.clone(),
            id_b: second.id.clone(),
        }),
    );

    match diff_resp.body {
        ResponseBody::SnapshotDiffed { diff } => {
            assert_eq!(diff.components_added, vec!["rust".to_string()]);
            assert!(diff.components_removed.is_empty());
        }
        other => panic!("expected SnapshotDiffed, got {other:?}"),
    }
}

#[test]
fn snapshot_reproduce_plan_offers_a_real_rustup_command_over_ipc() {
    let name = unique_pipe_name("snap-repro");
    start_server(name.clone());
    let dir = temp_snapshot_workspace("repro");
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();

    let create_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotCreate {
            path: dir.display().to_string(),
        }),
    );
    let id = match create_resp.body {
        ResponseBody::SnapshotCreated { snapshot, .. } => snapshot.id,
        other => panic!("expected SnapshotCreated, got {other:?}"),
    };
    // Force a real, verifiable gap: load the snapshot the IPC call just
    // saved for real (orbit_snapshot is a real dependency of orbit-core),
    // record a Rust version this machine does not actually have, and save
    // it back, so the plan request below has something real to find.
    let storage_dir = orbit_snapshot::default_storage_dir(&dir.canonicalize().unwrap());
    let mut snapshot = orbit_snapshot::load(&storage_dir, &id).unwrap();
    for c in &mut snapshot.components {
        if c.kind == "rust" {
            c.declared_version = None;
            c.actual_version = Some("rustc 1.0.0 (definitely-not-installed)".to_string());
        }
    }
    orbit_snapshot::save(&snapshot, &storage_dir).unwrap();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotReproducePlan {
            path: dir.display().to_string(),
            id: snapshot.id.clone(),
        }),
    );

    match resp.body {
        ResponseBody::SnapshotReproducePlan { steps } => {
            let rust = steps
                .iter()
                .find(|s| s.kind == "rust")
                .expect("a real version mismatch must produce a step");
            assert_eq!(
                rust.snapshot_version.as_deref(),
                Some("rustc 1.0.0 (definitely-not-installed)")
            );
            let cmd = rust
                .command
                .as_ref()
                .expect("rustup is really on this machine's PATH");
            assert_eq!(
                cmd,
                &vec![
                    "rustup".to_string(),
                    "install".to_string(),
                    "1.0.0".to_string()
                ]
            );
            assert!(rust.exact, "a full x.y.z version via rustup is a real bit-for-bit guarantee, over real IPC too");
        }
        other => panic!("expected SnapshotReproducePlan, got {other:?}"),
    }
}

#[test]
fn snapshot_reproduce_plan_for_an_unknown_id_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("snap-repro-missing");
    start_server(name.clone());
    let dir = temp_snapshot_workspace("repro-missing");

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotReproducePlan {
            path: dir.display().to_string(),
            id: "99999999999".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
#[ignore = "needs a real WSL distro literally named 'Ubuntu' registered on \
    the machine running this test (GEN 11 continuation, ADR-010) -- true on \
    this project's own dev machine, not guaranteed anywhere else. Real CI \
    evidence (GitHub's own actions/runner-images docs): windows-latest has \
    WSL1 enabled but ships with zero distros pre-installed, so \
    Path::canonicalize() on '\\\\wsl$\\Ubuntu\\' genuinely fails there \
    (confirmed by the actual CI run, not assumed) -- installing a real WSL \
    distro just to satisfy one test is a real, heavier CI cost this project \
    isn't taking on. Run manually with --ignored on a machine that has it."]
fn snapshot_image_export_plan_detects_a_real_wsl_distro_over_ipc() {
    // Regression test for a real bug caught by running the actual binary
    // against this dev machine's real Ubuntu WSL distro (see ADR-010's
    // GEN 11 continuation): the handler used to canonicalize() the path
    // *before* checking wsl_distro_of, and canonicalize() rewrites
    // \\wsl$\Ubuntu\... into Windows's verbatim UNC form
    // (\\?\UNC\wsl$\Ubuntu\...), which the \\wsl$\ prefix check doesn't
    // recognize — silently breaking detection for every WSL-hosted
    // workspace. Real distro, real path, not a fixture.
    let name = unique_pipe_name("image-export-real-wsl");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotImageExportPlan {
            path: r"\\wsl$\Ubuntu\".to_string(),
            out_file: r"D:\WSL\test-export.tar".to_string(),
        }),
    );

    match resp.body {
        ResponseBody::SnapshotImageExportPlan { distro, command } => {
            assert_eq!(
                distro.as_deref(),
                Some("Ubuntu"),
                "a real WSL-hosted path must resolve its real distro name"
            );
            let cmd = command.expect("wsl.exe is really on this machine's PATH");
            assert_eq!(
                cmd,
                vec![
                    "wsl".to_string(),
                    "--export".to_string(),
                    "Ubuntu".to_string(),
                    r"D:\WSL\test-export.tar".to_string()
                ]
            );
        }
        other => panic!("expected SnapshotImageExportPlan, got {other:?}"),
    }
}

#[test]
fn snapshot_image_export_plan_reports_no_distro_for_an_ordinary_windows_workspace() {
    let name = unique_pipe_name("image-export-none");
    start_server(name.clone());
    // This repo's own real root is a plain Windows path, not WSL-hosted -
    // a real negative case, not a fixture.
    let root = std::env::current_dir().unwrap();

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotImageExportPlan {
            path: root.display().to_string(),
            out_file: r"C:\temp\out.tar".to_string(),
        }),
    );

    match resp.body {
        ResponseBody::SnapshotImageExportPlan { distro, command } => {
            assert_eq!(distro, None);
            assert_eq!(command, None);
        }
        other => panic!("expected SnapshotImageExportPlan, got {other:?}"),
    }
}

#[test]
fn snapshot_image_export_plan_for_a_missing_path_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("image-export-missing");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotImageExportPlan {
            path: "Z:\\definitely-does-not-exist-8f3c1a".to_string(),
            out_file: "out.tar".to_string(),
        }),
    );

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

#[test]
fn snapshot_image_import_plan_offers_a_real_wsl_command_over_ipc() {
    let name = unique_pipe_name("image-import");
    start_server(name.clone());

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotImageImportPlan {
            in_file: r"C:\temp\ubuntu.tar".to_string(),
            distro_name: "UbuntuCopy".to_string(),
            install_location: r"C:\wsl\ubuntu-copy".to_string(),
        }),
    );

    match resp.body {
        ResponseBody::SnapshotImageImportPlan { command } => {
            let cmd = command.expect("wsl.exe is really on this machine's PATH");
            assert_eq!(
                cmd,
                vec![
                    "wsl".to_string(),
                    "--import".to_string(),
                    "UbuntuCopy".to_string(),
                    r"C:\wsl\ubuntu-copy".to_string(),
                    r"C:\temp\ubuntu.tar".to_string()
                ]
            );
        }
        other => panic!("expected SnapshotImageImportPlan, got {other:?}"),
    }
}

#[test]
fn diagnose_reports_real_ipc_activity_it_generates_itself() {
    let name = unique_pipe_name("diagnose");
    start_server(name.clone());

    let _ = roundtrip(&name, Request::new(RequestBody::Ping));
    let _ = roundtrip(&name, Request::new(RequestBody::Ping));
    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Diagnose {
            workspace: None,
            // Real finding: a small `limit` here made this test flaky on
            // an elevated CI runner — a real process-trace startup burst
            // (one `AlreadyRunning` event per already-running system
            // process, GEN 5's own documented behavior) on this same
            // instance can crowd the two real pings above out of a
            // 200-event window. This test's actual claim is just "the
            // pings I generated get categorized," not "within the most
            // recent 200" — a comfortably large limit removes the false
            // dependency on unrelated trace-startup noise.
            limit: 5000,
        }),
    );

    match resp.body {
        ResponseBody::Diagnosis { explanation } => {
            assert!(explanation.total_events >= 2);
            let ipc = explanation.by_category.iter().find(|(cat, _)| cat == "ipc");
            assert!(
                ipc.is_some_and(|(_, count)| *count >= 2),
                "the two real pings above must be counted under the ipc category"
            );
        }
        other => panic!("expected Diagnosis, got {other:?}"),
    }
}

#[test]
fn diagnose_filtered_by_a_bogus_workspace_path_is_an_empty_explanation_not_an_error() {
    let name = unique_pipe_name("diagnose-bogus");
    start_server(name.clone());
    let _ = roundtrip(&name, Request::new(RequestBody::Ping));

    let resp = roundtrip(
        &name,
        Request::new(RequestBody::Diagnose {
            workspace: Some("Z:\\definitely-does-not-exist-8f3c1a".to_string()),
            limit: 200,
        }),
    );

    match resp.body {
        ResponseBody::Diagnosis { explanation } => assert_eq!(explanation.total_events, 0),
        other => panic!("expected Diagnosis, got {other:?}"),
    }
}

#[test]
fn build_start_then_report_round_trips_over_real_ipc() {
    let name = unique_pipe_name("build");
    start_server(name.clone());
    // This test's own pid is a real, already-running process — a
    // legitimate root to track even though nothing spawned it via
    // BuildStart itself; the mechanism doesn't care who started the
    // process, only that its pid is real.
    let root_pid = std::process::id();

    // Self-consistency against *this same instance's own* reported state,
    // not a hardcoded "unelevated" assumption — see the etw-unavailable
    // test above for why a hardcoded/predicted value isn't portable across
    // this suite's parallel-test-instances-vs-global-ETW-session-name
    // reality.
    let status_resp = roundtrip(&name, Request::new(RequestBody::Status));
    let etw_process_active = match status_resp.body {
        ResponseBody::Status {
            etw_process_active, ..
        } => etw_process_active,
        other => panic!("expected Status, got {other:?}"),
    };

    let start_resp = roundtrip(&name, Request::new(RequestBody::BuildStart { root_pid }));
    match start_resp.body {
        ResponseBody::BuildStarted { tracking } => {
            assert_eq!(
                tracking, etw_process_active,
                "tracking must match this same instance's own reported ETW state"
            );
        }
        other => panic!("expected BuildStarted, got {other:?}"),
    }

    let report_resp = roundtrip(&name, Request::new(RequestBody::BuildReport { root_pid }));
    match report_resp.body {
        ResponseBody::BuildReported {
            tracked_pid_count,
            elevated,
            ..
        } => {
            assert_eq!(elevated, etw_process_active);
            // Without a real process trace, the tracked set never grows
            // past the root itself. With one, nothing in this test spawns
            // real children, so it should still be exactly 1 — but that's
            // a real timing assumption (a concurrent test's own real
            // process churn could theoretically be observed too), so only
            // assert the precise count in the deterministic (untracked)
            // case and the weaker, always-true invariant otherwise.
            if etw_process_active {
                assert!(tracked_pid_count >= 1);
            } else {
                assert_eq!(tracked_pid_count, 1);
            }
        }
        other => panic!("expected BuildReported, got {other:?}"),
    }

    // A second report for the same root, after stop() already ran, must
    // not resurrect stale tracking — a fresh, empty result, not an error.
    let second_report = roundtrip(&name, Request::new(RequestBody::BuildReport { root_pid }));
    match second_report.body {
        ResponseBody::BuildReported {
            tracked_pid_count, ..
        } => assert_eq!(tracked_pid_count, 0),
        other => panic!("expected BuildReported, got {other:?}"),
    }
}

// --- GEN 16: Failure and Recovery ---

#[test]
fn a_hung_connection_that_never_sends_a_complete_line_does_not_block_other_clients() {
    // Real regression test for a real bug (docs/adr/019-failure-and-recovery.md):
    // before GEN 16, the accept loop handled connections one at a time on
    // its own thread with no timeout on the blocking read — a single client
    // that connected and never finished sending a request line blocked
    // *every other client*, forever, not just itself. GEN 16's real fix is
    // thread-per-connection (not a timeout — see orbit-ipc's own note on
    // why a timeout-based fix was tried and reverted): a hung connection
    // now only ever blocks its own thread, so a legitimate second client is
    // served immediately, not merely "eventually."
    let name = unique_pipe_name("hung");
    start_server(name.clone());

    // The "attacker": connects, writes nothing, never closes. Kept alive
    // for the whole test (dropped at scope end).
    let _hung = connect(&name);

    // A legitimate second client must be served promptly — a generous
    // bound (5s) for a real op that GEN 14 measured in the tens of
    // microseconds, chosen to catch a real regression back to blocking
    // behavior without making the test flaky on a loaded machine.
    let (tx, rx) = std::sync::mpsc::channel();
    let name2 = name.clone();
    std::thread::spawn(move || {
        let resp = roundtrip(&name2, Request::new(RequestBody::Ping));
        let _ = tx.send(resp);
    });

    let resp = rx.recv_timeout(Duration::from_secs(5)).expect(
        "a legitimate client must be served promptly, even with a hung connection open elsewhere",
    );
    assert!(matches!(resp.body, ResponseBody::Pong { .. }));
}

#[test]
fn a_corrupted_snapshot_file_is_an_error_response_not_a_crash() {
    let name = unique_pipe_name("snap-corrupt");
    start_server(name.clone());
    let dir = temp_snapshot_workspace("corrupt");

    let create_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotCreate {
            path: dir.display().to_string(),
        }),
    );
    let id = match create_resp.body {
        ResponseBody::SnapshotCreated { snapshot, .. } => snapshot.id,
        other => panic!("expected SnapshotCreated, got {other:?}"),
    };
    // A second real snapshot, so `history()` below actually has a pair to
    // load — with only one saved snapshot, `history()` never calls `load()`
    // at all (nothing to diff against), so corrupting it wouldn't exercise
    // the real failure path this test exists to check.
    let mut second = orbit_snapshot::create(&dir).unwrap();
    second.id = format!("{id}1"); // guaranteed distinct
    let storage_dir = orbit_snapshot::default_storage_dir(&dir.canonicalize().unwrap());
    orbit_snapshot::save(&second, &storage_dir).unwrap();
    // Real corruption: overwrite the first real saved file with garbage bytes.
    std::fs::write(
        storage_dir.join(format!("{id}.json")),
        b"not json at all {{{",
    )
    .unwrap();

    let show_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotShow {
            path: dir.display().to_string(),
            id: id.clone(),
        }),
    );
    assert!(
        matches!(show_resp.body, ResponseBody::Error { .. }),
        "corrupted on-disk state must be a real error, not a crash"
    );

    let history_resp = roundtrip(
        &name,
        Request::new(RequestBody::SnapshotHistory {
            path: dir.display().to_string(),
        }),
    );
    assert!(
        matches!(history_resp.body, ResponseBody::Error { .. }),
        "a corrupted snapshot must also fail history cleanly, not crash"
    );

    // The server must keep serving after touching corrupted on-disk state.
    let ping_resp = roundtrip(&name, Request::new(RequestBody::Ping));
    assert!(matches!(ping_resp.body, ResponseBody::Pong { .. }));
}

#[test]
fn process_list_survives_a_real_burst_of_short_lived_processes() {
    // Directive §29 / roadmap GEN 16 "process storms": real churn, not
    // simulated — a background thread rapidly spawns and reaps real child
    // processes while the main thread hammers ProcessList concurrently.
    let name = unique_pipe_name("storm");
    start_server(name.clone());

    let spawner = std::thread::spawn(|| {
        for _ in 0..30 {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "exit", "0"])
                .status();
        }
    });

    for _ in 0..10 {
        let resp = roundtrip(
            &name,
            Request::new(RequestBody::ProcessList { workspace: None }),
        );
        assert!(
            matches!(resp.body, ResponseBody::ProcessList { .. }),
            "ProcessList must never fail under real process churn"
        );
    }

    spawner.join().unwrap();
}

#[test]
fn unsupported_protocol_version_gets_an_error_response() {
    let name = unique_pipe_name("badversion");
    start_server(name.clone());

    let bad = Request {
        version: 9999,
        body: RequestBody::Ping,
    };
    let resp = roundtrip(&name, bad);

    assert!(matches!(resp.body, ResponseBody::Error { .. }));
}

// --- GEN 17: Security Hardening ---

#[test]
fn a_request_line_exceeding_the_size_limit_is_rejected_not_hung_or_crashed() {
    // Real oversized input (directive §29, `docs/threat-model.md`'s IPC
    // "Denial of service" row: "Bound message size"): more bytes than
    // `MAX_MESSAGE_BYTES`, deliberately never terminated with a newline.
    let name = unique_pipe_name("oversized");
    start_server(name.clone());

    let mut conn = connect(&name);
    let garbage = vec![b'x'; orbit_ipc::MAX_MESSAGE_BYTES + 1024];
    conn.write_all(&garbage).unwrap();
    let mut reader = BufReader::new(conn);
    let resp: Response = read_message(&mut reader)
        .unwrap()
        .expect("the server must respond, not silently drop the connection");
    assert!(
        matches!(resp.body, ResponseBody::Error { .. }),
        "an oversized request must be rejected with an Error response"
    );

    let ping = roundtrip(&name, Request::new(RequestBody::Ping));
    assert!(
        matches!(ping.body, ResponseBody::Pong { .. }),
        "the server must keep serving after rejecting an oversized request"
    );
}

#[test]
fn a_batch_of_malformed_inputs_never_crashes_the_server() {
    // Real IPC fuzz pass (directive §37/§29) — a deliberately hostile fixed
    // set of byte sequences, not a formal fuzzer (this project's own
    // "stdlib first" preference, applied to a security-testing pass rather
    // than a code-generation one). Every case just needs to not take the
    // server down; the final real `Ping` is the actual assertion.
    let name = unique_pipe_name("fuzz");
    start_server(name.clone());

    let cases: Vec<Vec<u8>> = vec![
        b"\n".to_vec(),   // empty line
        b"{}\n".to_vec(), // valid JSON, wrong shape
        b"null\n".to_vec(),
        b"[1,2,3]\n".to_vec(),
        vec![0xFFu8, 0xFEu8, 0x00u8, b'\n'], // invalid UTF-8
        b"{\"version\":1,\"body\":\"Ping\"".repeat(50), // truncated, no closing brace or newline
        b"\x00\x01\x02\x03\x04\x05\n".to_vec(), // raw control bytes
        b"{{{{{{{{{{{{{{{{{{{{\n".to_vec(),  // unbalanced braces
        vec![b'a'; 500_000],                 // large-but-under-the-limit, no newline
    ];

    for case in cases {
        let mut conn = connect(&name);
        let _ = conn.write_all(&case); // a write failure here is not this test's concern
    }

    // The server must still be alive and correctly serving after the whole batch.
    let resp = roundtrip(&name, Request::new(RequestBody::Ping));
    assert!(matches!(resp.body, ResponseBody::Pong { .. }));
}

// --- Post-roadmap: connection-flood bounding (ADR-030) ---

#[test]
fn a_flood_of_simultaneous_connections_gets_a_real_busy_response_past_the_cap() {
    // `MAX_CONCURRENT_CONNECTIONS` (server.rs) is 64 and not `pub` — no
    // legitimate external consumer needs it. Hardcoded here, matching the
    // same "hardcode a real cross-referenced value" pattern GEN 16's own
    // hung-connection test already used for a private constant.
    const CAP: usize = 64;

    let name = unique_pipe_name("flood");
    start_server(name.clone());

    // Real idle connections — connect, send nothing, never close. Each one
    // ties up a real thread blocked in `read_message_bounded`'s read,
    // genuinely holding `active_connections` at the cap for the rest of
    // this test, the same real mechanism the GEN 16 hung-connection test
    // already relies on.
    let mut held = Vec::with_capacity(CAP);
    for _ in 0..CAP {
        held.push(connect(&name));
    }
    // Give the server a moment to actually finish accepting and counting
    // all `CAP` connections before the real over-the-cap check below —
    // real, not instantaneous, since each spawns its own real thread.
    std::thread::sleep(Duration::from_millis(300));

    // One more, over the cap: must get a real `Error` response (not hang,
    // not silently dropped), and the server must keep serving afterward.
    let resp = roundtrip(&name, Request::new(RequestBody::Ping));
    assert!(
        matches!(resp.body, ResponseBody::Error { .. }),
        "a connection past the real cap must be rejected with a real Error response, got {:?}",
        resp.body
    );

    drop(held); // release the real idle connections
    let resp = roundtrip(&name, Request::new(RequestBody::Ping));
    assert!(
        matches!(resp.body, ResponseBody::Pong { .. }),
        "the server must keep serving once real connections free back up under the cap"
    );
}
