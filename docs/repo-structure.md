# GEN 0 — Repository Structure Plan

This documents the target layout as generations land. **Only what's needed right now gets created now** — no empty placeholder crates, no scaffolding for code that doesn't exist yet (directive §45). Each row below says which generation actually creates it.

```
Orbit/
├── README.md                    GEN 0 (exists)
├── plans/
│   └── PLAN-GENn.md              one per generation's checklist (GEN 0 exists)
├── .gitignore                   GEN 0 (exists)
├── docs/
│   ├── gen0-lab-status.md       GEN 0 (exists)
│   ├── windows-mechanisms.md    GEN 0 (exists)
│   ├── threat-model.md          GEN 0 (exists), revised every gen that adds a trust boundary
│   ├── repo-structure.md        GEN 0 (exists, this file)
│   ├── adr/
│   │   ├── README.md            GEN 0 (exists) — index + backlog
│   │   └── NNN-title.md         one per decision, written when the decision is implemented (directive §34)
│   └── research/                GEN 14+ — research artifacts (directive §39), created on first artifact
├── Cargo.toml                   GEN 1 — workspace manifest, created with the first real crate
├── crates/
│   ├── orbit-core/              GEN 1 — workspace identity, config, IPC server
│   ├── orbit-cli/               GEN 1 — CLI binary, IPC client
│   ├── orbit-ipc/               GEN 1 — shared typed protocol (client+server depend on this, not on each other)
│   ├── orbit-workspace/         GEN 2 — repository/project detection, workspace graph
│   ├── orbit-process/           GEN 3 — process graph
│   ├── orbit-events/            GEN 4 — event schema, bus, buffering, loss tracking
│   ├── orbit-etw/               GEN 5 — Windows ETW consumption
│   ├── orbit-diagnostics/       GEN 12 — evidence collection, causal timeline
│   └── orbit-snapshot/          GEN 10 — snapshot create/inspect/compare
├── kernel/                      GEN 6, only if the ETW-vs-minifilter research concludes a driver is justified
│   └── orbit-fltmgr/            C, WDK-based minifilter — not created speculatively
├── bench/                       GEN 14 — benchmark harness, created with the first real benchmark
└── tools/                       created ad hoc if a dev-only script earns its keep (e.g. a repo generator for stress testing, GEN 18)
```

## Rules this layout follows

- **Cargo workspace, not a monorepo of unrelated languages glued together.** Rust crates share one workspace so `cargo build`/`cargo test` at the root always works. The kernel component (C) is a separate build system by necessity (MSBuild/WDK), kept in `kernel/`, invoked from Rust tooling only once it exists.
- **`orbit-ipc` is its own crate**, not embedded in `orbit-core`, because both the CLI and (eventually) other clients (IDE integrations, GEN 19) need the protocol without depending on all of Core.
- **No `orbit-ui`, `orbit-gui`, `orbit-desktop` crate exists yet.** Directive §19 is explicit: "The UI is downstream of the system... Do not build a beautiful frontend around an immature backend." That crate gets created in GEN 19, not before.
- **No `orbit-container`/`orbit-wsl` crate yet either**, even though §9 and §14 mention both — those are GEN 9 (Environment Engine) concerns, folded into `orbit-workspace` until they earn separation.
- **`docs/adr/` exists now; individual ADR files mostly don't yet.** The backlog (`adr/README.md`) lists what's coming. Per directive §34, an ADR is written *after* a decision is implemented and validated — writing them now would be documenting fiction.
