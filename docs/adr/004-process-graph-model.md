# ADR-004 — Process Graph Model (GEN 3)

Status: accepted
Generation: GEN 3
Date: 2026-08-25

## Problem

GEN 2 gave Orbit a static view of a workspace (which ecosystems live at a root). Directive §19/§32 GEN 3 requires the dynamic counterpart: process discovery, parent/child relationships, lifecycle, resource accounting, and workspace association — the foundation later generations (event correlation, GEN 8; diagnostics, GEN 12) attribute activity to.

## Context

`docs/repo-structure.md` (GEN 0) pre-committed `crates/orbit-process` for this. Directive §9 requires real, documented Windows mechanisms — no invented APIs, no undocumented behavior. Directive §10 says GEN 3 is explicitly *not* the kernel-driver phase; nothing here needed kernel mode. ADR-001–003 established the crate-boundary pattern (`orbit-ipc` owns wire types, doesn't depend on domain crates; `orbit-core` maps domain → wire) this generation reuses rather than re-deciding.

## Options considered

- **`sysinfo` crate (cross-platform process abstraction).** Rejected: it hides which Windows mechanism is actually gathering each field behind a portability layer, which cuts against a project whose stated bar (§48) is "would a senior Windows systems engineer understand exactly how this works and fails." A directly-called, documented Win32 API is more defensible here than a cross-platform wrapper, and Orbit has no cross-platform requirement to justify the abstraction cost.
- **Raw FFI structs hand-written against the SDK headers.** Rejected: workflow step 7 is explicit — "never a hand-rolled reimplementation of what one already does correctly... unless a real reason forces it." The official `windows` crate (Microsoft-maintained, mirrors the SDK headers exactly, used elsewhere in the Rust-for-Windows ecosystem) is the established dependency that solves "call this Win32 API safely," not a reinvention of it.
- **ETW-based process tracing (`Microsoft-Windows-Kernel-Process` provider).** Rejected for now: that's GEN 5's subsystem (directive's roadmap puts ETW integration after the process graph exists, not before) and pulls in a live tracing session for what GEN 3 only needs as a point-in-time query. Revisit when a start/exit *event stream* is actually wanted (GEN 4/5), not a snapshot.
- **CWD-based workspace association via reading another process's PEB (`NtQueryInformationProcess` + remote memory read).** Rejected: `PEB.ProcessParameters.CurrentDirectory` offsets are undocumented implementation detail, not a stable public contract — directive §9's "never hallucinate undocumented behavior" rules it out without a much stronger justification than GEN 3 has. A documented, if weaker, heuristic was chosen instead (see Decision).
- **Toolhelp snapshot (`CreateToolhelp32Snapshot`/`Process32FirstW/NextW`) for discovery, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW`/`K32GetProcessMemoryInfo` for best-effort enrichment, executable-path-containment for workspace association.** Chosen — all three are documented, stable Win32 mechanisms, called through the official `windows` crate bindings, each verified against current Microsoft Rust-for-Windows documentation before use (workflow step 2) rather than assumed from memory.

## Decision

`orbit-process` (new crate, one dependency: `windows = "0.62"` with the `Win32_Foundation`/`Win32_System_Diagnostics_ToolHelp`/`Win32_System_Threading`/`Win32_System_ProcessStatus` features) exposes `snapshot() -> windows::core::Result<ProcessGraph>`. `ProcessGraph { processes: Vec<Process> }`; `Process { pid, ppid, name, image_path: Option<PathBuf>, working_set_bytes: Option<u64>, thread_count }`. `ProcessGraph::children_of(pid)` filters by `ppid`; `ProcessGraph::for_workspace(root)` filters by canonicalized image-path containment.

Only a failure of `CreateToolhelp32Snapshot` itself is an `Err` — a single process that can't be opened for enrichment (protected process, another user's session, exited between snapshot and `OpenProcess`) degrades that process's `image_path`/`working_set_bytes` to `None` rather than failing the whole scan. This mirrors the "one bad element doesn't take down the whole operation" pattern GEN 1/2 already established for IPC and discovery.

Exposed through IPC using the same pattern as GEN 2's `WorkspaceDiscover`: `RequestBody::ProcessList { workspace: Option<String> }` / `ResponseBody::ProcessList { processes: Vec<ProcessInfo> }`, `ProcessInfo` a flat wire DTO (`orbit-ipc` still doesn't depend on `orbit-process`). `PROTOCOL_VERSION` stayed at 1 — additive variants again, same reasoning as ADR-003.

## Implementation

- `crates/orbit-process/src/lib.rs` — `Process`, `ProcessGraph`, `snapshot()`, `enrich()`, `query_image_path()`, `query_working_set()`, `for_workspace()`/`children_of()`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::ProcessList`, `ResponseBody::ProcessList`, `ProcessInfo`.
- `crates/orbit-core/src/server.rs::handle_request` — new match arm, maps `orbit_process::ProcessGraph` (optionally filtered) onto the wire type.
- `crates/orbit-cli/src/main.rs` — `orbit ps [workspace-path]` command.

## Verification

`cargo test --workspace`: 6 new unit tests in `orbit-process` (this process appears in its own snapshot; a process can always enrich itself, since `OpenProcess` on your own pid never fails; `children_of` finds this process under its real parent, skipped defensively if the parent already exited by test time — the exact §36 "parent may be gone" case, not a bug; `for_workspace` matches this process's own exe directory; `for_workspace` with a nonexistent root yields no match, not a panic; `decode_wchar` null-termination) + 2 new IPC integration tests (`ProcessList` over a real round-trip includes the test process itself; a bogus workspace path degrades to an empty list, not an `Error` response — the adversarial case directive §35/workflow step 8 requires). 30 tests total, all pass. Also manually verified against the compiled binaries: `orbit-core.exe` + `orbit.exe ps` listed real system processes (`System`, `csrss.exe`, `wininit.exe`, ...) with correct pid/ppid/thread counts; `orbit.exe ps <repo>\target\debug` correctly narrowed to exactly `orbit-core.exe` and `orbit.exe`, with real working-set figures for both (self-enrichment, same-user processes).

One real bug caught during verification, not just claimed fixed: the first `for_workspace` implementation compared a canonicalized root against a *non*-canonicalized image path — on Windows, `canonicalize()` adds the `\\?\` verbatim-path prefix, so `starts_with` silently never matched anything. Caught by `for_workspace_finds_this_process_under_its_own_exe_directory` failing on a real run (not assumed to pass), fixed by canonicalizing both sides through the same function before comparing.

## Performance implications

Not benchmarked. `snapshot()` does one Toolhelp pass plus one `OpenProcess`+two-query round trip per process — on a normal developer machine (a few hundred processes) this is a handful of milliseconds, but that's an estimate, not a measurement. Worth a real number once GEN 14 (Performance Lab) exists, especially since `enrich()` is currently unconditional (every process gets opened, even ones the caller will filter out afterward in `for_workspace`) — an obvious future optimization (snapshot first, enrich only the filtered subset) that isn't worth the complexity at today's process counts.

## Security implications

No new trust boundary beyond what ADR-002 already covers for IPC. `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` is the minimal access right and relies entirely on the OS's own access control — Orbit does not run elevated, does not touch another user's process, and a denied `OpenProcess` is treated as expected data (`None`), not bypassed or retried with broader rights. The workspace-path string arriving over IPC is only ever used for path comparison (`canonicalize`, `starts_with`) — never passed to a shell or used to construct a command, so there's no injection surface from it.

## Failure modes

`CreateToolhelp32Snapshot` failure (rare — documented to fail only under extreme resource exhaustion) → `Err` → IPC `Error` response. Any single process's enrichment failing (`OpenProcess` denied, process exited mid-scan) → that process's optional fields become `None`, scan continues. A `workspace` filter path that doesn't exist or matches nothing → an empty `ProcessList`, not an error — verified via the IPC integration test, matching how GEN 2's `discover` treats an unrecognized directory as a valid empty result rather than a failure.

## Alternatives rejected

See "Options considered."

## Limitations

Workspace association is a heuristic (executable path under the workspace root), not "process launched from/for this workspace" — a globally-installed toolchain binary invoked against a workspace's files won't be attributed to it; true CWD-based association needs GEN 5's ETW integration or a documented replacement for the PEB read this ADR explicitly avoided. No CPU accounting — only instantaneous working-set memory; CPU needs a sampling interval this generation doesn't have infrastructure for yet. No live start/exit events — `snapshot()` is a point-in-time query, called fresh each `orbit ps` invocation; a real event stream is GEN 4/5. Every process in the snapshot is enrichment-attempted regardless of whether a `workspace` filter will later discard it — wasted `OpenProcess` calls at scale, unmeasured, flagged above for GEN 14.
