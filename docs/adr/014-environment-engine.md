# ADR-014 — Environment Engine (GEN 9)

Status: accepted
Generation: GEN 9
Date: 2026-08-25

## Problem

GEN 2 tells Orbit *what ecosystems* a workspace contains (Rust, Node, ...). It says nothing about *what version* of each toolchain the workspace actually needs versus what's actually installed, which package manager is in play, or what ports the workspace's own processes are actually listening on right now. Directive §14/§32 GEN 9 asks for exactly this: toolchain/package-manager detection, environment validation, service/port discovery.

## Context

Everything this generation needs already exists as data or mechanism: `orbit_workspace::discover()` (GEN 2) already found the evidence files (`Cargo.toml`, `package.json`, ...) this generation reads one more field from; `ProcessGraph::for_workspace` (GEN 3) and `orbit_process::snapshot_connections` (GEN 7) already give per-workspace process and connection data GEN 9's service discovery just joins. No new mechanism class — this generation is real data extraction and correlation, not a new subsystem.

## Options considered

- **A real semver-range crate** (`semver`) to properly evaluate `>=18`, `^1.2.3` against an installed version. Rejected for this generation: real, useful, but real scope — a full range-constraint check needs correctly parsing each ecosystem's own (slightly different) range syntax (npm's `^`/`~` semantics differ from Cargo's caret defaults). A crude `major.minor` string-equality heuristic, explicitly documented as not a range solver, is this generation's honestly-scoped slice; upgrade when a real consumer needs the precision (directive §41 — don't overclaim what's built).
- **Hand-parsing `Cargo.toml`/`package.json`/`pyproject.toml`** with custom string scanning instead of a real parser. Rejected — `toml`/`serde_json` are already established dependencies elsewhere in this exact workspace (`orbit-core::config`, `orbit-ipc`); reusing them for a one-field `Value` lookup is workflow step 7's "well-established crate over reinventing" rung, not a new dependency burden.
- **A new `orbit-environment` crate.** Rejected — `docs/repo-structure.md` doesn't reserve one, and this generation's actual surface (a handful of functions reading data GEN 2/3/7 already produce) doesn't justify a new compilation unit; it extends `orbit-workspace` (the crate that already owns "what does this workspace declare") directly.
- **Service discovery via `docker-compose.yml` parsing** (declared ports) instead of live connection data. Rejected — GEN 7's `NetConnections` already answers "what's actually listening right now" with zero new dependencies or parsing; a compose-file parser would answer a *different*, narrower question (declared, not actual) with real new complexity (YAML parsing, compose schema knowledge) for a generation that doesn't need it yet.

## Decision

`orbit-workspace` gains `ToolchainStatus` and `environment(&WorkspaceGraph) -> Vec<ToolchainStatus>`. For each component whose kind has a real, canonical version command (`VERSION_COMMANDS`: Rust/Node/Python/Go/Java/.NET — Git/C++/Docker/WSL deliberately excluded, not misreported), it resolves:
- **`actual`** via the ecosystem's own `--version`-style command (`std::process::Command`, best-effort, `None` if the binary isn't on `PATH`).
- **`declared`** by reading the one standard version-requirement field from the same manifest `discover()` already found (`Cargo.toml`'s `rust-version`, `package.json`'s `engines.node`, `pyproject.toml`'s `project.requires-python`, `go.mod`'s `go` directive).
- **`matches`** — a deliberately crude `Option<bool>`: `Some(true)` only when a `major.minor` numeric token extracted from both sides is identical. Not a semver range solver, documented as such.
- **`package_manager`** (Node only) — lockfile presence (`pnpm-lock.yaml`/`yarn.lock`/`bun.lockb`/`package-lock.json`).

`RequestBody::Services`/`orbit services` is not a new mechanism: it joins `ProcessList{workspace}` and `NetConnections{workspace}` (filtered to `TcpState::Listen`), reporting each workspace process's name next to the port it's listening on.

## Implementation

