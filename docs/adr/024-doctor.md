# ADR-024 — `orbit doctor` (post-roadmap)

Status: accepted
Generation: post-roadmap (not GEN 21 — see below)
Date: 2026-08-26

## Problem

User pitched an expansive "Orbit 2.0" vision after the roadmap's own capstone (GEN 20) completed: a kernel driver framework, `trace`/`replay`, `storage`/`network` subsystems, a GUI, and a large CLI subcommand tree. Real, worth pursuing in parts — but not as one undifferentiated wishlist. Asked the user which single piece to build first (`AskUserQuestion`); chose `orbit doctor`/`diagnose` expansion.

## Why this isn't "GEN 21"

`CLAUDE.md`'s own closing line after GEN 20: "Future work continues from here as real, evidenced follow-up... not as new numbered generations invented to fill space." The generational roadmap (directive §32) was a fixed, closed list; this work is real, genuinely useful, and gets the same rigor (plan, inspect, implement, verify, document, ADR) — but is tracked as its own named piece of work (`plans/PLAN-doctor.md`), not folded into a generation count that no longer exists.

## Context

Two parts of the pitched vision were flagged as real tensions before agreeing to build anything:

- **Re-opening the kernel driver question** contradicts GEN 6's real, measured conclusion (ETW sufficient, no minifilter justified) and directive §10's own gate ("why must this execute in kernel mode?"). Not resumed without new evidence — enthusiasm isn't evidence.
- **`orbit trace`/`replay`** (the pitch's own "flagship") needs a new paired start/end event model with real correlation IDs — something GEN 8's ADR-013 and GEN 12's ADR-015 both explicitly left unbuilt, naming the exact same gap. A real, generation-sized effort on its own, not folded into this smaller piece.

`orbit doctor`, by contrast, is real composition over what already exists (GEN 1 `Ping`, GEN 5-7 `Status`'s ETW flags, GEN 9 `Environment`, GEN 9 `Services`) plus one small, well-precedented new check.

## Decision

`orbit doctor [path]`: Core reachability (`Ping`) and telemetry status (`Status`) unconditionally; environment validation (reusing GEN 20's `validate` verdict logic against the existing `Environment` request) and workspace services (`Services`) only when a `path` is given; toolchain presence (`git`/`docker`/`wsl`, a real `--version` shellout per tool) always. Each check is independent and best-effort — one failing check doesn't stop the rest from running. A real, scriptable exit code: 0 only when Core is reachable and (if checked) every declared environment constraint matches; 1 otherwise, with the specific issue count printed.

Toolchain-presence checking reuses `orbit-snapshot`'s own `is_on_path` pattern (ADR-010: a plain `Command::new(program).arg("--version")`, no shell, no guessed install paths) — the third real use of this exact pattern in this codebase, not a new one invented for `doctor`.

**Deliberately not built**: port-conflict detection against a hardcoded "well-known ports" list (3000, 5432, 6379, ...), and filesystem-scanning for "installed but not on PATH" tools. Both would be exactly the kind of unverified, ecosystem-specific guessing this project's own history has repeatedly found wrong without a real manifest to source it from (ADR-010's Docker-image-name case, ADR-016's build-command case) — the same reasoning, applied a third time rather than relaxed because the feature sounds convenient.

## Implementation

- `crates/orbit-cli/src/main.rs` — `doctor()`, `USAGE` update. No new Core-side `RequestBody`/`ResponseBody` — every check is either a reuse of an existing request or a client-side shellout.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 132 tests, unchanged (CLI-only addition, no library code touched). Real binaries: `orbit doctor` with Core not running (real `FAIL`, real exit code 1); with Core running, no path (real `OK`/`INFO`, exit 0); with a path (real environment + services sections, both real, both exit 0 on this actual repo). `git`/`docker`/`wsl` all really detected present on this dev machine via real shellouts — consistent with GEN 11's own earlier finding that `docker --version` succeeds even with the daemon not running (this check only claims CLI presence, never daemon health, matching that already-established distinction).

## Performance implications

Negligible and not separately benchmarked — every IPC call reuses already-measured request paths (GEN 14/17/18); the three `--version` shellouts are real process spawns (tens-of-milliseconds class, per GEN 14's own findings about Windows process creation), acceptable for a manually-invoked diagnostic command, not a hot path.

## Security implications

None new — `doctor` is a real client of the exact same IPC protocol every other command uses, subject to the same GEN 17 ACL; the three toolchain shellouts are non-mutating presence probes only (`--version`, never anything that could install or modify).

## Failure modes

Every check degrades independently: a failed `Ping` still lets toolchain-presence and (if applicable) environment/services checks run; a failed `Environment`/`Services` call prints a `WARN` line and moves on rather than aborting the whole report.

## Alternatives rejected

Port-conflict detection and install-path scanning — see Decision. Folding this into a "GEN 21" — rejected per CLAUDE.md's own explicit closing framing; see "Why this isn't GEN 21."

## Limitations

**No daemon-health check for Docker** (`docker --version` succeeds even when the daemon isn't running — the same gap GEN 11 already documented, not newly introduced here, and not solved here either). **No install-location or PATH-repair suggestions** — deliberately deferred, see Decision. **Only three tools checked** (git/docker/wsl) — a real, fixed, small set; extending it to more ecosystems is a real, small, separate future addition, not attempted here.
