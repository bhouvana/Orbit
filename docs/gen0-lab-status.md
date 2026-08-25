# GEN 0 — Windows Systems Lab: Environment Status

Inspected: 2026-08-25, on the primary dev machine (`c:\Python\Orbit` working tree).

This is a factual inventory, not a plan. Update it by re-running the checks below, not by editing the numbers by hand.

## Toolchain inventory

| Component | Status | Evidence |
|---|---|---|
| Git | ✅ present | `git version 2.41.0.windows.3` (`D:\Git\cmd\git.exe`) |
| Rust (rustc/cargo) | ✅ present | `rustc 1.96.0`, `cargo 1.96.0` |
| Visual Studio 2022 | ❌ not installed | `vswhere.exe -all` returns zero instances; `C:\Program Files\Microsoft Visual Studio\2022` exists but is empty (stale/uninstalled) |
| MSVC (`cl.exe`) | ❌ not found | not on `PATH`, not under the VS2022 dir |
| Windows SDK (user-mode) | ✅ present | `C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\{um,shared,ucrt,cppwinrt,winrt}` |
| WDK (kernel-mode headers/`km`) | ❌ not installed | no `km\` under any Windows Kits Include version; `fltkernel.h` absent anywhere under Windows Kits |
| WDK MSBuild targets | ❌ not installed | no `*.targets` under a `WDK` path |
| WinDbg | ❌ not found | not on `PATH`; not checked via Store (WinDbg Preview installs as a Store app, not a PATH binary — needs a direct check, see below) |
| Test VM | ❓ unknown | out of scope for this machine inspection; must be provisioned separately (see below) |

## Reading this

- **Rust + Git is enough to start GEN 1** (Orbit Core: workspace identity, CLI, IPC foundation — all user-mode Rust). GEN 1 is not blocked by anything above.
- **Nothing here blocks GEN 2–5** either (workspace discovery, process graph, event system, ETW consumption) — all of that is user-mode: ETW *consumption* only needs the Win32 `um` SDK headers/libs (present) or a Rust ETW crate (`ferrisetw` or hand-rolled `TdhFormatProperty`/`OpenTrace` bindings), not the WDK.
- **The WDK gap only matters starting at GEN 6**, and only if GEN 6's own research concludes a kernel filesystem minifilter is actually justified over ETW (`Microsoft-Windows-Kernel-File`) — see [`windows-mechanisms.md`](windows-mechanisms.md). Per the roadmap and per [RULES §10](../README.md#kernel-component-policy), the kernel driver is not built speculatively, so the WDK is not installed speculatively either.
- Installing VS/WDK/WinDbg now, before any generation actually needs them, would violate the project's own anti-speculation rule (directive §45). They are listed here as a **documented gap with a trigger condition**, not a to-do.

## Trigger conditions for closing each gap

| Gap | Close it when | Install target |
|---|---|---|
| MSVC / `cl.exe` | A Rust crate needs an MSVC linker target (`x86_64-pc-windows-msvc` already works via the `link.exe` bundled with "Build Tools for Visual Studio" — verify at that point) or C interop is needed for a Win32 API without a safe Rust binding | Visual Studio 2022 Build Tools, "Desktop development with C++" workload |
| WDK (km headers, targets) | GEN 6 research concludes a minifilter is justified | WDK matching the installed SDK build (10.0.26100), installed as a VS extension per Microsoft's WDK setup flow |
| WinDbg | First kernel-mode code exists to debug (GEN 6+), or user-mode crash analysis is needed earlier | WinDbg Preview (Microsoft Store) or classic WinDbg (Windows SDK debugging tools component) |
| Test VM + test signing + kernel debugging pipe | GEN 6, before the first line of driver code is written | Hyper-V VM, `bcdedit /set testsigning on` inside the VM only, kernel debug over a virtual COM port or network (`kdnet`) |
| EV code-signing certificate | GEN 6, before attempting attestation signing for any driver distributed outside the dev VM | Purchased EV cert registered with a Hardware Dev Center dashboard account — see signing note below |

## Signing landscape (why this matters for planning, not for GEN 0 work)

Microsoft's cross-signing program for kernel drivers is deprecated; as of the April 2026 servicing update, Windows 11 24H2/25H2/26H1 and Windows Server 2025 no longer trust cross-signed kernel drivers by default. Any future Orbit kernel component intended to run outside a test-signed dev VM will need **attestation signing** (EV cert submits a CAB to the Hardware Dev Center dashboard; Microsoft signs the driver inside it) or full WHCP certification. This has zero effect on GEN 0–5 (pure user-mode) and is recorded here so GEN 6 planning doesn't rediscover it from scratch.

Sources: [Driver Signing With Digital Signatures](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/driver-signing), [Attestation Sign Windows Drivers](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-attestation).

## Exit criteria for GEN 0

GEN 0 is done when:

1. This inventory exists and is accurate (done, this file).
2. The Windows-mechanism research exists with a kernel-vs-user-space decision per subsystem (done, [`windows-mechanisms.md`](windows-mechanisms.md)).
3. A threat model exists for the architecture as currently understood (done, [`threat-model.md`](threat-model.md)).
4. A repo structure is documented for GEN 1+ (done, [`repo-structure.md`](repo-structure.md)).
5. An ADR backlog exists mapping roadmap decisions to future ADR numbers (done, [`adr/README.md`](adr/README.md)).
6. No kernel code, no speculative crates, no UI exists in the repo.

GEN 0 does **not** require installing the WDK or provisioning a VM — those are GEN 6 prerequisites, tracked above with explicit trigger conditions so they get done when needed and not before.
