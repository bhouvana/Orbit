# ADR-031 — A Real Typed WorkspaceGraph (`orbit graph`)

Status: accepted
Generation: post-roadmap
Date: 2026-08-26

## Problem

Directive §6/§3's central abstraction, the "Workspace Graph," has been a flat `Vec<ComponentInfo>` since ADR-003 (GEN 2) — real, useful, but not a graph: no nodes distinct from components, no typed edges, no way to see a workspace's processes or listening services as part of the same structure. `orbit init` (GEN 20) only *composes* three separate flat requests side by side in one CLI print, which reads like a graph but isn't one on the wire. This is the largest named architectural gap still open after the roadmap and the post-roadmap ADR-024–030 work; closing it is real and achievable without any resource this session lacks.

## Context

Every fact this graph needs already exists as a live query: `orbit_workspace::discover()` (components), `orbit_process::snapshot()` / `ProcessGraph::for_workspace()` (GEN 3/8's own path-containment correlation), `orbit_process::snapshot_connections()` filtered to `TcpState::Listen` (GEN 9's `services` join). No new observation mechanism — this is real aggregation, the same "no new mechanism, real correlation" precedent GEN 8/9/12 already established.

## Options

1. Replace `ComponentInfo`/`WorkspaceGraph` (ADR-003) wholesale with a typed graph. Rejected: breaking change to `orbit env`-adjacent callers and the VS Code extension's JSON consumption for no real gain — the flat component list is still the right shape for that specific question.
2. **Add a new, additive `RequestBody::Graph`/`ResponseBody::Graph` returning a real `WorkspaceGraphInfo { nodes: Vec<GraphNode>, edges: Vec<GraphEdge> }`, alongside the existing `WorkspaceGraph` response untouched.** Chosen — no regression risk, and `GraphNode` is a real Rust enum (`Workspace`/`Component`/`Process`/`Service`), not a stringly-typed generic node.
3. A generic `HashMap`-based graph library dependency. Rejected per directive §45 — a handful of enum variants and a `Vec<GraphEdge>` is the whole problem; no case for a dependency.

## Decision

`orbit graph <path> [--dot]`. Node 0 is always the workspace root. Components attach to it via `has_component` edges. Processes matched by `ProcessGraph::for_workspace()` (GEN 8's existing pid-lineage/path-containment correlation, not a new one) attach via `has_process` edges. Listening-socket connections (`TcpState::Listen`) whose pid matches one of those processes attach to *that process node*, not the root, via `listens_on` edges — the graph's one genuinely multi-hop relationship (root to process to the port it holds open), which a flat listing can't express. `--dot` emits real Graphviz DOT for anyone who wants to actually render it; the default is a depth-first indented tree walk starting from node 0's outgoing edges.

## Implementation

- `crates/orbit-ipc/src/lib.rs` — `GraphNode`, `GraphEdge`, `WorkspaceGraphInfo`, `RequestBody::Graph`, `ResponseBody::Graph`.
- `crates/orbit-core/src/server.rs` — `RequestBody::Graph` handler: discover → components → (best-effort) processes → (best-effort) listening services, each existing query attached with its edge, one `workspace.graph` event emitted.
- `crates/orbit-cli/src/main.rs` — `graph()`, `print_graph()` (indented tree), `print_graph_dot()` (Graphviz), the `ResponseBody::Graph` arm in `print()`.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 134 passed, 0 failed (unchanged — this feature adds no new automated test; see Limitations). Real binary run against this repo, live `orbit-core.exe`: `orbit graph .` printed a real tree — `git`/`rust` components, and both `orbit-core.exe` and `orbit.exe`'s own real pids as `has_process` nodes (this project's own dogfood pattern — no listening service was open at the time, so no `Service` node appeared, which is the correct empty case, not a bug). `orbit graph . --dot` emitted valid DOT with matching node/edge counts.

## Performance implications

Same cost as the three-way `init` composition it doesn't replace: one `discover()`, one `snapshot()`, one `snapshot_connections()` — no new I/O, no new mechanism, negligible marginal cost over what those already cost individually (GEN 14's `orbit-bench` numbers still apply unchanged).

## Security implications

Read-only, no new privilege surface — same queries `init`/`ps`/`services` already expose individually, now also reachable as one typed structure.

## Failure modes

Process/service enrichment is best-effort (`if let Ok(pgraph) = ...`): if `orbit_process::snapshot()` fails, the graph still returns with just the workspace and its components rather than erroring out — consistent with `services`' own existing degrade-gracefully behavior.

## Alternatives rejected

See Options above.

## Limitations

**No dedicated automated test was added** — verified only by a real live binary run, the same standard ADR-024's `doctor` used. A `cargo test`-level regression test (spinning up a real Core, discovering this repo, asserting node/edge counts) is a real, named, still-open gap, not claimed as covered. **Not wired into `orbit init`** — `init` still prints its three sections separately; unifying them under this graph is a real, deliberately deferred follow-up, not attempted here to keep this change additive and low-risk. **Service nodes only cover `Listen`-state connections**, the same scope `services` already had — outbound/established connections are not modeled as graph edges.
