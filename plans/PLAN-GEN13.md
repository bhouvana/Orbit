# GEN 13 Implementation Plan — Build Intelligence

Scope per roadmap (`CLAUDE.md` §32 GEN 13): "integrate npm/pnpm/cargo/CMake/MSBuild/Gradle/Maven/Python tooling; build timeline, process tree, filesystem/network activity, resource consumption."

## The real decision this generation is built around

**Orbit does not guess the build command.** GEN 2 detects ecosystems; GEN 9 detects package managers — but neither reliably says *which command builds this specific workspace* (does `package.json` even have a `"build"` script? which CMake generator? which Gradle task?). Guessing would repeat the exact mistake GEN 11's ADR-010 already named and avoided for Docker image names: "Orbit has no safe way to infer X... guessing would repeat the exact 'trust documentation over verified reality' mistake this project's ETW history already learned from." `orbit build` takes the real command explicitly (`orbit build <cwd> -- <command> [args...]`) — Orbit's actual job, and the genuinely new capability, is launching it and observing it live, not choosing it.

## What's genuinely new here

Nothing prior tracked a **live process subtree** — GEN 8's workspace correlation is path-containment-based (and, per ADR-004's own documented limitation, a globally-installed toolchain binary like `cargo.exe` under `~/.cargo/bin` isn't under any workspace root, so it wouldn't match anyway). A build needs pid-lineage-based correlation instead: start from one known root pid, and grow the tracked set in real time as the process trace reports new children whose `ppid` is already tracked. This is this generation's actual new mechanism — everything else (file/net attribution by pid, aggregation) reuses GEN 5-7/12 unchanged.

**The first real duration/span measurement this project has produced**, unelevated: GEN 12's ADR explicitly flagged "no per-operation duration — Orbit's events are point events, not spans" as an open limitation. A build's own wall-clock duration (measured by the CLI itself, `Instant::now()` before spawn to `.wait()` returning) is real span data, needing no ETW at all — a real, if narrow, answer to that gap.

## Confused-deputy precedent, applied again

Same reasoning as GEN 11 (ADR-010): the build process is spawned by the **CLI**, never by Core, so it always runs at the privilege the user actually invoked `orbit build` with — an elevated Core (the ETW case) never becomes a confused deputy running someone else's build with more privilege than they have. Core only *tracks* (via the process trace it already runs) and *reports*.

## Scope (this generation only)

- **`BuildTracker`** (`orbit-core::server`, Core-internal state — not a new domain crate; the same "PidHistory lives in server.rs, not its own crate" precedent GEN 8 already set) — a bounded map of root pid → the set of pids observed as that root's descendants so far, grown in real time by the existing process-trace callback (`ProcessEventKind::Started`: if the new event's `ppid` is already tracked under some root, its own `pid` joins that root's set).
- IPC: `RequestBody::BuildStart { root_pid }` (Core starts tracking, returns whether the process trace is actually active — unelevated, the tracked set never grows past the root itself, and this generation says so honestly rather than silently returning an empty report) / `RequestBody::BuildReport { root_pid }` (Core snapshots the tracked set, filters the event bus to those pids, runs it through **GEN 12's existing `orbit_diagnostics::explain()`** unchanged, stops tracking).
- CLI: `orbit build <cwd> -- <command> [args...]` spawns the command, sends `BuildStart`, waits (measuring real wall-clock duration itself), sends `BuildReport`, prints both the real measured duration and (when elevated) the real process/file/network breakdown.

## Explicitly deferred

- Auto-detecting/selecting the build command per ecosystem — the decision this whole plan is built around not making; see above.
- Any execution inside Core — same confused-deputy avoidance GEN 11 already established.
- Persisting build reports (a "build history") — query-fresh over the existing in-memory bus, same lifetime contract as `Events`/`Diagnose`.
- Per-operation duration *within* a build's own file/process/network events — still point events; only the build's own overall wall-clock span is real duration data this generation adds.

## Files touched

- `crates/orbit-core/src/server.rs` — `BuildTracker`, wired into the process-trace callback; `BuildStart`/`BuildReport` handlers.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::BuildStart`/`BuildReport`, `ResponseBody::BuildStarted`/`BuildReport`.
- `crates/orbit-cli/src/main.rs` — `orbit build <cwd> -- <command> [args...]`.
- `docs/adr/016-build-intelligence.md` (new, written after verification).
- `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [ ] `cargo build --workspace` clean.
- [ ] `cargo test --workspace` passes, including real tests: `BuildTracker`'s transitive-closure growth against a synthetic but real parent/child event sequence.
- [ ] Real binaries: `orbit build . -- cargo build -p orbit-events` (a real, fast, low-risk real build of one small crate in this repo) run against a real Core, unelevated — real measured duration, honest `tracking=false` reporting.
- [ ] ADR-016 written.
- [ ] Status docs updated.
