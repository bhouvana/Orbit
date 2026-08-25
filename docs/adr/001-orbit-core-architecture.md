# ADR-001 — Orbit Core Architecture

Status: accepted
Generation: GEN 1
Date: 2026-08-25

## Problem

Orbit needs a long-lived local process that owns workspace/config state and answers requests from clients (starting with the CLI). Nothing existed yet — GEN 0 was research only.

## Context

Directive §7 calls for an "Orbit Core" layer beneath CLI/GUI/IDE surfaces. Directive §8 prefers Rust for this layer. `docs/repo-structure.md` (GEN 0) pre-committed to a `crates/orbit-core` + `crates/orbit-cli` + `crates/orbit-ipc` split.

## Options considered

- **Single binary, CLI and server in one process, in-process calls.** Rejected: defeats the point of a persistent Core that many future clients (IDE integrations, GUI, GEN 19) talk to independently of any one CLI invocation.
- **Windows Service (SCM-registered) from GEN 1.** Rejected for now: adds install/uninstall/SCM-lifecycle code before there's anything worth keeping alive unattended. Directive's own milestone wording allows "service/application" — chose application.
- **Plain foreground process listening on a local socket, started/stopped manually.** Chosen.

## Decision

`orbit-core` is a library crate (`orbit_core`) plus a thin binary. The library exposes `config`, `workspace`, and `server` modules; the binary just loads config and calls `server::run`. This split exists so the integration tests exercise the real server via a library call, not by spawning and scraping a subprocess.

## Implementation

- `crates/orbit-core/src/workspace.rs` — `Workspace::identify(path)` canonicalizes a path into a stable id. No content fingerprinting yet (that's GEN 2).
- `crates/orbit-core/src/config.rs` — `Config` (currently just `log_level`), loaded from `%LOCALAPPDATA%\Orbit\config.toml` via `toml`; a missing file yields defaults, a malformed one is an error.
- `crates/orbit-core/src/server.rs` — one thread per connection, one request per connection (see ADR-002).
- `crates/orbit-core/src/main.rs` — loads config, prints startup banner, calls `server::run`, blocks forever.

## Verification

`cargo test --workspace`: 5 unit tests (workspace identity stability/failure, config default/malformed/override) + 6 integration tests against a real server thread (`crates/orbit-core/tests/ipc_roundtrip.rs`). All pass. Also manually verified with the built `orbit-core.exe`/`orbit.exe` binaries talking over a real Windows named pipe (ping/status/workspace/missing-path/no-args all returned expected output).

## Performance implications

Not measured — GEN 1 traffic is a handful of manual CLI invocations. No benchmark exists yet; one is warranted starting GEN 4/5 when event volume becomes real.

## Security implications

Core is currently unprivileged and only serves Ping/Status/WorkspaceId — no secrets, no privileged Windows APIs touched. The IPC surface follows the constraints `docs/threat-model.md` set in GEN 0 (see ADR-002). Core does not yet run elevated; that only becomes necessary at GEN 5 (kernel ETW consumption), at which point the threat model's confused-deputy mitigation must actually be implemented, not just documented.

## Failure modes

- Missing/malformed config: handled (see `config.rs` tests) — malformed config is a startup error, not a silent fallback.
- Server crash: no supervision/restart exists. A crashed Core simply stops answering; the CLI's "cannot reach orbit-core" error is the only signal today. GEN 16 ("Failure and Recovery") is where this gets real treatment.
- No graceful shutdown: killing the process is the only way to stop it. Acceptable for a manually-run foreground application; revisit if/when a Windows Service wrapper is added.

## Alternatives rejected

See "Options considered" above.

## Limitations

No process supervision, no Windows Service registration, no multi-client concurrency testing beyond what the sequential integration tests exercise, no logging framework (just `println!` for the startup banner). None of these block GEN 2.
