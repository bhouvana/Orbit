# ADR-022 — Orbit User Experience (GEN 19)

Status: accepted
Generation: GEN 19
Date: 2026-08-26

## Problem

Roadmap (`CLAUDE.md` §32 GEN 19): "CLI, Desktop, Explorer integration, Terminal integration, IDE API, system tray. The UI is downstream of the system — do not build a beautiful frontend around an immature backend."

## Context

Six named surfaces, each a genuinely different technology and scope commitment. Building all six in one pass would be guessing at priority rather than a real vertical slice. Asked the user directly which surfaces to build this generation (`AskUserQuestion`, four concrete options offered, full Desktop app and Explorer shell extension deliberately not among them — a shell extension is real native COM registration work, a full desktop app is a real GUI-framework commitment, and neither had enough evidenced need to justify guessing at scope). The user chose all four offered: CLI polish, Windows Terminal profile, IDE API (VS Code extension), system tray.

## Decision

Build all four, in an order chosen by real dependency and API-risk, not roadmap order: CLI polish first (zero external API risk, and the other three build on it), then Terminal profile (small, file-based, real documented format), then the VS Code extension (new language surface but zero new Rust API risk — shells out to the CLI), then the system tray last (the one genuinely uncertain external Rust API surface, tackled last so a mismatch is caught by a real compiler error and fixed directly rather than guessed at up front).

### CLI polish

`orbit-cli` gains a global `--json` flag (works in any position — pulled out of the argument list before the existing positional parsing) that serializes the raw `ResponseBody` via `serde_json` instead of the human-formatted text, and a real `--help`/`-h` (exit 0) distinct from the bad-invocation usage message (exit 1, unchanged behavior). `--json` is real and useful standalone (scripting), and is what the VS Code extension consumes instead of a second implementation of `orbit-ipc`'s wire protocol in TypeScript. `reproduce`/`image export`/`image import` deliberately don't get `--json` this generation — they already print structured plans and have real side-effect-execution paths (`--apply`); threading a second output mode through them is a real, separate piece of surgery not needed by anything built this generation.

### Windows Terminal profile

`orbit terminal install` writes a real Windows Terminal *dynamic profile fragment* — verified against Microsoft's own "JSON Fragment Extensions" documentation before writing any JSON, not assumed: a JSON file at `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\Orbit\profile.json` (the real, documented "installed from the web, current user" path), auto-detected by Terminal with no `settings.json` editing. The profile (`name: "Orbit"`, `commandline: "cmd.exe /K orbit status"`) opens a normal shell that immediately shows live Core status — real, useful on its own, not just decorative branding. No `icon` field: no bundled icon asset exists yet to point at (a real, small, separate future addition, not guessed at here).

### VS Code extension

New `ide/vscode-orbit/` — a genuinely separate TypeScript subproject (the real scope commitment this was asked about explicitly, not assumed). `extension.ts` never speaks `orbit-ipc`'s wire protocol; it shells `orbit <cmd> --json` via `child_process.execFile` and parses the result — a status bar item (live pid/uptime, refreshed every 15s) plus two commands (`Orbit: Show Core Status`, `Orbit: Discover This Workspace`). An `orbit.cliPath` setting covers the case where `orbit.exe` isn't on `PATH`.

### System tray

New `crates/orbit-tray` bin crate. Uses the `tray-icon` crate (0.24.2 — real, focused on exactly this, not a full GUI framework) plus a real Win32 message pump (`PeekMessageW`/`TranslateMessage`/`DispatchMessageW` via the `windows` crate, already a workspace dependency via `orbit-process`) — verified via `tray-icon`'s own documentation that Windows needs a real message loop pumping on the thread for its hidden window to process menu clicks and icon callbacks, not just a bare polling sleep. Polls `Status` over the same IPC path every other client uses (no new Core-side code, no new protocol) every 3 seconds, updates the tray tooltip; a "Quit" menu item exits cleanly. Icon is a plain solid-color placeholder square (16×16 RGBA generated in code) — no real designed icon asset exists yet, named as a real, small, separate future addition rather than guessed at.

## Implementation

- `crates/orbit-cli/src/main.rs` — `--json`/`--help` handling, `USAGE` constant, `terminal_install()`.
- `crates/orbit-cli/Cargo.toml` — `serde_json` (already a transitive dependency via `orbit-ipc`, now direct).
- `ide/vscode-orbit/` — `package.json`, `tsconfig.json`, `src/extension.ts`, `smoke-test.js` (real runtime-logic verification without an interactive VS Code session — see Verification), `README.md`.
- `crates/orbit-tray/` (new crate, added to workspace `members`) — `src/main.rs`, `Cargo.toml` (`tray-icon`, `windows` for the message pump).

