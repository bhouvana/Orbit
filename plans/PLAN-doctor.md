# Post-Roadmap: `orbit doctor` — Environment Health Checks

Not a numbered generation — CLAUDE.md's own closing line: "Future work continues from here as real, evidenced follow-up... not as new numbered generations invented to fill space." Same workflow discipline applies regardless (plan → implement → verify → document).

## Origin

User pitched an "Orbit 2.0" vision (kernel driver framework, `trace`/`replay`, `storage`/`network` subsystems, GUI, dozens of CLI subtrees). Real tension flagged before agreeing to anything: re-opening the kernel driver question contradicts GEN 6's real, measured conclusion (ETW sufficient, no minifilter justified) and CLAUDE.md §10's own gate — not something to resume on enthusiasm. `orbit trace`/`replay` needs a new paired start/end event model GEN 8/12 explicitly left unbuilt — a real, separate, generation-sized effort. Asked the user which single piece to actually start on; chose `orbit doctor`/`diagnose` expansion — real composition over what exists, lowest risk.

## Scope

`orbit doctor [path]` — a real health-check report, not a new mechanism:

- **Core reachability**: real `Ping`, reports pid/version, or "not running" with a real, safe suggestion (`start orbit-core.exe`).
- **Telemetry status**: real `Status`, reports ETW process/file/network active or not (already real data, GEN 5-7).
- **Environment** (only when `path` given): reuses the existing `Environment` request, same pass/fail verdict logic `orbit validate` already established (GEN 20) — not a second implementation.
- **Toolchain presence** (git/docker/wsl): a real `--version` shellout per tool, client-side, no IPC — the exact same `is_on_path` pattern `orbit-snapshot` already uses for `rustup`/`wsl` (ADR-010), reused a third time, not reinvented.
- **Workspace services** (only when `path` given): reuses the existing `Services` request.

## Explicitly not built

- **No port-conflict detection against a "well-known ports" list.** Guessing which ports a workspace "should" have (3000, 5432, 6379, ...) with no real manifest to source it from is exactly the kind of unverified assumption this project's own history (ADR-010's Docker-image-name case, GEN 13's build-command case) has repeatedly found wrong. Real, honest scope instead: `doctor` shows the workspace's own services as-is; a developer can already see if something unexpected is listening.
- **No filesystem scanning for "installed but not on PATH" tools.** Real, useful idea in principle, but scanning common install directories per ecosystem is exactly the fragile, ecosystem-specific guessing this project avoids without a real manifest driving it. Deferred, not built.
- **No new Core-side `RequestBody`/`ResponseBody` variant.** Every check above is either a reuse of an existing request or a client-side shellout — zero new wire protocol surface.

## Files touched

- `crates/orbit-cli/src/main.rs` — `doctor()`, `USAGE` update.
- `docs/adr/024-doctor.md` (new).
- `CLAUDE.md`, `README.md` — a short "post-roadmap work" note, not a new numbered generation.

## Exit criteria

- [x] `cargo build --workspace` clean, `cargo test --workspace` passes (132 tests, unchanged).
- [x] Real binary: `orbit doctor` with Core not running (real FAIL, exit 1), with Core running and no path (exit 0), and with a path (real environment + services sections, exit 0).
- [x] ADR-024 written; status docs updated honestly (not framed as a new generation).
