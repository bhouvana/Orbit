# GEN 6 Implementation Plan — Filesystem Observability

Scope per roadmap (`CLAUDE.md` §32 GEN 6) and `docs/windows-mechanisms.md` §2: only now evaluate whether a kernel filesystem component is necessary (ETW-only vs. filter vs. hybrid, selected on evidence). Milestone: attribute filesystem activity to processes/workspaces with controlled overhead. No pre-committed crate for the ETW-only path in `docs/repo-structure.md` — it only named `kernel/orbit-fltmgr` for the conditional driver path — so this extends `orbit-etw` (already "Windows ETW consumption," not process-specific by name) instead of creating an unplanned crate.

## Scope (this generation only)

- Live file create/delete observation. Started with the classic `FileIo` kernel MOF provider (`EVENT_TRACE_FLAG_DISK_FILE_IO`), same `ferrisetw` pattern as GEN 5's process trace — abandoned on real evidence and replaced with the modern `Microsoft-Windows-Kernel-File` manifest provider, keyword-filtered. See ADR-007 for the full course correction.
- Reuse GEN 4's event bus (`received`/`dropped`/`buffered`) as the loss-rate measurement instrument — no bespoke measurement tooling needed, it already tracks exactly what `windows-mechanisms.md` §6 asks for.
- A real, if modest, CPU-overhead instrument: `orbit_process::self_cpu_time_ms()` (`GetProcessTimes` on Core's own process), surfaced on `Status`, so two reads bracketing a workload give a real before/after number without needing GEN 14's benchmark lab.
- The actual measurement run, and the ETW-vs-minifilter decision it produces — done in collaboration with the user the same way GEN 5's elevated verification was (this agent isn't elevated in this session).

## Explicitly deferred

- `FileIo_ReadWrite` (Read/Write volume) — those events only carry a `FileObject` key, not a filename; using them needs a `FileObject → FileName` join table this generation doesn't build. Create/Delete alone already answers "attribute filesystem activity to processes."
- A rigorous, repeated-trial, multi-workload benchmark — GEN 14's job. This generation's measurement is one real trial, honestly scoped as such, not presented as a permanent verdict.
- Any actual kernel minifilter code — only opens if the measurement's evidence says ETW is insufficient, which is not assumed going in.

## Files touched

- `crates/orbit-etw/src/lib.rs` — `FileEventKind`, `FileTraceEvent`, `FileTrace`, `run_file_trace()`, `to_file_event()`.
- `crates/orbit-process/src/lib.rs` — `self_cpu_time_ms()`.
- `crates/orbit-ipc/src/lib.rs` — `Status` renames `etw_active` → `etw_process_active`, adds `etw_file_active` and `cpu_time_ms` (all `#[serde(default)]`).
- `crates/orbit-core/src/server.rs` — new `ServerState` struct (six loose parameters through two functions was the signal to stop threading primitives and pass one `&`-borrowed struct instead); starts the file trace alongside the process trace, independently.
- `crates/orbit-cli/src/main.rs` — `status` output shows both `etw.process=`/`etw.file=` and `cpu_time=`.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — extended adversarial test covers both traces' unavailability and `cpu_time_ms` presence.
- `docs/adr/007-etw-filesystem-telemetry.md` (new, written after verification — including the real measurement once run).
- `docs/windows-mechanisms.md` §2, `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [x] `orbit-etw` file-trace code compiles against the real `ferrisetw` API (built standalone before wiring in, same discipline as GEN 5).
- [x] `cargo test --workspace` passes — 39 tests, including the extended unelevated adversarial case.
- [x] Real binaries, unelevated: both traces degrade gracefully, `cpu_time_ms` present. Real (unplanned) finding: `taskkill /F`-killing Core leaks the kernel trace session (`logman query -ets` showed `OrbitProcessTrace` still `Running` after the process was gone) — a concrete instance of ADR-001's already-documented "no graceful shutdown" limitation, now with evidence of what it actually costs.
- [x] Elevated measurement, four real rounds (user): classic provider abandoned (zero events, then noise-only), modern provider adopted, keyword-filtered after real volume evidence. Final round: correctly attributed `Created`/`Deleted` events with real filenames/PIDs, `received=10782 dropped=9758` from genuine unrelated background Windows activity, `cpu_time=608ms` over `uptime=83s` (~0.73% CPU across both traces).
- [x] ADR-007 finalized with that evidence — ETW is sufficient, no minifilter justified; workspace-scoping and buffer sizing are the honest open follow-ups.
- [x] Status docs updated.
