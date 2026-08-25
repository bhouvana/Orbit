# GEN 5 Implementation Plan — Windows Telemetry (ETW)

Scope per roadmap (`CLAUDE.md` §32 GEN 5) and `docs/repo-structure.md`: ETW integration for process telemetry, preferring documented Windows facilities. Milestone: observe real developer activity with measured overhead. `orbit-etw` is the crate `docs/repo-structure.md` pre-committed for this.

## Scope (this generation only)

- Live process start/exit observation via the classic "Process" kernel MOF provider (`EVENT_TRACE_FLAG_PROCESS`), consumed through `ferrisetw` — process telemetry only, the one subsystem `docs/windows-mechanisms.md` §1 already researched and decided on at GEN 0 (filesystem/network ETW are GEN 6/7, gated on their own measurement plans, not opened here).
- Graceful degradation: Core must start and serve every other request whether or not the trace can start. Verified for real in this dev environment, which is unelevated.
- `etw_active` surfaced on `Status`; `etw.*` events flow into the GEN 4 event bus like every other subsystem's events.
- Explicit redaction decision: no `CommandLine` field captured, even though the MOF schema offers one — `docs/threat-model.md`'s GEN 0 mitigation ("default to not capturing... unless a workspace explicitly opts in") applied directly, not deferred.

## Explicitly deferred

- Filesystem/network ETW (`Kernel-File`, `TCPIP`/`AFD`) — GEN 6/7, each with its own measurement-first gate already documented.
- Correlating ETW process events with GEN 3's snapshot or GEN 2's workspace graph — GEN 8 (Workspace Correlation).
- Measured overhead numbers (CPU/memory cost of running the trace) — the roadmap's own GEN 5 milestone says "measured overhead" but a real benchmark needs GEN 14's lab infrastructure to be meaningful, not a one-off number in an ADR; flagged, not silently skipped.
- Elevated-path verification by this agent — this dev environment is not running as Administrator, and Claude did not self-elevate; the user verified the elevated path directly afterward (see ADR-006).

## Files touched

- `crates/orbit-etw/` (new crate) — `Cargo.toml` (`ferrisetw`), `src/lib.rs`: `ProcessEventKind`, `ProcessTraceEvent`, `ProcessTrace`, `run_process_trace()`.
- `crates/orbit-ipc/src/lib.rs` — `Status` gains `etw_active: bool` (`#[serde(default)]`).
- `crates/orbit-core/Cargo.toml` — depend on `orbit-etw`.
- `crates/orbit-core/src/server.rs` — `Arc<EventBus>` (genuinely shared across threads for the first time — the ETW callback thread and the accept loop), start the trace in `run`, emit `etw.started`/`etw.unavailable`/`etw.process_*`.
- `crates/orbit-cli/src/main.rs` — `status` output shows `etw=...`.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — real adversarial-path test (unelevated → `etw_active: false`, `etw.unavailable` recorded, Core keeps serving).
- `Cargo.toml` (workspace) — add member.
- `docs/adr/006-etw-process-telemetry.md` (new, written after verification).
- `docs/windows-mechanisms.md` §1 — implementation-time refinement note (classic MOF provider vs. the modern manifest GUID originally named).
- `docs/threat-model.md` — mark the "Core ↔ Windows" boundary as now implemented, not just anticipated.
- `docs/adr/README.md`, `CLAUDE.md` Current Status, `README.md` — updated at the end.

## Exit criteria

- [x] `orbit-etw` compiles against the real `ferrisetw` 1.2.0 API (verified by building the crate standalone before wiring it in — two real API mismatches caught this way: no `stop_if_exist` in the published version, and `add_callback` requires `Send + Sync`, not just `Send`).
- [x] `cargo test --workspace` passes, including the real (not simulated) unelevated-degradation path.
- [x] Real binaries: `orbit-core.exe` unelevated stays up and serves `status`/`events` correctly; `events` shows the real OS `Access is denied` error, not a crash.
- [x] Elevated path verified by the user: `etw=active`, real `etw.process_started`/`etw.process_exited` pairs with correct pid/ppid, `dropped=0` at 472 events.
- [x] ADR-006 written after the above, describing what was actually built.
- [x] Status docs updated.
