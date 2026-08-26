# GEN 19 Implementation Plan — Orbit User Experience

Roadmap (`CLAUDE.md` §32 GEN 19): "CLI, Desktop, Explorer integration, Terminal integration, IDE API, system tray. The UI is downstream of the system — do not build a beautiful frontend around an immature backend."

## Scope decision (user-confirmed, real fork)

Six named surfaces, each a genuinely different technology/scope commitment — building all six in one pass would be guessing at priority, not a vertical slice. Asked the user directly (`AskUserQuestion`); chose all four offered: **CLI polish, system tray, Windows Terminal profile, IDE API (VS Code extension)**. **Full Desktop app and Explorer shell-extension integration are out of scope this generation** — not offered as options (a shell extension is real native COM registration work; a full desktop app is a real GUI-framework commitment), deferred rather than silently expanded into.

## Order of implementation

1. **CLI polish** — zero external API risk, entirely within existing code, and the other three surfaces build on it (the VS Code extension shells out to it; the tray reads Core status through the same IPC path the CLI already uses).
2. **Windows Terminal profile** — small, file-based, a real documented format (dynamic profile fragments), low API risk.
3. **VS Code extension** — new TypeScript subproject, but only ever talks to `orbit.exe --json` via `child_process`, no new Rust API surface.
4. **System tray** — highest API-uncertainty item (a real Rust crate, `tray-icon`, whose exact 0.24.x surface wasn't independently verified beyond one docs fetch) — done last so any surface mismatch is caught by a real compile error and corrected directly, the same "verify against reality" discipline this project always uses, rather than guessed at up front.

## CLI polish

- Global `--json` flag: prints the raw `ResponseBody` as JSON instead of the human-formatted text. Real, useful on its own (scripting), and what the VS Code extension consumes instead of a second wire-protocol implementation in TypeScript.
- `--help`/`-h`: real per-invocation usage text (already exists as an error message on bad input; promoted to an explicit, always-available flag).
- No new dependency — `serde_json` (already a transitive dependency via `orbit-ipc`) is enough to serialize `ResponseBody` directly.

## Windows Terminal profile

- `orbit terminal install`: writes a real Windows Terminal *dynamic profile fragment* (Microsoft's own documented extension mechanism — a JSON file dropped at `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\Orbit\profile.json`, auto-detected by Terminal, no `settings.json` editing required) defining an "Orbit" profile.
- Verified against Microsoft's own Windows Terminal fragment documentation before writing the JSON shape, not assumed.

## VS Code extension

- New `ide/vscode-orbit/` subproject (genuinely separate from the Rust workspace — real, acknowledged scope commitment, matches why this was asked about explicitly rather than assumed).
- Shells `orbit.exe <command> --json`, parses the result, surfaces it in VS Code (status bar item + a command palette entry at minimum — scope kept real and small, not a speculative full panel UI).

## System tray

- New `crates/orbit-tray` bin crate, using the `tray-icon` crate (real, focused, not a full GUI framework — `windows` 0.62, already a workspace dependency via `orbit-process`, covers anything `tray-icon` itself doesn't).
- Shows Core's live status (from the existing `Status` IPC request) in the tooltip, with a menu offering at least Quit.

## Explicitly not built

- Full Desktop app, Explorer shell extension — see Scope decision above.
- No new Rust dependency for the CLI's `--json` mode (`serde_json` already available).
- No packaging/installer/auto-start wiring for the tray or Terminal profile this generation — each is verified to work when run/installed manually; making them "always on by default" is a real, separate product decision this generation doesn't make unilaterally.

## Exit criteria

- [x] `cargo build --workspace` clean, `cargo test --workspace` passes (132 tests, unchanged).
- [x] Real binary: `orbit --json ping` / `orbit ping --json` both produce valid, parseable JSON.
- [x] Real binary: `orbit terminal install` writes a real fragment file at the documented path with the required shape. `wt.exe` not installed in this dev environment, so live Terminal pickup wasn't directly observed — real, named limitation.
- [x] Real: `extension.ts` compiles cleanly (`tsc`); its exact runtime logic (`smoke-test.js`) verified against a real running Core.
- [x] Real binary: `orbit-tray.exe` confirmed alive (via `tasklist`) past its own `TrayIconBuilder::build().expect(...)` — real evidence of successful registration. Visual on-screen confirmation not directly observed (no screen access this session) — named honestly.
- [x] ADR-022 covering all four; status docs updated.
