# GEN 0 — Windows Mechanism Research and Kernel/User-Space Decision

Purpose: for every subsystem Orbit needs (process, filesystem, network, resource, service), identify the real Windows mechanisms available, and decide — with a stated reason — whether it needs kernel-mode code or can be satisfied from user space. This document is the evidence base for ADR-004 (ETW integration) and ADR-005 (kernel filesystem instrumentation), to be written when those generations actually land.

Default position (directive §10): **user-mode first.** Kernel mode is used only where user-mode APIs and ETW cannot obtain the information or cannot enforce the required semantics.

## 1. Process lifecycle and process graph (GEN 3, GEN 4–5)

**Available mechanisms:**

- **ETW provider `Microsoft-Windows-Kernel-Process`** — process start/stop, image load/unload, thread create/exit. Consumed from user mode via `StartTrace`/`EnableTraceEx2`/`OpenTrace`/`ProcessTrace` (`advapi32`/`tdh`), or a real-time session. Keyword `0x10` = `WINEVENT_KEYWORD_PROCESS`, `0x40` = `WINEVENT_KEYWORD_IMAGE`. Delivered asynchronously; some loss possible under extreme load (a real-time ETW session has a bounded buffer, same as any consumer — see §6).
- **`NtQuerySystemInformation(SystemProcessInformation)` / Toolhelp32 snapshot / WMI `Win32_Process`** — point-in-time enumeration, not an event stream. Fine for "what's running right now" (workspace discovery, GEN 2), useless for "tell me the instant a child process starts."
- **Job Objects** (`CreateJobObject`, `AssignProcessToJobObject`, `QueryInformationJobObject`) — not an observation mechanism, an *enforcement* one: group processes, get aggregated CPU/memory/IO accounting for the group, and get notified on job-wide limit violations via an I/O completion port. This is how Orbit should model "all processes belonging to workspace X" once it *launches* those processes itself (e.g. `orbit run`). It cannot retroactively adopt processes it didn't create as job members without `AssignProcessToJobObject` on an already-open handle, which requires `PROCESS_SET_QUOTA | PROCESS_TERMINATE` access.
- **Kernel-mode alternative:** `PsSetCreateProcessNotifyRoutineEx` — a kernel callback, synchronous, sees every process before/after creation, can block creation (`PsCreateNotifyInfo::CreationStatus` on the pre-create call). This is what AV/EDR products use.

**Decision: user-mode ETW, not a kernel callback.**

`PsSetCreateProcessNotifyRoutineEx` gives synchronous, blocking, zero-loss notification and is the only way to *veto* process creation. Orbit does not need to veto process creation — it needs to *observe* it and attribute it to a workspace. ETW's `Kernel-Process` provider already gets this from the same kernel instrumentation point (the kernel process-notify infrastructure is what feeds the ETW provider), at user-mode privilege, with no driver, no signing burden, and no crash-the-whole-OS blast radius. The only capability lost is real-time blocking and the tiny reduction in event latency/loss — neither of which the roadmap through GEN 9 requires. Job Objects are added later, in user mode, for processes Orbit itself launches.

**GEN 5 implementation-time refinement:** the provider actually consumed is the classic MOF "Process" kernel provider (GUID `3d6fa8d0-fe05-11d0-9dda-00c04fd7ba7c`, `EVENT_TRACE_FLAG_PROCESS`), not the modern manifest-based `Microsoft-Windows-Kernel-Process` GUID named above — both observe the same underlying kernel instrumentation point, but the Rust ETW consumption library chosen at implementation time (`ferrisetw`, see ADR-006) is built and exercised, in its own examples, around the classic provider. Per this document's own closing line ("verify... at implementation time, not against this document") — see [ADR-006](adr/006-etw-process-telemetry.md) for the full reasoning.

## 2. Filesystem activity (GEN 6)

**Available mechanisms:**

