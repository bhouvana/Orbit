# GEN 10 Implementation Plan — Workspace Snapshots

Scope per roadmap (`CLAUDE.md` §32 GEN 10) and directive §15: "Creation, inspection, comparison. Milestone: answer 'what changed between two workspace states?'" **Not** reproduction (GEN 11's job, explicitly separate) and **not** historical/automatic time-travel across the event corpus (GEN 15's separate, bigger job) — GEN 10 is: the user explicitly asks for a snapshot, twice, and asks for the diff between those two specific snapshots.

## The highest-risk decision: persistence

Every prior generation's data has been query-fresh or in-memory-bounded (ADR-011: "events live only in memory, only for the lifetime of the process"). ADR-011 itself flagged this as expected to be revisited here: "a snapshot's whole purpose is to be retained, which is the opposite default from an event." GEN 10 is this project's **first on-disk persistence**, a real new architectural surface, not a routine addition — worth naming explicitly (workflow step 3) rather than treated as just another field.

**Decision (default chosen, not asked — an ordinary implementation choice given `Config`'s existing precedent, not a §44 architectural fork):** one JSON file per snapshot (human-inspectable without the CLI — directly serves the "inspection" milestone), under `%LOCALAPPDATA%\Orbit\snapshots\<hashed-workspace-id>\<unix-timestamp>.json`, mirroring `Config::default_path()`'s existing `%LOCALAPPDATA%\Orbit\...` convention. `Workspace::id()` is the canonicalized path *string* (not a hash — confirmed by reading `orbit-core::workspace`), so it isn't filesystem-safe as a directory name; a `DefaultHasher` (stdlib, no new dependency) hash of it becomes the directory name, while the real path is still recorded inside the snapshot's own JSON content for human inspection.

## Scope (this generation only)

- **New crate `orbit-snapshot`** — already reserved for this generation in `docs/repo-structure.md`. Owns `Snapshot` (the captured shape), `create()`, `save()`/`load()`, `list_for_workspace()`, `diff()`. `orbit-core` wires it via new IPC requests, same layering every prior generation used (business logic in a dedicated crate, Core is IPC glue).
- **What one snapshot captures** — reusing existing mechanisms, no new one: workspace root/id, Git branch + **commit hash** (new: `orbit_workspace::git_commit()`, extending GEN 2's no-shellout `.git/HEAD` reading with ref resolution — directive §15 lists "source revision" first), detected components (GEN 2), toolchain/declared-version status (GEN 9's `environment()`), this workspace's own processes (GEN 3's `for_workspace`, name/pid/image path only — not full command lines, same redaction stance ADR-006 already established), listening services (GEN 9's `Services` join), timestamp.
- **Deliberately excluded from snapshot content**: environment variable *values* (directive §31 — never captured unless explicitly opted in, and nothing opts in this generation), file contents, full process command lines. Named in ADR-009, not silently dropped.
- **`diff()`** — a single generic `diff_by_key` helper (added-since-a, removed-since-a, keyed by whatever makes sense per field: component kind, process name, port) reused across every comparable list, instead of bespoke diff logic per field.
- IPC: `RequestBody::SnapshotCreate{path}`, `SnapshotList{path}`, `SnapshotShow{path, id}`, `SnapshotDiff{path, id_a, id_b}`. CLI: `orbit snapshot create|list|show|diff <path> [id ...]`.

## Explicitly deferred

- Reproduction/replay of a snapshot (GEN 11, by name).
- Automatic historical tracking / "what changed since an hour ago" without an explicit snapshot (GEN 15's Workspace Time Travel — a materially bigger capability using the event corpus, not this generation's job).
- Snapshot retention policy beyond "kept until manually deleted" — no automatic pruning; a real policy needs real usage data first, same reasoning ADR-011 used for GEN 4's default capacity.
- Container/WSL-internal state capture — those components are detected, not introspected (same limitation ADR-014 already named for `environment()`).
- Cross-machine snapshot comparison / portability guarantees — nothing here claims a snapshot means the same thing read back on a different machine.

## Files touched

- `crates/orbit-snapshot/` (new crate) — `Snapshot`, `ProcessSnapshot`, `ServiceSnapshot`, `SnapshotDiff`, `create()`, `save()`, `load()`, `list_for_workspace()`, `diff()`, `storage_dir()`.
- `crates/orbit-workspace/src/lib.rs` — `git_commit()`.
- `crates/orbit-ipc/src/lib.rs` — 4 new `RequestBody`/`ResponseBody` variants and their wire DTOs.
- `crates/orbit-core/src/server.rs` — 4 new handlers.
- `crates/orbit-cli/src/main.rs` — `orbit snapshot <create|list|show|diff>`.
- `Cargo.toml` (workspace root) — add `orbit-snapshot` to `members`.
- `docs/adr/009-snapshot-model.md` (new, written after verification).
- `docs/repo-structure.md`, `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end. `docs/threat-model.md` — this is the first generation with a real on-disk artifact containing workspace/process/toolchain data; worth a short update, not a rewrite.

## Exit criteria

- [ ] `cargo build --workspace` clean.
- [ ] `cargo test --workspace` passes, including real (not mocked) round-trip tests: create a real snapshot of this repo, save it, load it back, diff it against itself (expect empty diff) and against a second real snapshot after a real change (expect a real, correct diff).
- [ ] Real binaries: `orbit snapshot create .`, `orbit snapshot list .`, `orbit snapshot show . <id>`, `orbit snapshot diff . <id1> <id2>` all run against this repo with real Core.
- [ ] ADR-009 written.
- [ ] Status docs updated.
