# Orbit

A system-level developer workspace platform for Windows.

Orbit's thesis: a developer workspace — source, toolchain, processes, services, dependencies, network, resources — should be a first-class object the operating system understands, not a set of independently-observed primitives the developer has to mentally assemble. The full project directive — vision, architecture, roadmap (GEN 0–20), and engineering standards — lives in [`CLAUDE.md`](CLAUDE.md). The process followed for every generation lives in [`docs/workflow.md`](docs/workflow.md).

## Status: GEN 19 — Orbit User Experience

GEN 0 (research, no code) through GEN 18 (large-scale workspace graph) are complete. GEN 19 adds four UX surfaces, chosen by the user from six real, differently-scoped roadmap options: CLI polish (`--json`, `--help`), a Windows Terminal profile installer, a VS Code extension (`ide/vscode-orbit/`, shells the CLI's `--json` mode), and a system tray icon (`crates/orbit-tray`). See [ADR-022](docs/adr/022-orbit-user-experience.md).

```
./target/debug/orbit.exe --help                 # real usage text, exit 0
./target/debug/orbit.exe --json ping             # any command + --json -> raw ResponseBody as JSON
./target/debug/orbit.exe terminal install        # register an "Orbit" Windows Terminal profile
./target/debug/orbit-tray.exe                    # tray icon, live Core status in the tooltip, Quit menu item
```

`ide/vscode-orbit/`: `npm install && npm run compile`, then `F5` in VS Code to run it (Extension Development Host) — see its own README for real, non-interactive verification via `smoke-test.js`.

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
./target/debug/orbit.exe snapshot history <path>          # every saved snapshot, diffed against the one before it
./target/debug/orbit.exe snapshot reproduce <path> <id>          # report the gap vs. the current environment
./target/debug/orbit.exe snapshot reproduce <path> <id> --apply  # ...and actually run the suggested command(s)
./target/debug/orbit.exe snapshot image export <path> <out-file>            # WSL-hosted workspace? full distro filesystem, bit-for-bit
./target/debug/orbit.exe snapshot image import <file> <name> <location>     # restore it as a new distro
./target/debug/orbit.exe events               # what Core has done recently — live etw.process_*/etw.file_*/etw.net_* events if elevated
./target/debug/orbit.exe events 50 <path>     # only events whose pid belongs to a process under <path>
./target/debug/orbit.exe diagnose [limit] [path]  # event counts by category/process, timeline window, rate anomalies
./target/debug/orbit.exe build <cwd> -- <command> [args...]  # launch and observe a real build command
```

Crates: `crates/orbit-ipc` (wire protocol), `crates/orbit-core` (server + workspace/config), `crates/orbit-cli` (`orbit` binary), `crates/orbit-workspace` (ecosystem detection + Workspace Graph + environment engine), `crates/orbit-process` (process discovery + graph + connection snapshot), `crates/orbit-events` (event bus, workspace-correlatable via `pid`), `crates/orbit-etw` (kernel ETW process + filesystem + network telemetry), `crates/orbit-snapshot` (create/inspect/compare/history, on-disk persistence, environment reproduction), `crates/orbit-diagnostics` (resource attribution, timeline, anomaly detection), `crates/orbit-tray` (system tray status icon), `bench/orbit-bench` (real repeated-trial benchmark harness). `ide/vscode-orbit/` (separate TypeScript subproject, VS Code extension). See [ADR-001](docs/adr/001-orbit-core-architecture.md) through [ADR-022](docs/adr/022-orbit-user-experience.md) for what was actually built and why.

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
