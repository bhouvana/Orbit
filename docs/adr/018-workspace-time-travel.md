# ADR-018 — Workspace Time Travel (GEN 15)

Status: accepted
Generation: GEN 15
Date: 2026-08-26

## Problem

Directive §16: "Orbit should eventually support historical workspace comparison and answer 'what changed?' — but the system must distinguish observed change from inferred cause. Never claim causality without evidence." Roadmap GEN 15: "Workspace Snapshots... comparison. Milestone: answer 'what changed between two workspace states?'" (the GEN 10 half, already done) plus, per directive §16's fuller framing and this project's own `orbit-snapshot` module doc left as a GEN 15 forward-reference, "historical workspace state, environment/process/dependency/resource diff" across more than one arbitrary pair.

## Context

The only real, persisted historical corpus in this project is GEN 10's explicit, user-triggered snapshots (`orbit snapshot create`, `docs/adr/009-snapshot-model.md`). The event bus (GEN 4, ADR-011) is deliberately bounded, in-memory, and gone on Core restart — never meant to be history, only recent live state. GEN 10's `diff()` already compares any two named snapshots; what didn't exist was a *timeline* view across every snapshot ever saved for a workspace, and a real "dependency changed" signal — GEN 10's `Snapshot` records toolchain versions but nothing about a project's actual dependency lockfiles.

## Options considered

**Automatic/periodic snapshotting** (rejected). Would need its own real product decisions — capture cadence, retention policy, disk growth bound — none of which this generation has evidenced grounds to pick. Matches this project's own repeated discipline (directive §45, ponytail) against building speculative infrastructure ahead of a real, demonstrated need. `orbit snapshot create` stays explicit.

**Full lockfile parsing per ecosystem** (rejected, for now). Would answer "what dependency changed, to what version" instead of just "something in this lockfile changed." Real, useful, but a much bigger job — seven different lockfile grammars (Cargo.lock, package-lock.json, pnpm-lock.yaml, yarn.lock, poetry.lock, Pipfile.lock, go.sum), each with its own format and edge cases. Directive: "do not reinvent package managers." Deferred as a named, real future addition, not silently dropped.

**Content-hash the lockfile instead** (chosen). `DefaultHasher` (stdlib, non-cryptographic, same use `default_storage_dir` already makes) over each well-known lockfile's raw bytes, recorded per snapshot. Says *that* dependencies changed, never *what* — honest about its own limit, and genuinely useful: a developer scanning a history timeline immediately sees which transitions touched dependencies at all.

**History as a new aggregation over existing `diff()`, not new comparison logic** (chosen). `history(dir)` lists every saved snapshot (already `list_for_workspace`) and calls the existing, unchanged `diff()` once per consecutive pair. No new comparison semantics to design, verify, or keep in sync with `diff()` — the exact same code path GEN 10 already tested runs N-1 times instead of once.

## Decision

`orbit-snapshot` gains: `Snapshot.lockfiles: Vec<(String, String)>` (lockfile name, content hash, populated in `create()` via `lockfile_hashes()`); `SnapshotDiff.dependencies_changed: Vec<String>` (lockfile names whose hash — or presence — differs between two snapshots, computed in `diff()`); `history(dir) -> Vec<SnapshotHistoryEntry>` (chronological consecutive-pair diffs over every saved snapshot). IPC gains `RequestBody::SnapshotHistory`/`ResponseBody::SnapshotHistory`, `SnapshotHistoryEntryInfo`, and the two new fields on `SnapshotInfo`/`SnapshotDiffInfo` (both `#[serde(default)]` for backward compatibility with pre-GEN-15 wire messages and on-disk snapshot files). CLI gains `orbit snapshot history <path>`, printing each consecutive transition through a `print_diff` helper extracted from the existing `SnapshotDiffed` printer (same output shape for a single diff and for each entry in a history walk).

## Implementation

