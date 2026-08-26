# GEN 16 Implementation Plan — Failure and Recovery

Roadmap (`CLAUDE.md` §32 GEN 16): "Test service crashes, Orbit crashes, event loss, IPC failures, process storms, restarts, corrupted local state. Milestone: Orbit remains safe and recoverable." Directive §29 (Failure Injection) + §35 (Verification Philosophy): identify the failure modes each prior generation actually introduced, inject them for real, fix what breaks.

## Inspection first (workflow step 1-3)

Read every connection/IPC/persistence code path built GEN 1-15 before writing a single test. Real finding, not assumed:

**`orbit-core::server::run`'s accept loop is single-threaded and synchronous** (`for conn in listener.incoming() { handle_connection(conn, &state); }`, no `thread::spawn`), and `handle_connection` calls `read_message`, which calls `BufRead::read_line` — a call with **no timeout**, verified against `interprocess` 2.4.3's actual API (`local_socket::traits::Stream::set_recv_timeout` exists and is real, checked directly against the crate's vendored source, not assumed). A client that connects and never sends a complete line (accidentally, or a hung/malicious process) blocks that `read_line` forever. Because the accept loop is synchronous, **every other client is blocked too** — a single hung connection is a full, real denial-of-service against Core. This is the headline finding this generation exists to catch (directive §29's whole point: inject the failure, don't just assume the design is fine because no one has hit it yet).

Existing coverage already real and adequate, not rebuilt: malformed-JSON-but-complete-line requests already get an `Error` response and the server keeps serving (`malformed_request_gets_an_error_response_and_the_server_keeps_serving`, `orbit-core/tests/ipc_roundtrip.rs`) — GEN 1's own test. `Config::load_or_default` already treats a corrupted `config.toml` as a real, explicit error (not a silent default) that propagates out of `main()` — Core refuses to start on corrupted config rather than guessing, already documented in `config.rs`'s own comment. Event loss (bounded ring buffer, dropped-count) already real and tested since GEN 4 (`overflow_evicts_oldest_and_counts_as_dropped_not_lost_silently`, ADR-011) — not revisited, no new evidence demands it.

## Scope this generation

1. **Fix the real hung-connection DoS.** `set_recv_timeout` on every accepted connection, Core-side (bounds how long Core will wait for a client to finish sending its request line) and symmetrically on the CLI side (bounds how long the CLI waits for Core's response, so a wedged Core doesn't hang a user's terminal forever either). Fixed constants, not `Config` fields — same "no dial nothing needs yet" restraint the existing `PidHistory`/`BuildTracker` capacities already use; revisit together if real usage ever needs one tuned independently.
2. **Real regression test for the DoS**: open an idle connection (connect, send nothing), confirm a second, legitimate connection's `Ping` still gets served within a bounded time — proving Core recovers instead of hanging forever.
3. **Corrupted on-disk snapshot file**: write real garbage bytes to a saved snapshot's `.json` file, confirm `SnapshotShow`/`SnapshotHistory` over real IPC return `Error`, not a crash, and Core keeps serving afterward.
4. **Process storm correctness**: real test — burst-spawn a real batch of short-lived child processes concurrently with `ProcessList`/`orbit_process::snapshot()` calls, confirm no panic and internally consistent results under real churn.
5. **Real binary verification** (workflow step 9): corrupted `config.toml` → `orbit-core.exe` exits cleanly (non-zero, no panic) rather than crashing ungracefully; an abrupt `taskkill` of Core followed by starting a fresh `orbit-core.exe` on the same pipe name succeeds (the named pipe isn't left "stuck") — this session has already done this dozens of times manually across GEN 5-15's verification rounds, so this is a real, already-demonstrated fact being explicitly re-confirmed and documented, not a new risk.

## Explicitly not built

- No supervisor/auto-restart process — no evidence yet that Core crashes in normal operation; nothing here found a real crash to recover from beyond the hung-connection case, which is fixed at the cause instead.
- No retry/backoff logic in the CLI — a clear, immediate error (already GEN 1's behavior) is more honest for a one-shot CLI command than silently retrying against a service that might really be down.
- No `Config`-tunable timeouts yet — see above.

## Files touched

- `crates/orbit-core/src/server.rs` — `set_recv_timeout` after accept.
- `crates/orbit-cli/src/main.rs` — `set_recv_timeout` after connect.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — hung-connection, corrupted-snapshot, process-storm tests.
- `docs/adr/019-failure-and-recovery.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [x] `cargo build --workspace` clean.
- [x] `cargo test --workspace` passes (126 tests, up from 123), including the new hung-connection/corrupted-snapshot/process-storm tests. Integration suite re-run 4x to check for concurrency-introduced flakiness — stable.
- [x] Real binaries: corrupted config exits cleanly (exit code 1, no panic); Core restart after `taskkill` succeeds immediately; 8 real concurrent CLI pings against one Core all succeeded.
- [x] ADR-019 written — including the real dead end (`set_recv_timeout`, then `set_nonblocking`+poll, both tried and reverted with evidence) before landing on thread-per-connection.
- [x] Status docs updated.

## What actually shipped vs. the plan

The plan's step 1 ("`set_recv_timeout`... Core-side and symmetrically... CLI") did not survive contact with real testing — see ADR-019's Options Considered. `interprocess` 2.4.3's Windows named-pipe backend hard-rejects that API, and the fallback (`set_nonblocking` + manual deadline polling) was built, then found genuinely unreliable (real `BrokenPipe`/truncated-JSON failures under the actual test suite, traced to the legacy `PIPE_NOWAIT` flag). The real fix that shipped is thread-per-connection on the server side, with the CLI left unchanged. This is the workflow doing its job: a plan written before implementation is a hypothesis, not a guarantee — verification-before-completion caught the hypothesis being wrong twice before landing on what actually works.
