# GEN 0 Implementation Plan

Scope per directive: research and lab setup only. No Orbit Core, no CLI, no kernel driver. This plan tracks GEN 0 itself and hands off to GEN 1.

## Checklist

- [x] Inspect repository state — was empty, not a git repo.
- [x] Inspect local dev environment — see [`docs/gen0-lab-status.md`](docs/gen0-lab-status.md). Rust + Git present; VS/MSVC/WDK/WinDbg absent.
- [x] Research Windows mechanisms for process, filesystem, network, resource, service observation — see [`docs/windows-mechanisms.md`](docs/windows-mechanisms.md).
- [x] Decide kernel vs. user-space per subsystem, with reasons — same document, §7 summary table. Zero kernel components justified yet; filesystem instrumentation explicitly deferred to GEN 6 pending measurement.
- [x] Produce initial threat model — see [`docs/threat-model.md`](docs/threat-model.md).
- [x] Produce repository structure plan — see [`docs/repo-structure.md`](docs/repo-structure.md).
- [x] Produce ADR backlog and template — see [`docs/adr/README.md`](docs/adr/README.md) and [`docs/adr/000-template.md`](docs/adr/000-template.md).
- [x] Initialize git, `.gitignore`, README.
- [ ] Commit GEN 0 deliverables.

## Explicitly not done in GEN 0 (by design)

- No Cargo workspace, no crates — GEN 1 creates `Cargo.toml` with the first real crate, not GEN 0 speculatively.
- No WDK/VS/WinDbg installation — no code exists yet that needs them; trigger conditions are documented in `docs/gen0-lab-status.md` instead.
- No test VM provisioned — same reason, needed starting GEN 6.
- No kernel driver, prototype or otherwise.

## Handoff to GEN 1

GEN 1 ("Orbit Core") needs, from this GEN 0 work:

1. **IPC decision inputs** — `docs/threat-model.md`'s "CLI ↔ Core IPC" section is a design constraint list (local-only ACL, versioned messages, no confused-deputy elevation) that GEN 1's IPC implementation must satisfy. ADR-002 gets written once that's built, citing this.
2. **Repo layout** — `docs/repo-structure.md`'s `crates/orbit-core`, `crates/orbit-cli`, `crates/orbit-ipc` split is the starting structure for GEN 1's `Cargo.toml`.
3. **No blocked dependencies.** Rust and Git are already present on the dev machine; GEN 1 can start immediately.

GEN 0 is complete once the commit checkbox above is checked.
