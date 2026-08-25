# ADR Index

Format: [`000-template.md`](000-template.md). An ADR is written **after** the decision is implemented and validated (directive §34) — it documents reality, not intent. The table below is the backlog: decisions the roadmap will force, mapped to the generation that forces them. None of these files exist yet except where marked.

| ADR | Title | Generation | Status |
|---|---|---|---|
| 001 | [Orbit Core architecture](001-orbit-core-architecture.md) | GEN 1 | accepted |
| 002 | [IPC protocol (CLI ↔ Core)](002-ipc-protocol.md) | GEN 1 | accepted |
| 003 | [Workspace Graph model](003-workspace-graph-model.md) | GEN 2 | accepted |
| 004 | [Process graph model](004-process-graph-model.md) | GEN 3 | accepted |
| 005 | [Event schema and bus](005-event-schema-and-bus.md) | GEN 4 | accepted |
| 006 | ETW integration | GEN 5 | not written — depends on `../windows-mechanisms.md` §1 |
| 007 | Filesystem instrumentation (ETW vs. minifilter vs. hybrid) | GEN 6 | not written — depends on `../windows-mechanisms.md` §2 measurement plan |
| 008 | Network attribution | GEN 7 | not written |
| 009 | Snapshot model | GEN 10 | not written |
| 010 | Environment reproduction | GEN 11 | not written |
| 011 | [Telemetry retention policy](011-telemetry-retention-policy.md) | GEN 4 / revisited GEN 10 | accepted |
| 012 | Security boundary hardening | GEN 17 | not written — builds on `../threat-model.md` |

This table grows as generations reveal decisions GEN 0 couldn't anticipate — it's a living backlog, not a fixed spec.
