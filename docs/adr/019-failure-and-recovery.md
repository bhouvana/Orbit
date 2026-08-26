# ADR-019 — Failure and Recovery (GEN 16)

Status: accepted
Generation: GEN 16
Date: 2026-08-26

## Problem

Roadmap (`CLAUDE.md` §32 GEN 16): "Test service crashes, Orbit crashes, event loss, IPC failures, process storms, restarts, corrupted local state. Milestone: Orbit remains safe and recoverable." Directive §29 (Failure Injection): identify what a phase's own mechanism can really fail at, then inject that failure for real rather than assume the design holds.

## Context

Inspecting every connection/IPC/persistence path built GEN 1-15 (workflow steps 1-3) surfaced one real, serious finding before any test was written: `orbit-core::server::run`'s accept loop was single-threaded and synchronous (`for conn in listener.incoming() { handle_connection(conn, &state); }`, GEN 1's own deliberate ponytail choice, documented in the module's original doc comment as adequate "at GEN 1-4 CLI-invocation volume"), and `handle_connection` called `read_message`, which blocks on `BufRead::read_line` with **no timeout**. A client that connects and never finishes sending a request line — accidentally (a crashed CLI mid-write) or deliberately — blocks that read forever. Because the accept loop is synchronous, **every subsequent client is blocked too**: one hung connection is a full, real denial-of-service against Core, not a hypothetical one.

Everything else inspected was already real and adequate, not rebuilt: a malformed-but-complete request already gets an `Error` response with the server continuing to serve (GEN 1's own `malformed_request_gets_an_error_response_and_the_server_keeps_serving` test). `Config::load_or_default` already treats a corrupted `config.toml` as an explicit, propagated error rather than a silent default — Core refuses to start on corrupted config instead of guessing (GEN 1, `config.rs`'s own comment). Event loss (bounded ring buffer, dropped-count) has been real and tested since GEN 4 (ADR-011) — not revisited, no new evidence demanded it.

## Options considered (for the hung-connection fix)

**`set_recv_timeout`/`set_send_timeout` on the accepted connection** (tried, reverted). The obvious fix, and a real API (`interprocess::local_socket::traits::Stream`) — but verified against `interprocess` 2.4.3's own source (`os/windows/named_pipe/local_socket/stream.rs`) to be a hard `Err(Unsupported)`, unconditionally, on the Windows named-pipe backend this project actually runs on. Confirmed the moment the first version of this fix was tested: `cargo test` immediately timed out waiting for a legitimate client to be served, because the `let _ = conn.set_recv_timeout(...)` silently discarded the `Unsupported` error and the timeout was never actually applied.