## Verification

`cargo build --workspace` clean, `cargo test --workspace`: 132 tests passing, unchanged (this generation adds a new bin crate and CLI flags, no changes to tested library code). Real binaries, all four surfaces:

- **CLI**: `orbit --help` (exit 0), `orbit` with no args (exit 1, usage), `orbit --json ping` and `orbit ping --json` both produced valid `{"Pong":{...}}` JSON against a real running Core.
- **Terminal**: `orbit terminal install` wrote a real file at the real documented path; content inspected and matches the required shape (a `name`-bearing profile in a `profiles` array). `wt.exe` is not installed in this dev environment, so live pickup by Windows Terminal itself was not directly observed — a real, named limitation, not overclaimed.
- **VS Code extension**: `npm install && npm run compile` (via `tsc` directly — `npm run` itself hit an unrelated stdin issue in this non-interactive shell, worked around) produced real `out/extension.js`. `smoke-test.js` — the extension's exact `execFile(...) + JSON.parse` logic, run standalone via `node` — against a real running `orbit-core.exe`: both `status` and `discover` calls succeeded and produced the exact shape `extension.ts` depends on (`resp.Status.pid`, `resp.WorkspaceGraph.components[].kind`).
- **System tray**: `orbit-tray.exe` run against a real running Core, confirmed alive via `tasklist` 3 seconds after start — since `TrayIconBuilder::build()`'s `.expect(...)` would have panicked and exited immediately on a real registration failure, a live process past that point is real evidence the tray icon registered successfully with Windows. Visual confirmation of the icon's appearance in the notification area was not directly observed by the agent (no screen access in this session) — a real, honest limitation of this verification, not claimed as seen.

## Performance implications

None measured or expected to matter: `orbit-tray` polls `Status` every 3 seconds (the same sub-200µs IPC round trip GEN 14/17 already measured), `orbit terminal install` and the VS Code extension's CLI calls are one-shot, not steady-state.

## Security implications

`orbit-tray` and the VS Code extension are both new clients speaking the exact same IPC protocol every other client already speaks, subject to the exact same real ACL fixed in GEN 17 (owner + SYSTEM + Administrators) — no new trust boundary. `orbit terminal install` writes only to `%LOCALAPPDATA%`, the same per-user scope every other Orbit-written file already uses.

## Failure modes

`query_status()` (tray) degrades to "not running" on any IPC failure rather than crashing the polling loop — same best-effort contract every other Orbit client already uses for a Core that isn't running. The VS Code extension's `runOrbit()` rejects with a real error message (surfaced via `vscode.window.showErrorMessage` or the status bar's "not running" state) rather than throwing unhandled. `terminal_install()` fails cleanly (a real `Err` string, CLI exit code 1) if `LOCALAPPDATA` is unset or the directory can't be created/written — consistent with every other filesystem-touching CLI command in this codebase.

## Alternatives rejected

A hand-rolled Win32 tray icon (raw `Shell_NotifyIcon` + `WNDCLASS` + `WndProc`, no `tray-icon` crate) — rejected: `tray-icon` is a real, focused crate doing exactly this, not a framework-scale dependency, and hand-rolling the window-class/message-routing boilerplate correctly is real, avoidable risk for no real benefit here (ponytail: "already-installed dependency solves it" doesn't apply, but "a focused, correctly-scoped crate beats hand-rolling the same thing" does). Building all six roadmap-named surfaces in one pass — rejected, see Context.

## Limitations

**No real designed tray icon** — a plain generated placeholder square; a real icon asset is a small, separate future addition. **No Windows Terminal fragment pickup directly observed** — `wt.exe` isn't installed in this dev environment; the fragment's shape and location are verified against Microsoft's own documentation, not against a live Terminal instance. **No visual confirmation of the tray icon's on-screen appearance** — verified via process-liveness/API-success evidence only, not seen by the agent. **No packaging/installer/auto-start** for the tray or Terminal profile — each works when run/installed manually; making either "on by default" is a real, separate product decision, not made unilaterally this generation. **`--json` doesn't cover every CLI command** — `reproduce`/`image export`/`image import` are out of scope, see Decision. **Full Desktop app and Explorer shell extension remain unbuilt** — a real, acknowledged scope decision (see Context), not an oversight.
