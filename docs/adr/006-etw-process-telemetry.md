# ADR-006 — ETW Process Telemetry (GEN 5)

Status: accepted
Generation: GEN 5
Date: 2026-08-25

## Problem

GEN 3 gave Orbit a point-in-time process snapshot; GEN 4 gave it an event bus. Neither knows when a process actually starts or exits — `orbit ps` only sees what's running at the instant it's called. Directive §32 GEN 5 requires real ETW-based Windows telemetry, "preferring documented Windows facilities," with the milestone "observe real developer activity with measured overhead."

## Context

`docs/windows-mechanisms.md` §1 (written at GEN 0) already made the kernel-vs-user-space call for process lifecycle: **user-mode ETW, not a kernel callback** (`PsSetCreateProcessNotifyRoutineEx` was rejected — Orbit needs to observe, not veto, process creation). That decision isn't re-litigated here. What GEN 0 could not yet know is the implementation-level detail of *which* ETW provider a real, well-established Rust consumption library makes easiest to use correctly — see Decision below for the refinement this ADR makes to that document. `docs/threat-model.md`'s "Core ↔ Windows" section anticipated this boundary at GEN 0: elevation requirement (`SeSystemProfilePrivilege`), redaction guidance for command lines, and "bound buffers, drop with visibility" (already satisfied by GEN 4's bus). This ADR is where that anticipated boundary becomes real code.

## Options considered

- **Hand-rolled `StartTrace`/`OpenTrace`/`ProcessTrace` + TDH property parsing via the `windows` crate directly**, the same approach GEN 3 used for Toolhelp. Rejected: ETW consumption is a materially bigger undertaking than GEN 3's handful of Toolhelp calls — variable-length `EVENT_TRACE_PROPERTIES` buffers with trailing session-name/log-file strings, callback marshaling through a C function pointer and context pointer, TDH schema decoding for MOF vs. manifest-based providers. Workflow step 7 explicitly carves out exactly this case: reach for a well-established crate instead of reimplementing what it already does correctly.
- **`ferrisetw`** (an established Rust ETW consumer crate, modeled on Microsoft's own C++ KrabsETW). Chosen — see Decision.
- **The modern manifest-based `Microsoft-Windows-Kernel-Process` provider** (GUID `22FB2CD6-0E7B-422B-A0C7-2FAD1FD0E716`), which is what `docs/windows-mechanisms.md` §1 named at GEN 0. Available in principle (any manifest provider can be enabled on a normal `EnableTraceEx2` session), but `ferrisetw`'s own ergonomic `KernelTrace` builder and its own real, working example (`examples/kernel_trace.rs` in the crate's repository) are built around the classic MOF kernel providers (`kernel_providers::PROCESS_PROVIDER`, GUID `3d6fa8d0-fe05-11d0-9dda-00c04fd7ba7c`, enabled via `EVENT_TRACE_FLAG_PROCESS`) instead. Using the modern GUID would mean going around `KernelTrace` to a lower-level manifest-provider API path in the same crate, un-exercised by that crate's own examples — more risk, for a mechanism that observes the exact same underlying kernel instrumentation point either way (both ultimately come from the same process-notify infrastructure `windows-mechanisms.md` §1 already reasoned about).
- **Capturing `CommandLine`** (offered directly by the MOF schema, `WmiDataId(9)`). Rejected — see Security implications.

## Decision

`orbit-etw` (new crate, one dependency: `ferrisetw = "1.2"`) exposes `run_process_trace(on_event) -> Result<ProcessTrace, String>`. It enables the classic **Process** kernel MOF provider (GUID `3d6fa8d0-fe05-11d0-9dda-00c04fd7ba7c`, `EVENT_TRACE_FLAG_PROCESS`) via `ferrisetw::trace::KernelTrace`, and maps opcode 1/2/3 (`Start`/`End`/`DCStart`, [documented here](https://learn.microsoft.com/en-us/windows/win32/etw/process)) to `ProcessEventKind::{Started, Exited, AlreadyRunning}`. Each event's `ProcessId`/`ParentId`/`ImageFileName` come from the schema-parsed event data ([`Process_TypeGroup1`](https://learn.microsoft.com/en-us/windows/win32/etw/process-typegroup1)), not the event header — Microsoft's own docs for the Process class note the header's PID can be the *parent's*, not the subject process's, for Start events.

This refines (not contradicts) `docs/windows-mechanisms.md` §1, which named the modern manifest provider without implementation-level evidence for which mechanism a real consumption library would make easiest to get right — exactly the situation that document's own closing line anticipates ("verify exact signatures... at implementation time, not against this document"). §1 has been updated with a short note recording this.

`orbit-core::server::run` starts the trace at Core startup, non-blocking (`start_and_process` spawns `ferrisetw`'s own processing thread). Success or failure, Core continues past that point: on success, an `Arc<EventBus>` clone lets the trace callback (running on that separate thread — the first genuinely cross-thread use of the bus, hence `Arc` instead of GEN 4's plain reference) emit `etw.process_started`/`etw.process_exited`/`etw.process_seen` events; on failure (expected when unelevated), a single `etw.unavailable` event records why, and `Status::etw_active` is `false`. Every other IPC request keeps working regardless.

## Implementation

- `crates/orbit-etw/src/lib.rs` — `ProcessEventKind`, `ProcessTraceEvent`, `ProcessTrace`, `run_process_trace()`, `to_process_event()`.
- `crates/orbit-ipc/src/lib.rs` — `ResponseBody::Status` gains `etw_active: bool` (`#[serde(default)]`, so a client built against this field never fails to parse an older server's response).
- `crates/orbit-core/src/server.rs` — `bus` becomes `Arc<EventBus>`; trace startup and event mapping in `run`; `etw_active` threaded through `handle_connection`/`handle_request`.
- `crates/orbit-cli/src/main.rs` — `orbit status` prints `etw=active` or `etw=unavailable (not running elevated)`.

## Verification

**API correctness, caught by actually building against the real crate, not assumed from documentation:** building `orbit-etw` standalone against `ferrisetw` 1.2.0 (the version that actually resolves from crates.io — some fetched documentation, later found to be for an unreleased/different version, described a `.stop_if_exist()` builder method that does not exist in 1.2.0) failed to compile twice before it was right: once for that nonexistent method, once because `ProviderBuilder::add_callback` requires `Send + Sync` on the callback, not just `Send` as first written. Both were real compiler errors against the real crate, fixed from the compiler's own message — not guessed.

`cargo test --workspace`: all 30 prior tests unaffected, plus one new real integration test, `etw_unavailable_without_elevation_is_reported_not_a_crash` — run in this actual (unelevated) dev environment, it asserts the *real* observed behavior: `Status.etw_active == false`, and an `etw.unavailable` event recorded with the genuine OS error. 38 tests total, all pass.

**Real binaries, unelevated (the only privilege level available in this session):** `orbit-core.exe` started and stayed up; `orbit.exe status` reported `etw=unavailable (not running elevated)`; `orbit.exe events` showed `etw.unavailable` with the actual OS message (`Access is denied`, `HRESULT`/Win32 code matching `ERROR_ACCESS_DENIED`) followed by `ipc.status`, `received=2 dropped=0`. Core never crashed or refused to serve.

**Elevated happy path — verified after the fact, by the user, in a real elevated session (not this agent's; no UAC prompt was triggered by Claude, matching the "don't self-elevate without being asked" call above).** The user ran `orbit-core.exe` from an Administrator PowerShell and confirmed `orbit status` reported `etw=active`, then drove real process churn and read `orbit events` back:

```
events: received=472 dropped=0 buffered=472/1024
  [  452] etw.process_started      pid=10464 ppid=13148 docker.exe
  [  453] etw.process_started      pid=13248 ppid=10464 conhost.exe
  [  454] etw.process_exited       pid=10464 ppid=13148 docker.exe
  [  455] etw.process_exited       pid=13248 ppid=10464 conhost.exe
  ... (four more matching docker.exe/conhost.exe start→exit pairs)
```

Real pids, real parent/child relationships (`conhost.exe`'s `ppid` is its spawning `docker.exe`'s pid, not Core's), correctly ordered start-before-exit pairs, `dropped=0` even at 472 events against the 1024-entry buffer. This is Docker Desktop's helper-process churn happening live on the user's machine — exactly the kind of real developer-machine activity directive §32's GEN 5 milestone asks Orbit to observe. Both outcomes of `run_process_trace` (denied, and working) are now verified against real behavior, not one asserted and one assumed.



## Performance implications

Not measured. The roadmap's own GEN 5 milestone wording ("measured overhead") is aspirational for this generation specifically because a real number needs GEN 14's benchmark lab to mean anything (a one-off `Get-Process` diff isn't a controlled measurement) — recorded here as an open item, not silently dropped. The `DCStart` enumeration burst at trace startup (one event per already-running process — commonly 100-300 on a normal developer machine) interacting with the GEN 4 event bus's default 1024-entry capacity is a real, observable behavior worth measuring once there's a lab to measure it in.

## Security implications

**Direct application of an existing threat-model mitigation, not a new gap.** `docs/threat-model.md`'s "Core ↔ Windows" section already required "default to *not* capturing full env var values... unless a workspace explicitly opts in" for this exact class of observation. `ProcessTraceEvent` deliberately has no `command_line` field even though `Process_TypeGroup1.CommandLine` (`WmiDataId(9)`) is right there in the schema — a command line can contain a literal secret (`--api-key=sk-...`), which is qualitatively worse than the image *path* GEN 3's `orbit ps` already exposes unredacted (a path leaks structural/project info; a command line can leak the secret itself). No redaction pass was built because there's nothing captured that needs redacting yet — simpler and more honest than building a redaction mechanism for data this generation doesn't collect.

No new trust boundary beyond what GEN 0 already modeled: `docs/threat-model.md` is updated (a short note, not a rewrite) to record that the anticipated "Core becomes privileged the moment it consumes kernel ETW" boundary is now real code, with a verified failure mode (unelevated → clean `Access is denied`, not a crash, not a privilege-escalation path — Core doesn't retry with broader rights or otherwise attempt to escalate).

## Failure modes

`run_process_trace` failing (not elevated, or any other `KernelTrace::start_and_process` error) → one `etw.unavailable` event, `etw_active: false`, Core continues normally — verified for real, not asserted. A malformed/unparseable ETW record (schema lookup fails, or a numeric field fails to parse) → `to_process_event` returns `None` and that one record is silently skipped, matching the "one bad element doesn't take down the whole operation" pattern from GEN 2/3's discovery and enrichment code — not yet verified with a real malformed record (would need a way to inject one, not available without a live elevated session producing real traffic to fuzz).

## Alternatives rejected

See "Options considered."

## Limitations

Only process lifecycle — no filesystem or network ETW yet (GEN 6/7, each already gated on their own measurement plan in `docs/windows-mechanisms.md`). No correlation between an `etw.process_*` event and the workspace/process-snapshot data GEN 2/3 already have (GEN 8). No measured overhead number. No handling yet for the `DCEnd` (opcode 4) or `Defunct` (opcode 39) event types — both are silently skipped (`to_process_event` returns `None`), which is correct for `DCEnd` (a burst-boundary marker, not a process fact) but `Defunct`'s exact semantics weren't researched deeply enough to say confidently there's nothing worth surfacing there; revisit if it turns out to matter.
