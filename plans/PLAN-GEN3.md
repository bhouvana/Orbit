# GEN 3 Implementation Plan — Process Graph

Scope per roadmap (`CLAUDE.md` §32 GEN 3) and `docs/repo-structure.md`: process discovery, parent/child relationships, lifecycle, resource accounting, workspace association. `orbit-process` is the crate `docs/repo-structure.md` pre-committed for this.

## Scope (this generation only)

- Point-in-time process snapshot via `CreateToolhelp32Snapshot` (pid, ppid, exe name, thread count) — the documented Win32 mechanism, called through the official `windows` crate bindings (not raw FFI, not a wrapper crate that hides which Windows API is actually doing the work).
- Best-effort enrichment per process — full image path (`QueryFullProcessImageNameW`) and working set (`K32GetProcessMemoryInfo`) — via `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`. A process this user can't open (protected, another session) degrades to `None` fields, never aborts the scan.
- Parent/child queries (`children_of`) over the snapshot.
- Workspace association via a path-containment heuristic (`for_workspace`): a process whose executable lives under a workspace root. Documented as a heuristic with a real limitation (see ADR-004), not "processes launched from this workspace."
- Exposed through the existing IPC pattern: `RequestBody::ProcessList { workspace: Option<String> }` / `ResponseBody::ProcessList`, new `orbit ps [workspace-path]` CLI command.

## Explicitly deferred

- Start/exit event stream ("lifecycle" as *events*, not snapshot-time state) — GEN 4 (Event System) owns that; this crate only answers "what's running right now."
- CPU% accounting — needs two time-spaced samples and a refresh loop, not a single snapshot; revisit alongside GEN 4's event bus or GEN 14's Performance Lab.
- True CWD-based workspace association — would require reading another process's PEB (undocumented territory, directive §9 rules it out without stronger justification).
- Cross-session/elevated enrichment (`PROCESS_QUERY_INFORMATION` + admin) for processes this user can't open — no measured need yet.

## Files touched

- `crates/orbit-process/` (new crate) — `Cargo.toml` (`windows` crate, Win32 Foundation/ToolHelp/Threading/ProcessStatus features), `src/lib.rs`: `Process`, `ProcessGraph`, `snapshot()`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::ProcessList`, `ResponseBody::ProcessList`, `ProcessInfo`.
- `crates/orbit-core/Cargo.toml` — depend on `orbit-process`.
- `crates/orbit-core/src/server.rs` — handle the new request.
- `crates/orbit-cli/src/main.rs` — `orbit ps [workspace-path]` command.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — end-to-end process-list tests (happy path + bogus-workspace-path degrades to empty, not an error).
- `Cargo.toml` (workspace) — add member.
- `docs/adr/004-process-graph-model.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md` Current Status, `README.md` — updated at the end.

## Exit criteria

- [x] `orbit-process` unit tests cover: snapshot includes this process, self-enrichment always succeeds, `children_of` finds this process under its parent, `for_workspace` matches this process's own exe directory, `for_workspace` with a bogus root yields no match, `decode_wchar` null-termination.
- [x] `cargo test --workspace` passes, including the adversarial IPC case (bogus workspace path → empty list, not `Error`).
- [x] Real binaries: `orbit-core.exe` + `orbit.exe ps` and `orbit.exe ps <path>` against this repo's `target/debug`, manually verified.
- [x] ADR-004 written after the above, describing what was actually built.
- [x] Status docs updated.
