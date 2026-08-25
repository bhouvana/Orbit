# GEN 9 Implementation Plan — Environment Engine

Scope per roadmap (`CLAUDE.md` §32/§14 GEN 9): "Toolchain/package-manager detection, environment validation, service/port discovery." Builds directly on GEN 2 (component detection), GEN 3 (process graph), GEN 7 (connection snapshot) — no new mechanism class, just real data extraction and a join across what already exists.

## Scope (this generation only)

- **Toolchain actual-version detection** — for each detected `ComponentKind` (Rust/Node/Python/Go/Java/.NET), best-effort shell out to the ecosystem's own version command (`rustc --version`, `node --version`, ...) via `std::process::Command` (stdlib — no new dependency for this half). Missing binary → `None`, never an error (same degrade-per-item pattern as every prior generation's enrichment code).
- **Declared-version extraction** — parse the *same* manifest files GEN 2 already found as evidence, for the standard version-requirement field each ecosystem's own tooling already reads: `Cargo.toml`'s `package.rust-version`, `package.json`'s `engines.node`, `pyproject.toml`'s `project.requires-python`, `go.mod`'s `go` directive line. Uses `toml`/`serde_json` (both already established dependencies elsewhere in this workspace — `orbit-core::config` already uses `toml`, `orbit-ipc` already uses `serde_json`) as loose `Value` parses, not hand-rolled parsing — workflow step 7's "well-established crate over reinventing" rung. `go.mod` isn't TOML/JSON; a plain line scan is the right-sized tool for its simple format, not a new dependency.
- **Node package-manager detection** — lockfile presence (`package-lock.json`→npm, `pnpm-lock.yaml`→pnpm, `yarn.lock`→yarn, `bun.lockb`→bun). Evidence-based, no new dependency.
- **Environment "validation," scoped honestly** — declared vs. actual shown side by side, plus a best-effort `matches: Option<bool>` computed only for the simple case (leading major-version-number extraction and comparison). Explicitly **not** a semver range solver (`^`, `~`, `>=` operators aren't evaluated) — named and documented as a heuristic, not asserted as a real constraint check, per directive §41.
- **Service/port discovery** — no new mechanism: a join of `ProcessList{workspace}` (GEN 3) and `NetConnections{workspace}` (GEN 7), filtered to `Listen` state, formatted as "this workspace's processes are listening on these ports right now." New `RequestBody::Services`/`orbit services <path>`.

## Explicitly deferred

- Full semver constraint evaluation (`^1.2.3`, `>=18 <20`, ...) — a real semver crate would be the right tool if this becomes a real need; not pulled in for a heuristic display.
- Python package-manager detection beyond the modern `pyproject.toml` standard (Poetry's older `tool.poetry` table, Pipenv's `Pipfile.lock`) — real ecosystems, smaller slice first.
- Environment *variables* (directive §14's other half) — no producer/consumer needs this yet; revisit when something does (likely GEN 11).
- Docker/WSL environment depth (container-internal toolchain versions) — `docker`/`wsl` are already-detected components; inspecting *inside* them is a materially bigger undertaking (HCS/WSL API calls) out of this generation's smallest useful slice.
- Environment *reproduction* (declaring, snapshotting, replaying an environment) — that's GEN 10/11 by name.

## Files touched

- `crates/orbit-workspace/Cargo.toml` — add `toml`, `serde_json` (already-established elsewhere in this workspace).
- `crates/orbit-workspace/src/lib.rs` — `ToolchainStatus`, `detect_toolchain_version()`, `declared_version()`, `package_manager()`, `environment()` (the function assembling a `WorkspaceGraph`'s components into a `Vec<ToolchainStatus>`).
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Environment { path }` / `ResponseBody::Environment`, `ToolchainStatusInfo`; `RequestBody::Services { workspace }` / `ResponseBody::Services`, `ServiceInfo`.
- `crates/orbit-core/src/server.rs` — handlers for both new requests.
- `crates/orbit-cli/src/main.rs` — `orbit env <path>`, `orbit services <path>`.
- `docs/adr/014-environment-engine.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [ ] `cargo build --workspace` clean.
- [ ] `cargo test --workspace` passes, including real (not mocked) tests: this repo's own `Cargo.toml` parsed for real, `rustc --version` actually invoked and its output actually parsed.
- [ ] Real binaries: `orbit env .` and `orbit services .` run against this repo and a real running Core show sane output.
- [ ] ADR-014 written.
- [ ] Status docs updated.