- **ETW provider `Microsoft-Windows-Kernel-File`** (and the FltMgr minifilter-tracing events, `FLT_IO`/`FLT_IO_INIT`/`FLT_FASTIO`/`FLT_IO_FAILURE`, which exist specifically so *existing* minifilters can be profiled via `xperf`/`wpr`). Gives file create/read/write/close/rename/delete with PID, path, size, and timing, entirely from user mode.
- **USN Journal (`FSCTL_QUERY_USN_JOURNAL`, `\$Extend\$UsnJrnl`)** — an NTFS-specific change journal. Good for "what changed since checkpoint T" (relevant to GEN 15, workspace time travel / drift detection), not a live per-operation event stream and not per-process.
- **`ReadDirectoryChangesW`** — user-mode, directory-scoped, coalesces bursts, no process attribution, only NTFS/ReFS-adjacent semantics. Useful for a narrow "watch this workspace root" feature, not for system-wide attribution.
- **Kernel-mode alternative: a filesystem minifilter driver** (`FltRegisterFilter`, pre/post operation callbacks on `IRP_MJ_CREATE`/`IRP_MJ_READ`/`IRP_MJ_WRITE`, etc.), loaded at a Microsoft-allocated altitude. This is the only mechanism that can **see every I/O synchronously before it completes**, attribute it precisely (the filter runs in the calling thread's context), and, if ever required, **deny or redirect** an operation.

**Decision: ETW (`Kernel-File` + FltMgr trace events) first; minifilter is deferred and conditional, not ruled out.**

A minifilter is Windows' correct, sanctioned mechanism for this class of problem — this is not a "kernel is scary, avoid it" call. But it carries real cost: a Microsoft-allocated altitude (email `fsfcomm@microsoft.com`, months of lead time), EV-certificate attestation signing for anything outside a test-signed VM, WHQL/HLK burden for wide distribution, and a driver bug here can bluescreen or deadlock I/O system-wide — categorically higher blast radius than a user-mode crash. GEN 0 cannot yet produce the evidence to justify that cost, because no one has measured whether ETW's `Kernel-File` provider drops events or loses attribution fidelity under the I/O rates Orbit actually needs to handle (a `cargo build` or `node_modules` install can generate tens of thousands of file operations per second). **GEN 6 must run that measurement first** (event-loss rate, attribution accuracy, latency, CPU overhead, all under representative build workloads) before choosing. If ETW proves lossy or under-attributed at realistic rates, the minifilter becomes the evidenced choice and ADR-005 documents that with the data. If ETW holds up, no driver is built at all. Either outcome is written up — GEN 6 explicitly budgets time to evaluate "ETW-only vs. filter vs. hybrid" per the roadmap, not to build the filter by default.

**GEN 6 measurement result:** ETW holds up — no minifilter built. [ADR-007](adr/007-etw-filesystem-telemetry.md) has the full story, including a real course correction the doc-vs-implementation gap forced: the classic MOF "FileIo" provider named above (`Kernel-File` in the loose sense) turned out, on real elevated measurement, to deliver either zero events (`DISK_FILE_IO` alone) or overwhelming unattributed noise (`FILE_IO` added); the modern manifest-based `Microsoft-Windows-Kernel-File` provider (a different GUID/mechanism, `UserTrace` not `KernelTrace`), keyword-filtered to Create+DeletePath, is what actually works — real attributed create/delete events at measured <1% CPU overhead. The open gap is workspace-scoping (system-wide capture currently, not filtered to a workspace's own processes) and event-bus sizing under real volume — both solvable in user mode, not evidence for a driver.

## 3. Network activity (GEN 7)

**Available mechanisms:**

- **ETW providers `Microsoft-Windows-TCPIP` and `Microsoft-Windows-Winsock-AFD`** — connection open/close, bytes transferred, from user mode.
- **`GetExtendedTcpTable`/`GetExtendedUdpTable` (IP Helper API)** — point-in-time PID-to-socket mapping, same class as Toolhelp32: fine for periodic reconciliation, not an event stream.
- **Windows Filtering Platform (WFP)** — a callout-driven framework that *can* run kernel-mode callout drivers, but Microsoft also exposes **user-mode WFP callouts** and, more relevantly, a pure user-mode **management/query API** (`FwpmConnectionEnum0`, filter/layer enumeration) that doesn't require writing a driver at all. WFP kernel callout drivers exist for products that need to *block* traffic inline (firewalls, VPN clients) — Orbit doesn't.

**Decision: user-mode (`TCPIP`/`AFD` ETW + IP Helper reconciliation), no WFP driver.**

Orbit's stated goal (§21) is explicitly "not packet inspection," just connection-to-process-to-workspace attribution and coarse volume/duration. ETW plus IP Helper answers that fully from user mode. WFP kernel callouts exist to *intercept and decide* traffic inline — a materially different, higher-privilege problem Orbit does not have.

**GEN 7 implementation-time refinement:** the live-trace half actually consumes the modern manifest-based `Microsoft-Windows-Kernel-Network` provider (GUID `7dd42a49-5329-4832-8dfd-43d979153a88`), not the classic MOF `TcpIp` provider a literal reading of "TCPIP ETW" above might suggest — the same kind of "verify which mechanism a real consumption library makes easiest to get right at implementation time" refinement ADR-006/007 already made, and this time also matching the mechanism `ferrisetw`'s own example (`examples/multiple_providers.rs`) demonstrates for network events. `Microsoft-Windows-Winsock-AFD` was evaluated and deliberately not added as a second live provider — Kernel-Network's PID-attributed connect/disconnect events already answer this section's stated ask. The IP Helper reconciliation half is exactly as named here, and — unlike every ETW trace — needed no elevation to verify: a real test opens a real socket and confirms it's found, in this repository's own unelevated CI-equivalent environment. See [ADR-008](adr/008-network-attribution.md) for the full story, including the one piece not yet verified (live-trace address/port byte-order, pending an elevated round).

## 4. Resource accounting (GEN 3, GEN 20)

CPU/memory/handle counts per process: `NtQuerySystemInformation`, `GetProcessMemoryInfo`, `QueryProcessCycleTime`, or Job Object aggregate accounting for processes Orbit launched. All user mode, no kernel component, no ETW even required — these are direct queries, not events.

## 5. Services, WSL, containers

- **Windows services**: Service Control Manager APIs (`EnumServicesStatusEx`, `QueryServiceStatusEx`) plus the `Microsoft-Windows-Service Control Manager` ETW provider for state-change events. User mode.
- **WSL**: `wsl.exe --list --verbose` / `wslapi.dll` (`WslGetDistributionConfiguration`), plus process enumeration *inside* the WSL VM is a Linux-side concern (procfs), not a Windows kernel concern. Orbit talks to WSL as an external system, not something it instruments at the Windows kernel level.
- **Containers**: Windows containers run on the Host Compute Service (HCS); `hcsshim`-equivalent APIs (`ComputeSystem` HCS API) expose container lifecycle from user mode. No kernel component.

All user mode. No open kernel questions here for GEN 0.

## 6. A structural fact that applies to every mechanism above: event loss is real, not hypothetical

ETW real-time sessions have bounded kernel-mode buffers; a slow or blocked consumer causes drops, surfaced via `EVENT_TRACE_LOGFILE`/session statistics (`ControlTrace` with `EVENT_TRACE_CONTROL_QUERY` returns `EventsLost`). This is precisely why directive §12 ("Event Loss") requires `events_received`/`events_dropped`/`buffer_utilization`/`consumer_lag` as first-class fields in Orbit's event schema (GEN 4) — the requirement isn't speculative hardening, it's a direct consequence of how every mechanism selected above actually behaves under load. This gets validated empirically once GEN 4/5 exist to measure it, not assumed here.

## 7. Summary table

| Subsystem | GEN | Mechanism selected | Kernel component? |
|---|---|---|---|
| Process lifecycle | 3, 4–5 | ETW `Kernel-Process` | No |
| Process resource accounting (Orbit-launched) | 3, 20 | Job Objects | No (uses existing kernel object, no driver) |
| Filesystem activity | 6 | ETW, modern `Microsoft-Windows-Kernel-File` manifest provider (Create/DeletePath, keyword-filtered) — **measured, GEN 6 complete** | No — evidence supports ETW; workspace-scoping is the open follow-up, not a driver |
| Network activity | 7 | ETW `Microsoft-Windows-Kernel-Network` (TCP connect/disconnect) + IP Helper (`GetExtendedTcpTable`/`UdpTable`) — **implemented, GEN 7 complete**; live-trace byte-order pending elevated verification | No |
| Services | 9 | SCM API + ETW | No |
| WSL / containers | 9 | `wslapi`/HCS user-mode APIs | No |

Zero kernel components are justified by GEN 0's research. One (filesystem) is explicitly deferred with a measurement plan, per directive §10 ("if user-space APIs or ETW are sufficient, prefer them") and §45 (no fake kernel components).

Sources consulted: [About Event Tracing (Win32)](https://learn.microsoft.com/en-us/windows/win32/etw/about-event-tracing), [Load Order Groups and Altitudes for Minifilter Drivers](https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/load-order-groups-and-altitudes-for-minifilter-drivers), [Request a Filter Altitude Identifier](https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/minifilter-altitude-request), [Driver Signing With Digital Signatures](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/driver-signing), [Attestation Sign Windows Drivers](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-attestation), plus long-standing documented Win32/WDK API surfaces (`PsSetCreateProcessNotifyRoutineEx`, Job Objects, WFP, IP Helper, HCS) from Microsoft Learn/WDK reference — verify exact signatures against the installed SDK/WDK headers at implementation time, not against this document.
