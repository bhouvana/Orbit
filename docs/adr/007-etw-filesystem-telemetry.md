# ADR-007 — ETW Filesystem Telemetry, and the ETW-vs-Minifilter Decision (GEN 6)

Status: accepted
Generation: GEN 6
Date: 2026-08-25

## Problem

GEN 5 gave Orbit live process telemetry. Filesystem activity is the other half of directive §22/§32 GEN 6: "attribute filesystem activity to processes/workspaces with controlled overhead." `docs/windows-mechanisms.md` §2 deferred the kernel-vs-ETW choice explicitly, pending measurement: "no one has measured whether ETW's `Kernel-File` provider drops events or loses attribution fidelity under the I/O rates Orbit actually needs to handle... GEN 6 must run that measurement first." This ADR is that measurement, and the decision it produces.

## Context

`docs/repo-structure.md` never pre-committed a crate for the ETW-only path (only `kernel/orbit-fltmgr` for the conditional driver path), so this extends `orbit-etw` — already "Windows ETW consumption," not process-specific by name — rather than creating an unplanned crate. `docs/gen0-lab-status.md` confirms the WDK isn't installed and isn't triggered until this exact measurement concludes a minifilter is justified. ADR-006 established the pattern this ADR follows: pick a documented mechanism, verify it against a real elevated session, let real evidence — not assumption — drive the write-up.

## Options considered — three real attempts, in the order they were actually tried

