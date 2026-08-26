# ADR-009 — Snapshot Model (GEN 10)

Status: accepted
Generation: GEN 10
Date: 2026-08-25

## Problem

Every prior generation answers "what's happening right now" (a live query or trace). None can answer "what did this workspace look like an hour ago, and what changed since." Directive §15/§32 GEN 10 asks for exactly this: creation, inspection, comparison — the milestone is "answer 'what changed between two workspace states?'"

## Context

`docs/repo-structure.md` already reserved `crates/orbit-snapshot/` for this generation, unlike GEN 7-9 which extended existing crates. ADR-011 (GEN 4's telemetry retention policy) explicitly anticipated this moment: "a snapshot's whole purpose is to be retained, which is the opposite default from an event" — GEN 4's in-memory-only policy was never meant to cover this. This is this project's **first on-disk persistence** — a real new architectural surface, not a routine field addition, named explicitly per workflow step 3 rather than treated as incidental.

## Options considered

- **What a snapshot captures.** Directive §15 lists source revision, toolchain versions, package versions, environment configuration, services, ports, workspace metadata. Environment *variable values* are deliberately excluded — directive §31 (Privacy) already requires opt-in before capturing those, and nothing opts in this generation; capturing them "because the directive mentions environment configuration" would violate the more specific privacy constraint. File contents and full process command lines are excluded for the same reason ADR-006 already gave for ETW process events (a command line can contain a literal secret).
- **Persistence format: one JSON file per snapshot** (chosen) vs. a single append-only log file, vs. a small embedded database (SQLite). A single log file or a database would need a real query/compaction story this generation doesn't need yet (a workspace takes a handful of snapshots, not thousands) and wouldn't serve the "inspection" milestone as directly — a JSON file is inspectable with a text editor, no tooling required. Revisit if snapshot volume or query needs ever grow past "list ids, load one, diff two."
- **Storage location and addressing.** `Workspace::id()` (`orbit-core::workspace`) turned out, on inspection, to be the canonicalized path *string*, not a hash — not filesystem-safe as a single path segment. A `DefaultHasher` hash of it (stdlib, not cryptographic — filesystem-safe uniqueness is the only requirement) becomes the storage directory name under `%LOCALAPPDATA%\Orbit\snapshots\`, mirroring `Config::default_path()`'s existing convention; the real path is still recorded inside every snapshot's own JSON for human inspection. Snapshot id is the Unix timestamp (seconds) it was taken at — same "good enough, revisit if it collides in practice" reasoning GEN 1 already used for pipe-name uniqueness.
- **Diff granularity: a generic added/removed-by-key comparison** (chosen) vs. a full structural diff that also detects in-place *changes* on a matching key (e.g. a process whose pid changed but name didn't shows as unrelated add+remove here, not an "update"). Chosen for this generation's actual milestone ("what's different," not "exactly how did each field change") — a single `diff_by_key` helper reused across every comparable list (components, processes, services) instead of bespoke per-field logic.
- **Where the logic lives: a new `orbit-snapshot` crate** (chosen, matching `docs/repo-structure.md`'s pre-plan) vs. folding it into `orbit-workspace` or `orbit-core`. A new crate is justified here — unlike GEN 7-9's "extend an existing crate" calls — because this generation introduces a genuinely new capability class (persistence) that doesn't belong to workspace *detection* (`orbit-workspace`) or IPC *serving* (`orbit-core`), and the repo-structure plan already reserved it.

## Decision

`orbit-snapshot` (new crate) owns `Snapshot`, `create()`, `save()`/`load()`, `list_for_workspace()`, `diff()`. A `Snapshot` captures: workspace root, Git branch + commit (new: `orbit_workspace::git_commit()`, extending GEN 2's no-shellout `.git/HEAD` reading with loose-ref and packed-ref resolution), detected components with declared/actual toolchain version and package manager (GEN 9's `environment()`), this workspace's own processes (GEN 3's `for_workspace`, pid/name/image path only), and listening services (GEN 9's `Services` join) — all reused mechanisms, zero new observation surface.

Following `Config::default_path()`/`load_or_default(path)`'s existing split, `default_storage_dir(workspace_root)` only *computes* the default location; `save`/`load`/`list_for_workspace` all take an explicit directory. This isn't just style-matching — an earlier draft read `%LOCALAPPDATA%` directly inside `save`/`load`, which made the test suite reach for `std::env::set_var` for isolation, a real process-wide-mutable-state hazard under Rust's default parallel test execution. Caught and fixed before merging, not shipped and patched later.

Orbit Core wires four new IPC requests (`SnapshotCreate`/`SnapshotList`/`SnapshotShow`/`SnapshotDiff`) as thin glue, same layering as every prior generation. `orbit snapshot create|list|show|diff <path> [id ...]` on the CLI.

## Implementation

- `crates/orbit-snapshot/` (new crate) — `Snapshot`, `ComponentSnapshot`, `ProcessSnapshot`, `ServiceSnapshot`, `SnapshotDiff`, `create()`, `default_storage_dir()`, `save()`, `load()`, `list_for_workspace()`, `diff()`, `diff_by_key()`.
- `crates/orbit-workspace/src/lib.rs` — `git_commit()`.
- `crates/orbit-ipc/src/lib.rs` — 4 new `RequestBody`/`ResponseBody` variants; `SnapshotInfo`/`ComponentSnapshotInfo`/`ProcessSnapshotInfo`/`ServiceSnapshotInfo`/`SnapshotDiffInfo` wire DTOs (same "no dependency on the domain crate" boundary every other `*Info` type here already follows).
- `crates/orbit-core/src/server.rs` — four handlers; `to_snapshot_info()`/`to_diff_info()` conversions.
- `crates/orbit-cli/src/main.rs` — `orbit snapshot <create|list|show|diff>`.
- `Cargo.toml` (workspace root) — `orbit-snapshot` added to `members`.

## Verification

`cargo test --workspace`: 87 tests (up from 71), all pass. Real, not mocked, throughout: `create_captures_a_real_rust_component_for_this_repo` and the `git_commit` tests exercise real files; `save_then_load_round_trips_a_real_snapshot` writes and reads a real JSON file; `diff_detects_a_real_component_change` creates two genuinely different real snapshots (before/after a real `Cargo.toml` appears) and confirms the diff is correct; the IPC integration suite's `snapshot_create_then_list_then_show_round_trips_over_real_ipc` and `snapshot_diff_reports_a_real_component_change_between_two_saved_snapshots` drive the whole stack — real Core, real IPC, real disk — end to end.

Real binaries against this repo, unelevated: `orbit snapshot create .` produced a real file at `%LOCALAPPDATA%\Orbit\snapshots\942871ee7d2f4536\1787714006.json`, correctly reporting `branch: master`, `commit: 606e074c38be3c958f401726e8ffe8bf58ec5085` — a real commit hash confirmed against this exact session's own `git log`, not fabricated — plus the real `rust` component and both Core's and the CLI's own running processes (each one's image genuinely lives under this workspace). A second snapshot after a trivial real change, then `orbit snapshot diff`, correctly reported `branch: unchanged`, `commit: unchanged`, and no spurious process/component noise (the two CLI invocations' different pids, keyed by process *name* not pid in the diff, correctly didn't show up as an add+remove pair).

## Performance implications

Not measured. `create()` does one workspace discovery, up to a handful of toolchain-version subprocess spawns (GEN 9's existing cost), and one process/connection snapshot — the same cost profile `orbit env`/`orbit services` already have, run once per explicit `orbit snapshot create` invocation, not a hot or background path.

## Security implications

**A new asset class, worth flagging in `docs/threat-model.md`:** this is the first Orbit data that persists to disk beyond `Config`. A snapshot file contains workspace paths, process names/image paths, and listening ports — the same class of information `orbit ps`/`orbit net`/`orbit env` already expose unredacted at query time (ADR-006's precedent: paths can leak project/company structure, not the acute secret-in-string risk command lines or env var values carry), now retained on disk rather than transient. No environment variable values, file contents, or command lines are captured — directive §31 honored by omission, not by a redaction pass over data that was never collected. Snapshot files live under `%LOCALAPPDATA%\Orbit\snapshots\`, inheriting that directory's normal per-user ACLs — no new sharing/multi-user surface introduced.

## Failure modes

`create()` fails only if the workspace itself can't be canonicalized/discovered (mirrors `WorkspaceDiscover`'s contract) — a failure to enrich toolchain/process/service data degrades that piece to an empty list, never the whole snapshot. `save`/`load`/`SnapshotShow`/`SnapshotDiff` surface a `Response::error` (missing file, corrupt JSON, unknown id) rather than crashing — verified by `snapshot_create_for_a_missing_path_is_an_error_response_not_a_crash` and `snapshot_show_of_an_unknown_id_is_an_error_response_not_a_crash`. `list_for_workspace` on a workspace with no snapshots yet (storage directory doesn't exist) is a valid empty result, not an error — same contract `Config::load_or_default` already established for a missing config file.

## Alternatives rejected

See "Options considered."

## Limitations

No reproduction/replay (GEN 11, by name) — a snapshot is read-only historical record, not something `orbit` can act on yet. No automatic retention policy — snapshots accumulate until manually deleted; a real policy needs real usage data first, same reasoning ADR-011 used for GEN 4's initial event-bus capacity default. `diff()` is added/removed-by-key, not a full structural diff — a changed value on an otherwise-matching key isn't detected as an "update" (see Options considered). No container/WSL-internal state capture — inherits the same limitation ADR-014 already named for `environment()`. `git_commit()` returns `None` for a worktree/submodule `.git` file pointer — the same known gap `git_component`'s branch detail already has, not new. No cross-machine comparison guarantees — nothing here claims a snapshot means the same thing read back on a different machine.
