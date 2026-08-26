# ADR Index

Format: [`000-template.md`](000-template.md). An ADR is written **after** the decision is implemented and validated (directive §34) — it documents reality, not intent. The table below is the backlog: decisions the roadmap will force, mapped to the generation that forces them. None of these files exist yet except where marked.

| ADR | Title | Generation | Status |
|---|---|---|---|
| 001 | [Orbit Core architecture](001-orbit-core-architecture.md) | GEN 1 | accepted |
| 002 | [IPC protocol (CLI ↔ Core)](002-ipc-protocol.md) | GEN 1 | accepted |
| 003 | [Workspace Graph model](003-workspace-graph-model.md) | GEN 2 | accepted |
| 004 | [Process graph model](004-process-graph-model.md) | GEN 3 | accepted |
| 005 | [Event schema and bus](005-event-schema-and-bus.md) | GEN 4 | accepted |
| 006 | [ETW process telemetry](006-etw-process-telemetry.md) | GEN 5 | accepted |
| 007 | [ETW filesystem telemetry (ETW vs. minifilter decision)](007-etw-filesystem-telemetry.md) | GEN 6 | accepted |
| 008 | [Network attribution](008-network-attribution.md) | GEN 7 | accepted |
| 009 | [Snapshot model](009-snapshot-model.md) | GEN 10 | accepted |
| 010 | [Environment reproduction](010-environment-reproduction.md) | GEN 11 | accepted |
| 011 | [Telemetry retention policy](011-telemetry-retention-policy.md) | GEN 4 / revisited GEN 10 | accepted |
| 012 | Security boundary hardening | GEN 17 | superseded by [020](020-security-hardening.md) |
| 015 | [Diagnostic Engine](015-diagnostic-engine.md) | GEN 12 | accepted |
| 016 | [Build Intelligence](016-build-intelligence.md) | GEN 13 | accepted |
| 017 | [Performance Lab](017-performance-lab.md) | GEN 14 | accepted |
| 013 | [Workspace event correlation](013-workspace-event-correlation.md) | GEN 8 | accepted |
| 014 | [Environment Engine](014-environment-engine.md) | GEN 9 | accepted |
| 018 | [Workspace Time Travel](018-workspace-time-travel.md) | GEN 15 | accepted |
| 019 | [Failure and Recovery](019-failure-and-recovery.md) | GEN 16 | accepted |
| 020 | [Security Hardening](020-security-hardening.md) | GEN 17 | accepted |
| 021 | [Large-Scale Workspace Graph](021-large-scale-workspace-graph.md) | GEN 18 | accepted |
| 022 | [Orbit User Experience](022-orbit-user-experience.md) | GEN 19 | accepted |
| 023 | [Capstone](023-capstone.md) | GEN 20 | accepted |
| 024 | [`orbit doctor`](024-doctor.md) | post-roadmap | accepted |
| 025 | [Process tree/inspect, memory top, fs hotspots](025-process-memory-fs-visibility.md) | post-roadmap | accepted |
| 026 | [Per-process CPU time, `orbit cpu`](026-per-process-cpu-time.md) | post-roadmap | accepted |
| 027 | [`process kill` / `services stop`](027-process-kill.md) | post-roadmap | accepted |
| 028 | [Network bandwidth](028-network-bandwidth.md) | post-roadmap | accepted |
| 029 | [`orbit trace` (real first slice)](029-trace-timeline.md) | post-roadmap | accepted |
| 030 | [Connection-flood bounding + GEN 18 churn-vs-count follow-up](030-connection-flood-and-churn-followup.md) | post-roadmap | accepted |
| 031 | [A real typed WorkspaceGraph (`orbit graph`)](031-workspace-graph-typed-structure.md) | post-roadmap | accepted |
| 032 | [Self-healing recovery from a stale ETW session](032-stale-etw-session-recovery.md) | post-roadmap | accepted |

This table grows as generations reveal decisions GEN 0 couldn't anticipate — it's a living backlog, not a fixed spec.