**1. Classic MOF "FileIo" provider** (GUID `90cbdc39-4a3e-11d1-84f4-0000f80464e3`), `windows-mechanisms.md` §2's original pick, mirroring ADR-006's classic Process provider choice for symmetry. `DISK_FILE_IO_PROVIDER` (`EVENT_TRACE_FLAG_DISK_FILE_IO`) — the flag the [FileIo class docs](https://learn.microsoft.com/en-us/windows/win32/etw/fileio) say is the base requirement — delivered **zero events of any kind**, verified twice: once across a full `cargo build` (dozens of crates compiled from a clean `target/`), once against an isolated, deliberate `Out-File`/`Remove-Item` pair. Not a buffer problem — a diagnostic catch-all (`FileEventKind::Other`, surfacing any opcode the code didn't otherwise interpret) confirmed literally nothing arrived. Rejected: doesn't work as documented, at least via this consumption path, on this Windows build.

**2. Classic provider, `FILE_IO_PROVIDER` added** (`EVENT_TRACE_FLAG_FILE_IO`) — testing whether that was the missing flag. It fires, but delivers `FileIo_OpEnd` (opcode 76) for **every file I/O completion on the machine**, regardless of process: 29,282 events for the same one-file test, 28,258 dropped before they could be read. `OpEnd` correlates to a prior operation via an IRP pointer, not a filename — pure noise for attribution purposes even where it isn't dropped. Rejected.

**3. Modern manifest-based "Microsoft-Windows-Kernel-File" provider** (GUID `edd08927-9cc4-4e65-b970-c2560fb5c289`, verified against the [published manifest](https://github.com/repnz/etw-providers-docs/blob/master/Manifests-Win10-18990/Microsoft-Windows-Kernel-File.xml)), via `UserTrace` + `Provider::by_guid` — the same pattern `ferrisetw`'s own test suite (`tests/file_trace.rs`) uses for `Microsoft-Windows-Kernel-Process`. First cut, unfiltered: real `Create`(12)/`SetDelete`(18) events appeared with correct PIDs and (for Create) real filenames — the mechanism works — but so did enormous volume of unrelated per-handle lifecycle events (Cleanup/13, Close/14, QueryInfo/22, SetInfo/24, ...) from ordinary desktop activity; a single PowerShell session loading its own module manifests alone generated tens of thousands of events. Also discovered `SetDelete`(18) carries no filename field at all — the event that actually has one is a different event, `DeletePath`(26), in a differently-named field (`FilePath`, not `FileName`). Refined, not rejected — see Decision.

## Decision

**`orbit-etw::run_file_trace` uses the modern `Microsoft-Windows-Kernel-File` manifest provider, keyword-filtered to `KERNEL_FILE_KEYWORD_CREATE` (`0x80`) and `KERNEL_FILE_KEYWORD_DELETE_PATH` (`0x400`) via `ProviderBuilder::any` (`MatchAnyKeyword`)**, mapping event ID 12 (`Create`, field `FileName`) to `FileEventKind::Created` and event ID 26 (`DeletePath`, field `FilePath`) to `FileEventKind::Deleted`. This is the third mechanism tried and the second refinement of it — both changes forced by real elevated evidence, not chosen up front.

**The ETW-vs-minifilter call this ADR exists to make: ETW is sufficient. No minifilter is justified by the evidence gathered.** The final elevated measurement (see Verification) showed the mechanism delivering correct, attributed create/delete events at **under 1% measured CPU overhead** for both the process and file traces combined, even while absorbing a genuine high-volume burst of unrelated system activity. The problem that measurement *did* surface — event-bus capacity being exceeded by system-wide (not workspace-scoped) file-creation volume — is a scoping/tuning problem solvable entirely in user mode (PID filtering against GEN 3's process graph, a larger buffer, or narrowing observation to a workspace's own processes), not evidence that ETW itself is insufficient or that kernel-level interception is required. This directly answers `windows-mechanisms.md` §2's open question with real data instead of extending the deferral.

## Implementation

- `crates/orbit-etw/src/lib.rs` — `FileEventKind`, `FileTraceEvent`, `FileTrace`, `run_file_trace()`, `to_file_event()`, `FILE_TRACE_KEYWORDS`, `KERNEL_FILE_PROVIDER_GUID`.
- `crates/orbit-core/src/server.rs` — `ServerState` (introduced this generation — five-plus loose parameters through `handle_connection`/`handle_request` was the signal to stop threading primitives); starts the file trace alongside the process trace, independently, in `run`.
- `crates/orbit-ipc/src/lib.rs` — `Status` gains `etw_file_active` (alongside the GEN 5 field, renamed `etw_process_active` for symmetry) and `cpu_time_ms` (via `orbit_process::self_cpu_time_ms`, `GetProcessTimes` on Core's own process — a real, if modest, overhead instrument that didn't need GEN 14's benchmark lab to produce the number this ADR relies on).
- `crates/orbit-cli/src/main.rs` — `orbit status` reports `etw.file=`/`cpu_time=`.

## Verification

**Real elevated measurement, four rounds, each one either confirming or correcting the previous round's hypothesis — not assumed to work from documentation alone:**

1. Classic `DISK_FILE_IO_PROVIDER` alone, full `cargo build`: zero file events. `etw.process=active`, `etw.file=active` (no error), 0 file events regardless.
2. Classic provider + `FILE_IO_PROVIDER`, isolated `Out-File`/`Remove-Item`: `received=29282 dropped=28258`, all `etw.file_other` opcode 76.
3. Modern provider, unfiltered, isolated test: real `etw.file_created` for the exact test file (`...\Python\Orbit\etw-diag-test.txt`) with correct pid, plus a `etw.file_deleted` with no filename and an adjacent `etw.file_other opcode=26` that (on inspection of the manifest) turned out to be the *real* delete-with-path event under a different ID.
4. Modern provider, keyword-filtered to Create+DeletePath, final round: isolated test clean in principle (no `Other` noise); the same-session broader read showed `received=10782 dropped=9758` from **unrelated background Windows activity** (NGEN native-image compilation for `powershell.exe`'s own assemblies, Windows catalog/`catroot` verification) — genuine system-wide file creation, not test artifacts. Immediately followed by `orbit status`: `uptime=83s cpu_time=608ms` (≈0.73% average CPU across Core's whole lifetime, covering both traces plus IPC serving), and unchanged (`608ms`) two seconds later despite the burst still in progress — the observation cost itself is low even when the *volume* being observed is high.

`cargo test --workspace`: 39 tests, unaffected by any of the above (no unit test could exercise a live elevated trace) but confirming the code compiles and the graceful-degradation contract holds unelevated at every stage — verified by this agent directly after each code change, before handing back to the user for the next elevated round.

## Performance implications

**Measured, not estimated:** ~0.73% average CPU (608ms / 83s) across both ETW traces combined, during a real burst of ~10,800 file-creation events in a few seconds plus ongoing process churn. This is the first real overhead number this project has for any ETW subsystem — ADR-006 (GEN 5) explicitly deferred this to GEN 14's benchmark lab; `self_cpu_time_ms` (this generation) turned out to be enough to get a real, if informal, single-trial number sooner than that. **Buffer capacity, not CPU, is the actual constraint**: the default 1024-entry event bus (ADR-011) was overwhelmed (90%+ drop rate) by system-wide file-creation volume unrelated to any workspace — expected and correctly *visible* (§12's loss-detection design working exactly as intended), but not yet *tuned* for this subsystem's real-world volume. Not a rigorous, repeated-trial, multi-workload benchmark — GEN 14's job, explicitly not claimed here.

## Security implications

No new trust boundary beyond ADR-006/`docs/threat-model.md`'s existing "Core ↔ Windows" boundary — this is one more kernel-adjacent ETW consumer under the same elevation requirement, not a new privileged surface. File paths are captured unredacted, same precedent as GEN 3's `orbit ps` exposing unredacted image paths — paths can leak project/company structure (directive §31's Assets section already flags this class of exposure generally) but don't carry the acute secret-in-string risk directive already singled out command lines for (ADR-006's `command_line` omission). No filename content beyond the path itself is captured — no file contents, ever, matching directive §31 explicitly.

## Failure modes

`run_file_trace` failing (not elevated) → `etw.file_unavailable` event, `etw_file_active: false`, Core continues normally — same contract as the process trace, verified unelevated by this agent after every code change in this generation. A record whose schema doesn't parse or lacks the expected field → `None`/graceful skip, same "one bad element doesn't take the operation down" pattern as every prior generation. **Newly discovered, real, not hypothetical:** under sustained high file-creation volume, the shared event bus fills and starts evicting — including potentially evicting the very file-attribution events a query is looking for — well before `dropped` reaches an alarming-looking fraction of `received`; a caller must read `stats.dropped` and treat a live "is this feature working" check with real skepticism if it's non-zero, not just check `etw_file_active`.

## Alternatives rejected

See "Options considered" — three real attempts, not a padded list.

## Limitations

**The core open item, stated plainly:** the file trace is system-wide, not workspace-scoped. It observes every process's file creates/deletes, not just processes belonging to a workspace Orbit cares about — directive §22's actual ask ("attribute filesystem activity to processes/workspaces") is only half satisfied: attribution to a *process* works (real PID, verified); scoping to a *workspace* doesn't happen yet. Two documented paths forward, neither built here: (a) PID-filter the ETW session itself against GEN 3's process graph — `ferrisetw` exposes `EventFilter::ByPids`, but the crate's own test suite documents it as having "known limitations," unverified here; (b) let everything through and filter client-side the way `orbit ps`'s `for_workspace` already does for process snapshots, at the cost of the CPU/bus-capacity overhead of processing events that get discarded anyway. Either is real, scoped follow-up work, not GEN 6's smallest useful slice. The default 1024-entry buffer capacity (ADR-011) is demonstrably too small for unscoped system-wide file-creation volume — revisit once (a) or (b) exists and the *actually relevant* volume (a workspace's own processes only) can be measured instead of the whole machine's. No Read/Write volume, no rename tracking (`KERNEL_FILE_KEYWORD_RENAME_SETLINK_PATH` exists, unused) — create/delete only, matching the milestone's minimum bar. This is a single measurement session's evidence, not a rigorous repeated-trial benchmark (see Performance implications) — the ETW-vs-minifilter conclusion is sound on the evidence gathered, but a materially different workload (e.g. `node_modules` install generating tens of thousands of *workspace-relevant* file operations per second, the exact scenario `windows-mechanisms.md` §2 named) hasn't been tested and could in principle change the picture; revisit if it does.
