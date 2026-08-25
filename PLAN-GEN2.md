# GEN 2 Implementation Plan — Workspace Discovery

Scope per roadmap (`CLAUDE.md` §32 GEN 2) and `docs/repo-structure.md`: recognize Git, Node, Rust, Python, Go, Java, .NET, C/C++, Docker, WSL from a workspace root; build the initial Workspace Graph. `orbit-workspace` is the crate `docs/repo-structure.md` pre-committed for this.

## Scope (this generation only)

- Root-level marker-file detection, non-recursive. Not a recursive repo walk, not manifest parsing (name/version/deps out of a `package.json`) — that's the Environment Engine (GEN 9).
- Workspace Graph = `{ root, components: Vec<Component> }`, flat. No edges/relationships yet — nothing exists yet for a component to relate to (process graph is GEN 3, dependency edges are GEN 9+). A node-and-edge graph now would be modeling relationships that don't exist yet (`CLAUDE.md` §45).
- Exposed through the existing IPC pattern: new `RequestBody::WorkspaceDiscover` / `ResponseBody::WorkspaceGraph`, new `orbit discover <path>` CLI command — same shape as GEN 1's `workspace` command.

## Explicitly deferred

- Recursive/nested detection (monorepo subprojects) — `ponytail:` comment at the point it's cut.
- Manifest content parsing (package manager, versions) — GEN 9.
- Process/dependency edges in the graph — GEN 3+.
- WSL *distro enumeration* (`wsl -l`) — only path-based/host detection now; shelling out to `wsl.exe` is a bigger step than marker detection warrants yet.

## Files touched

- `crates/orbit-workspace/` (new crate) — `Cargo.toml`, `src/lib.rs`: `ComponentKind`, `Component`, `WorkspaceGraph`, `discover()`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::WorkspaceDiscover`, `ResponseBody::WorkspaceGraph`, `ComponentInfo`.
- `crates/orbit-core/Cargo.toml` — depend on `orbit-workspace`.
- `crates/orbit-core/src/server.rs` — handle the new request.
- `crates/orbit-cli/src/main.rs` — `orbit discover <path>` command.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — end-to-end discovery tests (happy path + missing-path error).
- `Cargo.toml` (workspace) — add member.
- `docs/adr/003-workspace-graph-model.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md` Current Status, `README.md` — updated at the end.

## Exit criteria

- [x] `orbit-workspace` unit tests cover: multi-marker detection, git detection (dir + branch), empty dir (no error, no components), missing dir (error), `.sln`/`.csproj` → .NET, WSL path prefix parsing.
- [x] `cargo test --workspace` passes, including a new adversarial IPC case (missing path → `Error` response, server keeps serving).
- [x] Real binaries: `orbit-core.exe` + `orbit.exe discover .` against this repo, manually verified.
- [x] ADR-003 written after the above, describing what was actually built.
- [x] Status docs updated.
