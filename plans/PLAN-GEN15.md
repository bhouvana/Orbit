# GEN 15 Implementation Plan — Workspace Time Travel

Scope per roadmap (`CLAUDE.md` §32 GEN 15) and directive §16: "historical workspace state, environment/process/dependency/resource diff... the system must distinguish observed change from inferred cause. Never claim causality without evidence."

## The real constraint that shapes scope

Orbit has no automatic historical record. The event bus (GEN 4, ADR-011) is explicitly bounded, in-memory, and gone on Core restart — it was never meant to be "history," only recent live state. The **only** real, persisted historical corpus in this project is GEN 10's explicit, user-triggered snapshots (`orbit snapshot create`). "Workspace Time Travel" this generation means: build a real time-travel *view* over that real corpus — not invent a new automatic-capture mechanism, which would need its own real product decisions (how often? what retention/disk policy? — decisions this generation has no evidenced answer for, and isn't going to guess at, matching this project's own established discipline against speculative infrastructure).

## Scope (this generation only)

- **`Snapshot` gains `lockfiles: Vec<(String, String)>`** (orbit-snapshot, GEN 10 extended) — a hash (stdlib `DefaultHasher`, hex string, same pattern `default_storage_dir` already uses) per well-known lockfile found at the workspace root (`Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `poetry.lock`, `Pipfile.lock`, `go.sum`). This is the honest minimum for directive's "dependency diff": *whether* dependencies changed (the hash differs), not *what* changed inside them — parsing every ecosystem's lockfile format in depth would be a real, separate, much bigger undertaking, and isn't what "do not reinvent package managers" invites.
- **`SnapshotDiff` gains `dependencies_changed: Vec<String>`** — lockfile names whose hash differs (or whose presence differs) between two snapshots.
- **`orbit_snapshot::history(dir)`** — walks every saved snapshot for a workspace in chronological order and computes `diff()` (already real, from GEN 10) between each consecutive pair, producing a real timeline. No new comparison logic — the existing `diff()` function, called N-1 times instead of once.
- IPC: `RequestBody::SnapshotHistory{path}` / `ResponseBody::SnapshotHistory`. CLI: `orbit snapshot history <path>`.

## Explicitly deferred

- Any automatic/periodic snapshotting — a real, separate product decision (cadence, retention, disk growth) this generation has no evidenced basis for; `orbit snapshot create` stays explicit and user-triggered.
- Per-dependency version diffing (e.g. "left-pad went from 1.2.0 to 1.3.0") — the lockfile-hash signal only says *a* change happened, not what; a real future addition if it's ever worth the per-ecosystem parsing cost.
- Any causal claim about *why* something changed between two snapshots — directive §16 forbids it; `history()` reports observed diffs only, same as GEN 10's `diff()` already does.

## Files touched

- `crates/orbit-snapshot/src/lib.rs` — `lockfile_hashes()`, `Snapshot.lockfiles`, `SnapshotDiff.dependencies_changed`, `history()`, `SnapshotHistoryEntry`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::SnapshotHistory`, `ResponseBody::SnapshotHistory`, `SnapshotHistoryEntryInfo`; `SnapshotDiffInfo`/`SnapshotInfo` gain the new fields.
- `crates/orbit-core/src/server.rs` — one handler; `to_diff_info`/`to_snapshot_info` updated.
- `crates/orbit-cli/src/main.rs` — `orbit snapshot history <path>`.
- `docs/adr/018-workspace-time-travel.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [x] `cargo build --workspace` clean.
- [x] `cargo test --workspace` passes (123 tests, up from 116), including a real test: multiple real snapshots of this repo (one before, one after a real `Cargo.lock` change) run through `history()` and show a correct real diff.
- [x] Real binaries: `orbit snapshot history <path>` against a real multi-snapshot history of this repo — correctly reported `dependencies changed: Cargo.lock` after a real lockfile edit, `unchanged` for branch/commit.
- [x] Old snapshot JSON files (saved before this generation, no `lockfiles` field) still load correctly (`#[serde(default)]`) — tested directly.
- [x] ADR-018 written.
- [x] Status docs updated.