- `crates/orbit-workspace/Cargo.toml` — `toml`, `serde_json` added (both already used elsewhere in this workspace).
- `crates/orbit-workspace/src/lib.rs` — `ToolchainStatus`, `VERSION_COMMANDS`, `detect_toolchain_version()`, `declared_version()`, `node_package_manager()`, `version_key()`, `compute_matches()`, `environment()`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Environment`/`ResponseBody::Environment`/`ToolchainStatusInfo`; `RequestBody::Services`/`ResponseBody::Services`/`ServiceInfo`.
- `crates/orbit-core/src/server.rs` — both handlers; `Services` builds a `pid → name` map from `for_workspace` and joins it against `Listen`-state connections.
- `crates/orbit-cli/src/main.rs` — `orbit env <path>`, `orbit services [workspace-path]`.

## Verification

`cargo test --workspace`: 71 tests (up from 53), all pass, almost entirely real (not mocked) checks: `detect_toolchain_version_finds_the_real_rustc_on_this_dev_machine` shells out to the real `rustc` this workspace itself is built with; `environment_reports_a_real_rust_toolchain_status_for_this_repo` runs `environment()` against this repo's own real `Cargo.toml` over real IPC; `services_includes_a_real_listener_this_test_opens` binds a real socket and confirms it's found, named, by the join. `version_key`/`compute_matches` are pure-logic unit tests (deterministic, no I/O needed or wanted there).

**A real bug caught by running the actual binary against this repo (workflow step 9, not skipped):** the first cut of `environment()` included every detected component, so `orbit env .` reported `git: actual=not found on PATH` — misleading, since Git was never looked for (no canonical `--version` concept this generation models) and the text implied a failed lookup that never happened. Fixed by filtering `environment()`'s output to only components `VERSION_COMMANDS` actually covers; verified both by a new unit test (`environment_excludes_components_with_no_version_command`) and by re-running the real binary against this repo, which now shows only `rust`.

Real binaries, unelevated: `orbit env .` against this repo shows `rust declared=- actual=rustc 1.96.0 (...) unknown` (`declared: None` is correct — this repo's root `Cargo.toml` is a `[workspace]` manifest with no `package.rust-version` field, not a bug); `orbit services` against the live machine shows real processes (`postgres.exe`, `mysqld.exe`, `Code.exe`, `java.exe`, ...) correctly joined to their real listening ports, no elevation needed.

## Performance implications

Not measured. `detect_toolchain_version` spawns one subprocess per covered component per `Environment` request — bounded by request rate and component count (typically 1-3 per workspace), not a hot path.

## Security implications

No new trust boundary. `Command::new(bin)` with a fixed, hardcoded binary name and fixed argument list per ecosystem (`VERSION_COMMANDS`) — never user-supplied, so this isn't a command-injection surface; the workspace `path` argument only ever reaches `fs::read_to_string`/`Path::join` (manifest parsing), never a shell.

## Failure modes

Missing toolchain binary, missing/malformed manifest field, missing lockfile → `None` at every point, never a panic or `Err` — same best-effort-per-item pattern as every prior generation's enrichment code. `Environment`/`Services` only return `Response::error` when the underlying mechanism itself fails (`discover()`'s `fs::read_dir`, `snapshot()`'s `CreateToolhelp32Snapshot`, `snapshot_connections()`'s IP Helper call) — verified by `environment_for_a_missing_path_is_an_error_response_not_a_crash` and `services_filtered_by_a_bogus_workspace_path_is_an_empty_list_not_an_error`.

## Alternatives rejected

See "Options considered."

## Limitations

Semver ranges aren't evaluated — see Options considered; `matches` is a documented heuristic, not a real constraint check, and can report a false mismatch for a satisfied range (`>=3.10` vs installed `3.12`). Python package-manager detection isn't implemented (only Node's lockfile-based detection is) — a real, smaller-first scope cut, not an oversight (PLAN-GEN9.md). No environment-variable modeling (directive §14's other half) — nothing needs it yet. No Docker/WSL-internal toolchain inspection — those components are detected, not introspected. `Services` inherits GEN 7/8's already-documented scoping gaps (system-wide ETW capture, bus-capacity limits) — it's built entirely on the *point-in-time* IP Helper/Toolhelp mechanisms, not the live ETW traces, so those specific gaps don't apply here, but it does inherit `for_workspace`'s existing path-containment-only limitation (ADR-004) — a globally-installed toolchain binary invoked against a workspace, or a process whose CWD is the workspace but whose image lives elsewhere, won't be attributed to it.
