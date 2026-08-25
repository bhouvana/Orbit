# Orbit

A system-level developer workspace platform for Windows.

Orbit's thesis: a developer workspace — source, toolchain, processes, services, dependencies, network, resources — should be a first-class object the operating system understands, not a set of independently-observed primitives the developer has to mentally assemble. The full project directive — vision, architecture, roadmap (GEN 0–20), and engineering standards — lives in [`CLAUDE.md`](CLAUDE.md). The process followed for every generation lives in [`docs/workflow.md`](docs/workflow.md).

## Status: GEN 8 — Workspace Correlation

GEN 0 (research, no code) through GEN 7 (network attribution via ETW + IP Helper) are complete. GEN 8 adds a structured `pid` field to events (three ETW producers already needed it) and a workspace filter on `Events` that cross-references it against `ProcessGraph::for_workspace` — the same query-time-join idiom `ProcessList`/`NetConnections` already used — so `orbit events` can finally answer "what happened that's this workspace's" instead of showing every subsystem interleaved with no attribution (see [ADR-013](docs/adr/013-workspace-event-correlation.md)).

```
cargo build --workspace
cargo test --workspace
./target/debug/orbit-core.exe &      # run the server (add "as Administrator" for live ETW)
./target/debug/orbit.exe ping        # pong from orbit-core (pid ..., v0.1.0)
./target/debug/orbit.exe status      # reports etw.process=/etw.file=/etw.net=/cpu_time=
./target/debug/orbit.exe workspace .
./target/debug/orbit.exe discover .  # git (branch), rust, node, ... — whatever this dir contains
./target/debug/orbit.exe ps          # every process visible to this session
./target/debug/orbit.exe ps <path>   # processes whose executable lives under <path>
./target/debug/orbit.exe net         # every TCP/UDP connection, owning PID included — no elevation needed
./target/debug/orbit.exe net <path>  # connections owned by processes whose executable lives under <path>
./target/debug/orbit.exe events               # what Core has done recently — live etw.process_*/etw.file_*/etw.net_* events if elevated
./target/debug/orbit.exe events 50 <path>     # only events whose pid belongs to a process under <path>
```

Crates: `crates/orbit-ipc` (wire protocol), `crates/orbit-core` (server + workspace/config), `crates/orbit-cli` (`orbit` binary), `crates/orbit-workspace` (ecosystem detection + Workspace Graph), `crates/orbit-process` (process discovery + graph + connection snapshot), `crates/orbit-events` (event bus, workspace-correlatable via `pid`), `crates/orbit-etw` (kernel ETW process + filesystem + network telemetry). See [ADR-001](docs/adr/001-orbit-core-architecture.md) through [ADR-013](docs/adr/013-workspace-event-correlation.md) for what was actually built and why.

### GEN 0 — Research and Windows Lab

No Orbit code existed yet, by design. GEN 0 was research and environment inspection. See:

- [`docs/gen0-lab-status.md`](docs/gen0-lab-status.md) — what's installed on the dev machine, what isn't, and when each gap actually needs closing.
- [`docs/windows-mechanisms.md`](docs/windows-mechanisms.md) — the Windows APIs/ETW providers/kernel mechanisms available for each subsystem Orbit needs, and the kernel-vs-user-space decision for each, with reasoning.
- [`docs/threat-model.md`](docs/threat-model.md) — initial threat model for the trust boundaries this architecture will introduce.
- [`docs/repo-structure.md`](docs/repo-structure.md) — target repository layout, and which generation creates each part.
- [`docs/adr/`](docs/adr/) — architecture decision record index and backlog.
- [`plans/PLAN-GEN0.md`](plans/PLAN-GEN0.md) — this generation's checklist and handoff to GEN 1.

## Kernel component policy

Orbit is not assumed to need kernel-mode code. Every kernel component must answer "why must this execute in kernel mode?" — if user-mode APIs or ETW suffice, those are used instead. See `docs/windows-mechanisms.md` for the current per-subsystem decisions; as of GEN 0, zero kernel components are justified.

## Principles

- Windows-first: understand and use real Windows mechanisms (Win32, ETW, minifilters, WFP, Job Objects, WSL/HCS APIs), never invented ones.
- Evidence over assumption: performance, security, and reproducibility claims are backed by measurement, not asserted.
- No speculative complexity: no component, abstraction, or dependency exists without a real problem forcing it.
- Every significant architectural decision gets an ADR, written after implementation and validation — see `docs/adr/`.

## Language strategy

- Kernel/low-level Windows components (if and when justified): C.
- Orbit Core, CLI: Rust.
- Experimentation/analysis: Python, never the core runtime.
