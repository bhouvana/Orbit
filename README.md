# Orbit

A system-level developer workspace platform for Windows.

Orbit's thesis: a developer workspace — source, toolchain, processes, services, dependencies, network, resources — should be a first-class object the operating system understands, not a set of independently-observed primitives the developer has to mentally assemble. The full project directive — vision, architecture, roadmap (GEN 0–20), and engineering standards — lives in [`CLAUDE.md`](CLAUDE.md). The process followed for every generation lives in [`docs/workflow.md`](docs/workflow.md).

## Status: GEN 11 — Reproducible Workspaces

GEN 0 (research, no code) through GEN 10 (workspace snapshots) are complete. GEN 11 adds `orbit snapshot reproduce <path> <id> [--apply]`: compares a saved snapshot's recorded toolchain version against the machine's current one and, for Rust (the one ecosystem with a real, verified manager here — `rustup`), offers the exact command to close the gap, labeled `(bit-for-bit — pinned exact release)` when it pins a full `major.minor.patch` version — printed by default, only executed with the explicit `--apply` flag, and always run by the CLI itself (never Core, to avoid a confused-deputy path if Core is running elevated). The bit-for-bit claim is scoped to the compiler binary itself, confirmed with a real `--apply` run. GEN 11 also adds `orbit snapshot image export/import <path> <out-file> [--apply]`: for a WSL-hosted workspace, wraps `wsl --export`/`--import` for a genuinely stronger guarantee — the whole distro filesystem, not just one toolchain (see [ADR-010](docs/adr/010-environment-reproduction.md)).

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
./target/debug/orbit.exe env <path>       # declared vs. actual toolchain version, package manager
./target/debug/orbit.exe services [path]  # this workspace's processes and the ports they're listening on
./target/debug/orbit.exe snapshot create <path>          # capture and persist a point-in-time snapshot
./target/debug/orbit.exe snapshot list <path>            # every snapshot id saved for <path>
./target/debug/orbit.exe snapshot show <path> <id>       # read one back
./target/debug/orbit.exe snapshot diff <path> <id1> <id2> # what changed between two snapshots
./target/debug/orbit.exe snapshot reproduce <path> <id>          # report the gap vs. the current environment
./target/debug/orbit.exe snapshot reproduce <path> <id> --apply  # ...and actually run the suggested command(s)
./target/debug/orbit.exe snapshot image export <path> <out-file>            # WSL-hosted workspace? full distro filesystem, bit-for-bit
./target/debug/orbit.exe snapshot image import <file> <name> <location>     # restore it as a new distro
./target/debug/orbit.exe events               # what Core has done recently — live etw.process_*/etw.file_*/etw.net_* events if elevated
./target/debug/orbit.exe events 50 <path>     # only events whose pid belongs to a process under <path>
```

Crates: `crates/orbit-ipc` (wire protocol), `crates/orbit-core` (server + workspace/config), `crates/orbit-cli` (`orbit` binary), `crates/orbit-workspace` (ecosystem detection + Workspace Graph + environment engine), `crates/orbit-process` (process discovery + graph + connection snapshot), `crates/orbit-events` (event bus, workspace-correlatable via `pid`), `crates/orbit-etw` (kernel ETW process + filesystem + network telemetry), `crates/orbit-snapshot` (create/inspect/compare, on-disk persistence). See [ADR-001](docs/adr/001-orbit-core-architecture.md) through [ADR-014](docs/adr/014-environment-engine.md) (plus [ADR-009](docs/adr/009-snapshot-model.md)) for what was actually built and why.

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
