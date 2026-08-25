# ADR-003 — Workspace Graph Model (GEN 2)

Status: accepted
Generation: GEN 2
Date: 2026-08-25

## Problem

GEN 1 gave Orbit workspace *identity* (a canonical path) but no idea what a workspace actually *is*. Directive §13/§32 GEN 2 requires recognizing Git, Node, Rust, Python, Go, Java, .NET, C/C++, Docker, and WSL, and assembling this into "the initial Workspace Graph" (§6).

## Context

`docs/repo-structure.md` (GEN 0) pre-committed the crate for this: `crates/orbit-workspace` — "repository/project detection, workspace graph." ADR-001/002 established the IPC pattern (`orbit-ipc` protocol crate, `orbit-core` owns domain state and maps it onto the wire, `orbit-cli` is a thin client) that this generation extends rather than re-decides.

## Options considered

- **A real node/edge graph data structure (petgraph or hand-rolled) with typed edges from day one.** Rejected: GEN 2 has exactly one node type in practice — components detected at the workspace root. There is nothing yet for an edge to connect (no process graph until GEN 3, no dependency edges until GEN 9+). Building a generic graph now models relationships that don't exist, which directive §6 explicitly warns against ("do not make it a generic graph database merely because graphs sound impressive") and §45 forbids as speculative complexity.
- **Recursive directory walk for nested/monorepo detection.** Rejected for now: adds a dependency (`walkdir` or hand-rolled recursion with cycle/symlink handling) and an ignore-pattern question (`.gitignore`? `node_modules`? `target`?) that GEN 2's scope doesn't force. Root-level-only detection answers "what is this workspace" for the common single-project case, which is what GEN 2 needs to unblock GEN 3+.
- **Manifest content parsing** (package name, declared dependencies, language version) at detection time. Rejected: that's the Environment Engine's job (GEN 9), which needs to actually validate/reproduce an environment. GEN 2 only needs to answer "is this a Rust project," not "which Rust version."
- **Flat `{ root, components: Vec<Component> }` struct, root-level marker-file scan, no recursion, no manifest parsing.** Chosen — the smallest structure that satisfies the roadmap's explicit ecosystem list and gives GEN 3+ something to attach richer graph structure to later.

## Decision

`orbit-workspace` (new crate, no dependencies — stdlib `fs`/`io`/`path` only) exposes `discover(root: &Path) -> io::Result<WorkspaceGraph>`. `WorkspaceGraph { root, components: Vec<Component> }`; `Component { kind: ComponentKind, evidence: PathBuf, detail: Option<String> }`; `ComponentKind` has ten variants (Git, Node, Rust, Python, Go, Java, DotNet, Cpp, Docker, Wsl). Detection is a single non-recursive `fs::read_dir` pass matching a static marker table, plus two special cases: `.git` (directory or worktree-file pointer, both count; branch read from `.git/HEAD` when present) and WSL (path-prefix match on `\\wsl$\<distro>\...` / `\\wsl.localhost\<distro>\...`, or `/proc/sys/fs/binfmt_misc/WSLInterop` presence when Orbit itself runs inside WSL).

Exposed through IPC using the same pattern as GEN 1's `WorkspaceId`: `orbit-ipc` gets `RequestBody::WorkspaceDiscover { path }` / `ResponseBody::WorkspaceGraph { root, components: Vec<ComponentInfo> }`, where `ComponentInfo.kind` is a plain string (`ComponentKind::as_str()`) rather than a mirrored wire enum — `orbit-ipc` still doesn't depend on any domain crate, matching how `WorkspaceId`'s response fields don't reuse `orbit_core::Workspace` either. `PROTOCOL_VERSION` was **not** bumped: this is an additive enum variant on both `RequestBody` and `ResponseBody`, not a change to an existing variant's shape, and a peer that doesn't understand the new variant already degrades to `Response::error(...)` via the existing malformed-input path (ADR-002) rather than crashing.

## Implementation

- `crates/orbit-workspace/src/lib.rs` — `ComponentKind`, `Component`, `WorkspaceGraph`, `discover()`, `git_component()`, `wsl_detail()`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::WorkspaceDiscover`, `ResponseBody::WorkspaceGraph`, `ComponentInfo`.
- `crates/orbit-core/src/server.rs::handle_request` — new match arm, maps `orbit_workspace::WorkspaceGraph` onto the wire type.
- `crates/orbit-cli/src/main.rs` — `orbit discover <path>` command.

## Verification

`cargo test --workspace`: 9 new unit tests in `orbit-workspace` (single marker, multiple markers, empty dir → no error/no components, missing dir → error, git dir with `HEAD` → branch detail, git worktree file pointer, `.sln` → DotNet, WSL path-prefix parsing both positive and negative cases) + 2 new integration tests in `orbit-core/tests/ipc_roundtrip.rs` (discover over a real IPC round-trip against a temp dir with a `Cargo.toml`; missing path → `Error` response, server keeps serving — the adversarial case directive §35/workflow step 8 requires for anything crossing the IPC trust boundary). 22 tests total, all pass. Also manually verified against the real compiled binaries: `orbit-core.exe` + `orbit.exe discover .` against this repository correctly reported `git (master)` and `rust`; `orbit.exe discover Z:\nope-8f3c1a` returned a clean error, not a crash.

## Performance implications

Not measured — one `read_dir` call over a handful of top-level entries, well within GEN 1's already-unmeasured IPC path. Worth a real measurement once GEN 18 (large-scale graph) or a monorepo-scale directory is in scope.

## Security implications

No new trust boundary. `discover` only reads filesystem metadata and marker file contents (`.git/HEAD`) the calling user already has read access to; it does not execute `git` or any other external binary, so there's no argument-injection or PATH-hijack surface from the path string it receives over IPC. The path string itself is untrusted CLI/IPC input and is handled the same way `WorkspaceId` already handles it — passed straight to `fs`, with any OS-level rejection (missing path, no permission) turned into an `Error` response.

## Failure modes

`read_dir` failure (missing directory, no permission) → `io::Result::Err` → IPC `Error` response, never a panic (see the missing-path integration test). A permission-denied entry *inside* an otherwise-readable directory (`entry.file_type()` failing) also short-circuits to `Err` for the whole discovery rather than silently skipping that entry — conservative default, revisit if partial results turn out to be more useful than an all-or-nothing error.

## Alternatives rejected

See "Options considered."

## Limitations

Root-level only — no nested/monorepo detection. No manifest parsing — a `Component` says "this is a Rust project," not which edition, which dependencies, or which Rust toolchain version. No WSL *distro enumeration* (`wsl -l -v`) — only passive path/host-marker detection, so a workspace that's WSL-relevant but not literally on a `\\wsl$\` path (e.g. reachable via SSH-into-WSL tooling) won't be flagged. The graph has no edges — it's a flat list of components sharing a root, not yet a graph in the relational sense; that structure gets built out starting GEN 3 (process graph) and GEN 8 (workspace correlation), once there's something real to connect.