**`set_nonblocking` + a hand-built deadline/poll loop** (tried, reverted). `set_nonblocking` genuinely *is* implemented for Windows named pipes (unlike the timeout setters) — so `orbit-ipc` grew `read_message_with_deadline`/`write_message_with_deadline`, polling `read_line`/`write` in a loop with a deadline. This looked correct and built cleanly, but real testing (the same discipline this project has used since GEN 5-11's ETW/WSL surprises) found it genuinely unreliable: running the full `orbit-core` test suite against it produced real, reproducible `BrokenPipe`/truncated-JSON failures across more than a dozen previously-solid tests, including ones untouched by this generation's own changes. Root cause, traced to the source: `interprocess`'s Windows nonblocking mode is implemented via the legacy `PIPE_NOWAIT` flag (`SetNamedPipeHandleState`) — a Windows mechanism Microsoft's own documentation has long described as kept only for backward compatibility, with well-known erratic behavior. Not a tuning problem (a longer poll interval, a different retry pattern) — the underlying primitive itself isn't safe to build a reliable deadline on, on this platform, via this crate. Both dead ends are recorded directly in `orbit-ipc/src/lib.rs` as a comment, not silently erased, so a future reader doesn't rediscover the same trap.

**Thread-per-connection** (chosen). Each accepted connection now runs `handle_connection` on its own spawned thread. A hung connection blocks only its own thread; every other connection is accepted and served immediately regardless. This directly supersedes GEN 1's own "no per-connection thread spawn... revisit when a client needs to hold a session open... or genuine concurrent load shows up" ponytail note — this generation's real evidence (a demonstrated denial-of-service, not a hypothetical) is exactly the kind of evidence that note asked for before revisiting the decision. Plain blocking `read_message`/`write_message` (GEN 1, unmodified) remain correct and reliable — the fix is concurrency, not the I/O primitives.

## Decision

`orbit-core::server::run` wraps `ServerState` in `Arc` and spawns one thread per accepted connection (`std::thread::spawn(move || handle_connection(conn, &state))`). `orbit-ipc`'s `read_message`/`write_message` are unchanged from GEN 1. The two deadline-based functions built and then abandoned are not present in the final code — removed entirely rather than left as unreliable dead code implying false safety, with the reasoning kept as a comment at their old location.

Three further real regression tests, `crates/orbit-core/tests/ipc_roundtrip.rs`:
- `a_hung_connection_that_never_sends_a_complete_line_does_not_block_other_clients` — opens an idle connection that never sends data, then confirms a second, legitimate `Ping` is still served promptly (5s bound — GEN 14 measured real round trips in the tens of microseconds, so this only fails on a real regression back to blocking behavior, not on legitimate variance).
- `a_corrupted_snapshot_file_is_an_error_response_not_a_crash` — overwrites a real saved snapshot's `.json` file with garbage bytes, confirms `SnapshotShow` and `SnapshotHistory` (GEN 15) both return `Error`, not a crash, and the server keeps serving afterward.
- `process_list_survives_a_real_burst_of_short_lived_processes` — real churn: a background thread spawns 30 real short-lived child processes while the main thread hammers `ProcessList` concurrently; asserts no failure under real pid churn (directive §29/roadmap's "process storms").

Real binary verification (workflow step 9), not simulated: a corrupted `config.toml` makes `orbit-core.exe` exit cleanly with a descriptive error and exit code 1 (no panic, no backtrace); an abrupt `taskkill /F` of a running Core followed by immediately starting a fresh `orbit-core.exe` on the same pipe name succeeds (the named pipe isn't left in a stuck state); 8 real concurrent `orbit.exe ping` invocations against one running Core all succeeded (real evidence the thread-per-connection fix works end to end, not just under the in-process test harness).

## Implementation

- `crates/orbit-core/src/server.rs` — `Arc<ServerState>`, `std::thread::spawn` per accepted connection; module doc comment rewritten to record the real finding and the two dead ends.
- `crates/orbit-ipc/src/lib.rs` — the abandoned deadline functions removed; a comment at their former location explains why, for a future reader.
- `crates/orbit-cli/src/main.rs` — untouched (reverted back to its pre-GEN-16 form after the same dead-end investigation; a one-shot CLI process hanging on a wedged Core is a real, but far lower-severity, limitation than a long-running service being knocked out for every client — see Limitations).
- `crates/orbit-core/tests/ipc_roundtrip.rs` — the three tests above.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 126 tests passing (123 before this generation + 3 new). The `orbit-core` integration suite (36 tests, including the 3 new ones) was run 4 times in immediate succession specifically to check for flakiness from the concurrency change — stable every time, ~1-3s total. Real binaries, all described above under Decision: corrupted-config clean exit, abrupt-kill-then-restart, 8 real concurrent CLI pings.

## Performance implications

A thread per connection costs real OS resources (stack + kernel thread object) for the duration of that one request-response cycle — for this project's actual usage pattern (a human running occasional CLI commands, or `orbit build` tracking one build), this is negligible; GEN 14 measured Core's own per-request CPU cost at ~0.092ms, several orders of magnitude below thread-spawn overhead mattering. Not benchmarked separately this generation — composing an existing, already-measured request-handling path with `std::thread::spawn` doesn't introduce a new steady-state cost worth a dedicated benchmark.

## Security implications

None beyond what was already true: no new privilege, no new attack surface (the named pipe's own access control is unchanged, `docs/threat-model.md`'s existing local-IPC boundary still applies). The residual availability limitation this fix does *not* close is named honestly under Limitations below, not glossed over.

## Failure modes

A connection that never sends a complete line ties up one thread indefinitely — bounded per hung connection, not per server, which is the actual fix this generation exists to make. A panic inside `handle_request` for one connection would previously have taken the whole (single-threaded) server down with it; with thread-per-connection, a panic there now unwinds only that connection's thread (Rust's default panic behavior in a spawned thread does not tear down the process) — a real, additional robustness improvement that fell out of the fix, not a separate feature built for its own sake.

## Alternatives rejected

See "Options considered" — both rejected alternatives are also recorded as comments at their original code locations, on purpose, so the investigation isn't lost to git history alone.

## Limitations

**No cap on total spawned threads.** A sustained flood of many simultaneous hung connections could still exhaust threads — a slower, harder-to-trigger variant of the original bug, not fully closed by this generation. Not fixed here: `docs/threat-model.md`'s existing boundary is that only local processes with access to the named-pipe namespace can connect at all (not a remote/network attacker), which is a real, if not absolute, mitigating factor; a connection cap or a bounded thread pool is a real, separate future addition if evidence ever shows this actually gets hit — not built speculatively now (directive §45). **CLI-side hang is real but unaddressed.** If Core itself were ever wedged (not demonstrated to happen in this project — no evidence found this generation of Core actually hanging mid-request), a CLI invocation waiting on its response would hang too; a one-shot, `Ctrl+C`-recoverable command is a materially smaller problem than a long-running service refusing every client, so this was judged not worth the same unreliable-on-Windows fix investigated and reverted above — named here rather than silently accepted. **No supervisor/auto-restart.** Nothing this generation found evidence of Core crashing during normal operation beyond the hung-connection case, which is fixed at its cause; a restart supervisor is real, unbuilt, speculative infrastructure directive §45 argues against building without evidence. **Windows-specific investigation.** The `PIPE_NOWAIT` finding is real and verified for this project's actual Windows target, not assumed to generalize — this ADR makes no claim about `interprocess`'s Unix-socket backend, which this project doesn't use.
