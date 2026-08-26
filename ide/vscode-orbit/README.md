# Orbit for VS Code

GEN 19 (directive §32, "IDE API"). A small status-bar + command extension that shells out to the real `orbit` CLI (`--json`, added the same generation) — it never re-implements `orbit-ipc`'s wire protocol in TypeScript.

- Status bar item: live Core pid/uptime, refreshed every 15s, click to re-check and see full status.
- `Orbit: Show Core Status` / `Orbit: Discover This Workspace` commands.
- `orbit.cliPath` setting if `orbit.exe` isn't on `PATH`.

## Develop

```
npm install
npm run compile
```

Then `F5` in VS Code (Extension Development Host) to run it interactively — not exercised in this repo's own automated checks (no interactive VS Code session available there).

## Real verification without an interactive VS Code session

`smoke-test.js` calls the exact same `execFile('orbit', [...args, '--json'])` + `JSON.parse` logic `extension.ts` uses, directly against a real running `orbit-core.exe`, and checks the response shape the extension actually depends on:

```
# from crates\orbit-core\..\..\target\debug: start orbit-core.exe first
node smoke-test.js
```