- `crates/orbit-snapshot/src/lib.rs` — `LOCKFILES` (seven well-known names), `lockfile_hashes()`, `Snapshot.lockfiles`, `SnapshotDiff.dependencies_changed` (computed via a `HashMap` presence/hash comparison over `LOCKFILES`, sorted for deterministic output — the same determinism concern `diff_by_key` already had), `history()`, `SnapshotHistoryEntry`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::SnapshotHistory{path}`, `ResponseBody::SnapshotHistory{entries}`, `SnapshotHistoryEntryInfo`, `SnapshotInfo.lockfiles`, `SnapshotDiffInfo.dependencies_changed`.
- `crates/orbit-core/src/server.rs` — one handler (`orbit_snapshot::default_storage_dir` + `history()`, same pattern every other snapshot handler already uses), `to_snapshot_info`/`to_diff_info` updated to carry the two new fields through.
- `crates/orbit-cli/src/main.rs` — `orbit snapshot history <path>`; `print_diff` extracted from the inline closure the `SnapshotDiffed` arm used to have, now shared by both `SnapshotDiffed` and `SnapshotHistory`; `print_snapshot` prints recorded lockfile hashes.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 123 tests passing (116 before this generation + 7 new: lockfile-present, lockfile-absent, pre-GEN-15 JSON backward compatibility, a real content-change diff, a same-content no-diff check, zero/one-snapshot history is empty not an error, and a three-real-snapshot history walk asserting both the pairing and a genuine unchanged-then-changed branch sequence). Real end-to-end, against this actual repo: started `orbit-core.exe`, `orbit snapshot create .` (captured a real `Cargo.lock` hash), appended a real line to `Cargo.lock`, `orbit snapshot create .` again (hash differed, confirmed), reverted `Cargo.lock` via `git checkout`, then `orbit snapshot history .` — correctly reported `dependencies changed: Cargo.lock` and `branch: unchanged` / `commit: unchanged` (both snapshots were taken against the same commit) between the two saved ids.

## Performance implications

`history()`'s cost is `O(n)` snapshot loads (each a small JSON file read + parse) plus `O(n)` calls to the already-cheap `diff()` (GEN 14 measured `snapshot.diff` at 4-10µs). For any realistic number of saved snapshots (a developer explicitly running `snapshot create` some number of times, not thousands), this is negligible — not benchmarked separately this generation since it composes two already-measured, already-cheap operations rather than introducing a new one.

## Security implications

None beyond what GEN 10 already established: `history()` only reads files already under the workspace's own `default_storage_dir`, no new privilege, no new mutation path, no code execution (the lockfile hash reads raw bytes via `fs::read`, never parses or interprets lockfile content).

## Failure modes

A workspace with zero or one saved snapshot produces an empty `history()` result, not an error — same "missing means nothing yet" contract `list_for_workspace` already established, tested directly. A corrupted or unreadable snapshot file in the middle of a saved sequence surfaces as a real `io::Error` from `load()`, propagated up through `history()` and reported to the CLI caller — the same behavior `SnapshotShow`/`SnapshotDiff` already have for a bad id, not a new failure class this generation invented.

## Alternatives rejected

See "Options considered."

## Limitations

**No automatic historical tracking** — deliberate, see Options considered; "time travel" here is a view over explicitly saved state, not a new capture mechanism. **Dependency diff is presence/hash-only** — says a lockfile changed, never what changed inside it; real per-ecosystem parsing is a named, deliberately deferred, separate future job. **Seven fixed lockfile names, not every ecosystem GEN 2 detects** — `requirements.txt` (pip) has no real lock semantics and was deliberately excluded rather than treated as authoritative; a project using an ecosystem with no matching entry in `LOCKFILES` gets no dependency signal at all, silently (not a hidden claim of coverage — `Snapshot.lockfiles` is simply empty for such a project, visible as such). **No causal claim anywhere in this generation's output** — `history()` reports what changed between saved states, never why (directive §16); nothing here attempts to correlate a dependency change with a process/service change even when they land in the same transition.
