<div align="center">

# Orbit

**A system-level developer workspace platform for Windows — real Win32/ETW mechanisms,
an explicit CLI ↔ Core IPC boundary, and a research discipline that treats every
generation as a hypothesis to verify against a real machine, not a feature to ship.**

[![CI](https://github.com/bhouvana/Orbit/actions/workflows/ci.yml/badge.svg)](https://github.com/bhouvana/Orbit/actions/workflows/ci.yml)
![Platform](https://img.shields.io/badge/platform-Windows-0078d6?style=flat-square)
![Rust](https://img.shields.io/badge/Rust-2021%20edition-dea584?style=flat-square)
![Tests](https://img.shields.io/badge/tests-136%20passing-1f8f6e?style=flat-square)
![ADRs](https://img.shields.io/badge/design%20decisions-32%20ADRs-b5790c?style=flat-square)
![Version](https://img.shields.io/badge/version-0.1.0-b5790c?style=flat-square)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](LICENSE)

</div>

---

## Contents

- [What is Orbit](#what-is-orbit)
- [What you can actually do with it](#what-you-can-actually-do-with-it)
- [Architecture](#architecture)
- [Findings that stand out](#findings-that-stand-out)
- [Verification methodology](#verification-methodology)
- [Repository layout](#repository-layout)
- [Getting started](#getting-started)
- [How this was built](#how-this-was-built)
- [What this honestly is not (yet)](#what-this-honestly-is-not-yet)
- [Documentation](#documentation)

## What is Orbit

Windows exposes a developer's working environment as a pile of independent primitives —
files, processes, services, network connections, environment variables, toolchains,
packages, WSL distros — that the developer has to mentally assemble into "this project"
every single time they context-switch. Orbit's thesis: **a developer workspace should be
a first-class object the operating system understands**, not something reconstructed by
hand from `ps`, `netstat`, `.env` files, and memory.

Orbit is a client/server system: **Orbit Core** (`orbit-core.exe`) is a long-running,
optionally-elevated background service that speaks Win32 process/network APIs and
consumes real Windows kernel ETW providers; **the Orbit CLI** (`orbit.exe`) is a thin,
never-elevated client that talks to Core over a real, ACL'd named pipe and never
executes a mutating action itself except at the invoking user's own privilege — the
CLI kills processes and runs reproduction commands, Core only ever computes and
observes, specifically so an elevated Core can never become a confused deputy for an
unelevated caller (see [ADR-010](docs/adr/010-environment-reproduction.md),
[ADR-027](docs/adr/027-process-kill.md)). Nothing here is a kernel driver — every
mechanism is real, documented Win32/ETW, chosen only after checking whether user-mode
APIs already answer the question (see
[Kernel component policy](#kernel-component-policy)).

Orbit is **not** another IDE, terminal, package manager, Docker GUI, task manager, or
dashboard. It integrates with all of these; it doesn't reduce itself to any one of them.

<p align="center"><img src="docs/demo-session.svg" alt="orbit doctor / orbit init / orbit graph run against this exact repository" width="820"></p>

<p align="center"><sub>Real output, not a mockup — captured verbatim from <code>orbit doctor</code>, <code>orbit init .</code>, and <code>orbit graph .</code> run against this exact checkout.</sub></p>

## What you can actually do with it

**Understand a workspace in one view.** `orbit init <path>` composes ecosystem
detection, toolchain/version status, and running services into one real report — no
new mechanism, three existing requests composed client-side.

**See it as an actual graph.** `orbit graph <path>` (`--dot` for Graphviz) returns a
real typed `nodes`/`edges` structure — workspace → components, processes, and the
listening services those processes hold open — not just a flat list
([ADR-031](docs/adr/031-workspace-graph-typed-structure.md)).

**Validate an environment with a real exit code.** `orbit validate <path>` checks
declared vs. actual toolchain versions and fails (exit 1) on a real mismatch —
scriptable, CI-usable.

**See what's actually running, ranked.** `orbit ps` / `orbit process tree` /
`orbit memory` / `orbit cpu` — real Win32 Toolhelp + per-process `GetProcessTimes`,
sorted by working set or accumulated CPU time, not just listed.

**Kill something, safely.** `orbit process kill <pid>` dry-runs by default, refuses
pid 0/4/Core's own pid/itself, and only ever calls `TerminateProcess` from the CLI
itself — never proxied through a possibly-elevated Core
([ADR-027](docs/adr/027-process-kill.md)).

**Snapshot a workspace and reproduce it elsewhere.** `orbit snapshot create` captures
Git state, toolchain versions, lockfile hashes, processes, and listening services to a
real JSON file; `orbit snapshot reproduce --apply` closes a real version gap by running
`rustup install <exact-version>` — verified for real by installing a genuinely different
signed Rust release side-by-side ([ADR-010](docs/adr/010-environment-reproduction.md)).
For a WSL-hosted workspace, `orbit snapshot image export/import` does the same at the
level of the *entire distro filesystem* via `wsl --export`/`--import` — proven with a
real 4.1 GB round trip, content-verified on both ends, not just "a distro exists."

**Walk a workspace's own history.** `orbit snapshot history <path>` diffs every saved
snapshot against the one before it — branch, commit, toolchain, and a real
dependency-changed signal from lockfile content hashing
([ADR-018](docs/adr/018-workspace-time-travel.md)).

**Launch and observe a build or a service.** `orbit build` / `orbit services launch`
spawn a command you name (Orbit never guesses a canonical build/service command — see
[ADR-016](docs/adr/016-build-intelligence.md)), track its live process tree via the
real ETW process trace, and report what happened. `orbit trace` renders the same real
data as a raw chronological timeline instead of an aggregate
([ADR-029](docs/adr/029-trace-timeline.md)).

**See real filesystem and network activity, elevated.** `orbit fs hotspots` /
`orbit net bandwidth` aggregate live ETW file-create/delete and TCP send/receive events
— the network byte-count parsing was a real find: the field was already arriving
through the existing trace and being silently discarded
([ADR-028](docs/adr/028-network-bandwidth.md)). Both real, elevated end-to-end: a real
Administrator session on this dev machine confirmed live file creates/deletes and a
real HTTPS request both showing up correctly attributed and byte-counted.

**Get a real health check.** `orbit doctor [path]` — Core reachability, telemetry
status, environment validation, toolchain presence (git/docker/wsl), workspace
services, one real report, real exit code.

**Live in the tools you already use.** A system tray icon with live Core status
(`crates/orbit-tray`), a Windows Terminal profile (`orbit terminal install`, a real
dynamic-profile fragment per Microsoft's own documented format), and a VS Code extension
(`ide/vscode-orbit/`) that shells `orbit --json` rather than re-implementing the wire
protocol.

## Architecture

```mermaid
graph TB
    IPC["orbit-ipc\nwire protocol: Request/Response,\nJSON-per-line, versioned"]
    EVENTS["orbit-events\nbounded FIFO-eviction event bus,\nreceived/dropped/buffered stats"]
    WORKSPACE["orbit-workspace\necosystem detection, environment engine,\nGit branch/commit, WSL distro resolution"]
    PROCESS["orbit-process\nWin32 Toolhelp snapshot, per-process\nenrichment (path/RSS/CPU time),\nIP Helper TCP/UDP tables"]
    ETW["orbit-etw\n3 real kernel ETW traces:\nprocess, file, network"]
    SNAPSHOT["orbit-snapshot\non-disk JSON persistence,\ndiff/history, environment\nreproduction plans"]
    DIAG["orbit-diagnostics\nevent aggregation, rate\nanomaly detection"]

    CORE["orbit-core (orbit-core.exe)\nthread-per-connection server,\nACL'd named pipe, bounded reads,\nBuildTracker pid-lineage tracking"]
    CLI["orbit-cli (orbit.exe)\nnever elevated; executes every\nmutating action itself"]
    TRAY["orbit-tray (orbit-tray.exe)\nreal Win32 message pump +\ntray-icon crate"]
    VSCODE["ide/vscode-orbit\nseparate TypeScript subproject,\nshells orbit --json"]

    WORKSPACE --> CORE
    PROCESS --> CORE
    EVENTS --> CORE
    ETW --> CORE
    SNAPSHOT --> CORE
    DIAG --> CORE
    IPC --> CORE
    IPC --> CLI
    IPC --> TRAY
    SNAPSHOT --> PROCESS
    SNAPSHOT --> WORKSPACE
    DIAG --> EVENTS
    CLI -.->|"named pipe,\nACL'd, GEN 17"| CORE
    TRAY -.->|"named pipe"| CORE
    VSCODE -.->|"spawns orbit.exe --json,\nnever the wire protocol"| CLI

    subgraph WIN["Real Windows mechanisms — no kernel driver"]
        WIN32["Win32: Toolhelp, OpenProcess,\nGetProcessTimes, IP Helper"]
        ETWK["ETW: Kernel-Process,\nKernel-File, Kernel-Network"]
        NAMEDPIPE["Named pipe: PipeListenerOptions,\nexplicit SDDL DACL (GEN 17)"]
        WSLAPI["wsl.exe: --export/--import,\n--list --verbose"]
    end
    PROCESS -.-> WIN32
    ETW -.-> ETWK
    CORE -.-> NAMEDPIPE
    SNAPSHOT -.-> WSLAPI
```

Every box is a real, independently-tested `cargo` crate under `crates/` — later crates
depend on earlier ones rather than duplicating them (`orbit-snapshot` reuses
`orbit-process`'s enrichment and `orbit-workspace`'s environment engine directly;
`orbit-diagnostics` reuses `orbit-events`'s bus; `orbit-core` composes all of them behind
one IPC surface). The dashed arrows are real trust/process boundaries, not library
dependencies — the CLI/tray talk to Core only over the named pipe GEN 17 hardened, and
the VS Code extension talks to the CLI only, never to Core directly. See
[Repository layout](#repository-layout) for what's on disk, and
[docs/adr/](docs/adr/) for why each boundary is where it is.

## Findings that stand out

Four real results, pulled from this repo's own commit history and ADRs — not
illustrations.

**A silently world-readable pipe, running the whole session.** GEN 17 walked the GEN 0
threat model's own IPC table against the real, running code — not just re-read it — and
found that `orbit-core`'s named pipe had been created with Windows's *default* security
descriptor since GEN 1, which (per Microsoft's own `CreateNamedPipeW` documentation)
grants read access to **Everyone and anonymous**. Fixed by switching to the
Windows-native `PipeListenerOptions` API with an explicit SDDL DACL restricted to owner
+ SYSTEM + Administrators — verified by re-running the full 38-test IPC suite under the
new restrictive ACL to confirm legitimate access still worked
([ADR-020](docs/adr/020-security-hardening.md)).

**A real denial-of-service, and two real dead ends before the fix that worked.** GEN 16
found that Core's accept loop was single-threaded with no read timeout — one client that
connected and never finished a request line blocked *every other client*, forever. The
obvious fix (`set_recv_timeout`) turned out to be a hard `Unsupported` on Windows named
pipes; the fallback (`set_nonblocking` + a hand-built poll loop) compiled clean but broke
the real test suite with `BrokenPipe`/truncated JSON, traced to `interprocess`'s Windows
nonblocking mode running on the legacy, documented-unreliable `PIPE_NOWAIT` flag. The fix
that actually works — thread-per-connection — is architecturally simpler than both
rejected attempts. Both dead ends are left as comments at their original code locations
on purpose ([ADR-019](docs/adr/019-failure-and-recovery.md)).

**A real performance mystery, reproduced and left open rather than hand-waved.** GEN 18
stress-tested `process.snapshot` under 200 real actively-spawning child processes:
median latency grew ~6x against a ~3.5x process-count increase, and the worst trial hit
961ms — a real, disproportionate blowup. It is **not** root-caused (no WinDbg in this
lab) and was **not** "fixed" by guessing — named as real, open follow-up work instead
([ADR-021](docs/adr/021-large-scale-workspace-graph.md)).

**Reading the real manifest before assuming a new mechanism was needed.** Post-roadmap,
`network bandwidth` looked like it needed a whole new ETW subscription. Fetching the
actual published `Microsoft-Windows-Kernel-Network.xml` manifest first showed that TCP
send/receive events share the *exact same keyword* the existing GEN 7 trace already
subscribed to — the byte-count data had been arriving the entire time, just discarded
into an `Other()` catch-all. Zero new mechanism; real parsing of a field that was already
there ([ADR-028](docs/adr/028-network-bandwidth.md)).

## Verification methodology

Every generation follows the same loop, recorded in
[`docs/workflow.md`](docs/workflow.md): inspect the existing architecture and ADRs
first, research the real Windows mechanism (Microsoft Learn or the actual crate source —
never invented), identify the highest-risk decision, plan, implement, **run the real
binary against this real machine**, and only then write the ADR. A generation is not
complete because code compiles or a demo works — [`CLAUDE.md`](CLAUDE.md) §33's
Definition of Done requires documented architecture, defined invariants, tests, tested
failure modes, measured performance where relevant, considered security implications,
and documented limitations, every time.

- **Real binaries over mocks.** Every ETW trace, every WSL export, every `rustup
  install`, every named-pipe ACL fix was verified by actually running `orbit-core.exe`
  and `orbit.exe` on this machine — not simulated. Several real bugs (a WSL path
  canonicalization bug, an unelevated startup-diagnostic string miscounted as a file
  path, a PowerShell-encoding bug in `install.ps1` itself) were only ever found this way.
- **Real repeated-trial benchmarking**, not single readings —
  [`bench/orbit-bench`](bench/orbit-bench) computes real min/mean/p50/p95/max over
  repeated real trials; see [`docs/research/`](docs/research/) for the actual numbers
  and their honest interpretation (including the GEN 18 finding above, reported as
  found, not hidden).
- **Real fuzzing**, not a framework for its own sake — a fixed batch of hostile byte
  sequences (invalid UTF-8, truncated JSON, control bytes, unbalanced braces) run
  against a real live Core, asserting only that it survives and keeps serving.
- **Never claim more than the evidence supports.** `CLAUDE.md` §41's Honesty Rule is
  enforced throughout: this README does not call Orbit "production ready," "secure," or
  "feature-complete" — see [What this honestly is not (yet)](#what-this-honestly-is-not-yet).

## Repository layout

```
CLAUDE.md              The full project constitution: vision, architecture, roadmap,
                        engineering standards, the generational Definition of Done.
docs/workflow.md        The step-by-step process every generation actually follows.
docs/threat-model.md    STRIDE-lite threat model, updated with real findings (GEN 17).
docs/adr/                32 architecture decision records, one per real decision —
                        Problem, Context, Decision, Verification, Security
                        implications, Limitations, every time.
docs/research/           Real repeated-trial benchmark results and their interpretation.
plans/                  One PLAN-*.md per generation, written before implementation.

crates/
  orbit-ipc/             Wire protocol: Request/Response, versioned, JSON-per-line.
  orbit-core/             The server: IPC handling, ETW trace wiring, BuildTracker,
                        PidHistory, every RequestBody handler.
  orbit-cli/              orbit.exe — every command, never elevated, executes every
                        mutating action itself.
  orbit-workspace/        Ecosystem detection, environment engine, Git/WSL resolution.
  orbit-process/          Win32 Toolhelp + per-process enrichment + IP Helper.
  orbit-events/            Bounded, thread-safe, FIFO-eviction event bus.
  orbit-etw/               Three real kernel ETW traces: process, file, network.
  orbit-snapshot/          On-disk snapshot persistence, diff/history, reproduction.
  orbit-diagnostics/       Event aggregation, rate-based anomaly detection.
  orbit-tray/              System tray status icon (orbit-tray.exe).

bench/orbit-bench/       Real repeated-trial benchmark harness, hand-rolled stdlib
                        Instant timing (several benchmarks don't fit a micro-benchmark
                        framework's shape — see ADR-017).
ide/vscode-orbit/         Separate TypeScript subproject: VS Code extension, shells
                        orbit.exe --json, never re-implements the wire protocol.
install.ps1              Real one-command build + install (see Getting started).
```

## Getting started

Requires [Rust](https://rustup.rs) (any recent stable toolchain — this repo builds
clean on 2021 edition) and Git. Windows only — see
[Kernel component policy](#kernel-component-policy) and
[docs/windows-mechanisms.md](docs/windows-mechanisms.md) for why.

### One command

Real, public remote, pushed from this exact checkout — the one-liner works as-is:

```powershell
irm https://raw.githubusercontent.com/bhouvana/Orbit/master/install.ps1 | iex
```

Or clone first if you'd rather see the script before running it:

```powershell
git clone https://github.com/bhouvana/Orbit.git
cd Orbit
.\install.ps1
```

Real, not aspirational — this exact script was run against this exact checkout while
writing this README: a real `cargo build --workspace --release`, real binaries copied to
`%LOCALAPPDATA%\Orbit\bin`, that directory added to your real, persisted user `PATH`
(registry, not a session-only variable). Open a new terminal and:

```powershell
orbit doctor              # real health check
orbit-core.exe            # start Core (add "Run as Administrator" for live ETW)
orbit init .               # understand whatever directory you're standing in
orbit graph .              # the same workspace as a real typed node/edge graph
```

`install.ps1 -LinkOnly` re-links `PATH` without rebuilding. The script requires `cargo`
already installed and will tell you plainly (not silently install a toolchain) if it
isn't.

### Prebuilt binaries / winget

A real `v0.1.0` [GitHub Release](https://github.com/bhouvana/Orbit/releases/tag/v0.1.0)
carries a zipped, prebuilt `orbit.exe`/`orbit-core.exe`/`orbit-tray.exe` (x64) if you'd
rather not build from source. A correct, schema-validated winget manifest is prepared
at [`packaging/winget/`](packaging/winget/) — not yet submitted to
`microsoft/winget-pkgs` (a real external PR to Microsoft's own repo, held for explicit
review before it goes out; see that directory's own README for status and the exact
submission steps).

### From source, without the installer

```powershell
cargo build --workspace
cargo test --workspace                # 136 tests
.\target\debug\orbit-core.exe          # run the server directly
.\target\debug\orbit.exe ping          # pong from orbit-core (pid ..., v0.1.0)
```

Full command reference: `orbit --help`, or see every ADR's own real, verified usage
example under [`docs/adr/`](docs/adr/).

### VS Code extension

```powershell
cd ide/vscode-orbit
npm install
npm run compile
```

`F5` in VS Code runs it (Extension Development Host). `node smoke-test.js` verifies its
exact runtime logic against a real running Core without needing an interactive VS Code
session — see the extension's own README.

## How this was built

Orbit was built as twenty planned generations (`CLAUDE.md` §32's roadmap, GEN 0 through
the capstone) plus real, evidence-gated post-roadmap work — never all at once, each
generation opened only when its prerequisites existed. The same loop every time:
research the real Windows mechanism first, identify the highest-risk decision, ask the
user only when a choice materially changes scope/security/architecture (not for routine
implementation work), implement, run the real binary, benchmark where it matters,
document. GEN 6 measured ETW against a kernel minifilter for real before choosing —
and reported the classic MOF `FileIo` provider as a real dead end (delivered nothing
usable) rather than omitting the attempt. GEN 14 built a real benchmark lab and reported
a real, un-flattering number (`process.snapshot` costing 12–15ms on this dev machine,
two orders of magnitude above every other in-process benchmark) instead of rounding it
away. Post-roadmap, a "build a kernel driver" request was declined outright — not
because it wasn't asked for clearly, but because `CLAUDE.md` §10's own gate ("why must
this execute in kernel mode?") had no real evidence behind it, and permission to proceed
doesn't manufacture that evidence.

The full generation-by-generation record — every real bug found and fixed, every
benchmark, every rejected alternative — lives in [`CLAUDE.md`](CLAUDE.md)'s "Current
Status" section and [`docs/adr/`](docs/adr/), not duplicated here.

## What this honestly is not (yet)

Per `CLAUDE.md` §41's Honesty Rule, restated directly rather than left implicit:

- **Not "production ready."** No multi-machine testing, no load testing beyond +200
  real processes, no security audit beyond GEN 17's own real (and real-limited) pass,
  no packaging/code-signing/auto-update story.
- **Not fully explained.** The GEN 18 process-churn tail-latency spike (961ms worst
  case) is real, reproduced, and still not root-caused.
- **Connection flood is bounded now, not unlimited.** GEN 16 fixed one hung
  connection blocking everyone; ADR-030 added a real 64-connection cap with a
  bounded rejection past it — 64 is a chosen constant, not derived from a formal
  capacity model, and this is local IPC, not network-facing.
- **ETW mechanisms are now proven live and elevated end-to-end** (real file
  create/delete and real network byte counts, [ADR-028](docs/adr/028-network-bandwidth.md)),
  **but GEN 14's repeated-trial CPU/latency numbers are still not cleanly
  re-benchmarked elevated.** The one full `orbit-bench.exe` run captured under
  Administrator predates [ADR-032](docs/adr/032-stale-etw-session-recovery.md)'s
  stale-session fix, so its Cores almost certainly had file/net traces failing
  throughout — presenting those numbers as "full telemetry overhead" would be
  confounded and dishonest, so they aren't used that way here.
- **Workspace Graph is now real but partial, not the full vision.** `orbit graph`
  ([ADR-031](docs/adr/031-workspace-graph-typed-structure.md)) returns an actual typed
  `nodes: Vec<GraphNode>` / `edges: Vec<GraphEdge>` structure (workspace → components,
  processes, and the listening services those processes hold open) instead of only
  flat stores joined at query time — but it's not persistent, not incremental, and not
  wired into every command (`init` still composes three separate flat requests rather
  than calling this). `CLAUDE.md` §6's full typed/persistent/queryable/versioned graph
  is still not the literal structure everywhere else in the codebase.
- **`trace`/`replay` is a real first slice, not the full vision** — one command's
  tracked window, not arbitrary time-window capture/export/replay
  ([ADR-029](docs/adr/029-trace-timeline.md)).
- **`io`/`storage` byte-level telemetry stays unbuilt — a cited upstream blocker, not
  an unexamined gap.** The one mechanism that could scope a widened file-read/write
  ETW trace down from GEN 6's already-measured system-wide noise problem,
  `ferrisetw::EventFilter::ByPids`, carries the crate's own source comment admitting
  it "does not seem to work" even for the trace kind Orbit uses, against an open,
  unresolved upstream issue (`n4r1b/ferrisetw#51`). Checked whether a raw
  `windows-rs` bypass could route around it: Microsoft's own docs confirm PID
  filtering needs a distinct `EVENT_TRACE_PROPERTIES_V2` "system wide private
  logger" session — not the ordinary real-time session Orbit's whole trace
  architecture already uses — so a bypass wouldn't dodge the wall, it would hit
  the same one from a different angle. See
  [`docs/research/gen31-io-storage-blocker.md`](docs/research/gen31-io-storage-blocker.md).

None of these are hidden elsewhere in this repo — every one has its own ADR section
saying so. This list exists so it isn't only findable by reading 29 documents.

## Kernel component policy

Orbit is not assumed to need kernel-mode code. Every kernel component must answer "why
must this execute in kernel mode?" — if user-mode APIs or ETW suffice, those are used
instead. See [`docs/windows-mechanisms.md`](docs/windows-mechanisms.md) for the current
per-subsystem decisions; as of this writing, zero kernel components are justified.

## Documentation

- **[CLAUDE.md](CLAUDE.md)** — the full project constitution: vision, architecture,
  generational roadmap, and every engineering standard this repo is held to.
- **[docs/adr/](docs/adr/)** — 32 architecture decision records, index at
  [docs/adr/README.md](docs/adr/README.md).
- **[docs/research/](docs/research/)** — real repeated-trial benchmark results.
- **[docs/threat-model.md](docs/threat-model.md)** — the real, evolving threat model.
- **[docs/workflow.md](docs/workflow.md)** — the process every generation follows.
- **[plans/](plans/)** — one implementation plan per generation, written before code.
