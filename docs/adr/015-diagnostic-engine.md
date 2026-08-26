# ADR-015 — Diagnostic Engine (GEN 12)

Status: accepted
Generation: GEN 12
Date: 2026-08-25

## Problem

GEN 4-8 gave Orbit an event bus, workspace correlation, and a pid-based join between events and processes. None of it is aggregated into anything a developer would call an "explanation." Directive §17/§18 asks for evidence collection, timeline reconstruction, resource attribution, anomaly detection, and explanation generation over exactly this data.

## Context

`docs/repo-structure.md` already reserved `crates/orbit-diagnostics/` for this generation. Everything this generation needs already exists as data: `orbit_events::Event` (timestamp, operation, pid, workspace, detail — GEN 4/8), `filtered_events()` (GEN 8's workspace pid-correlation, now shared rather than duplicated — see Implementation). No new observation mechanism.

## Options considered

**Directive §17's own illustrative example** ("build takes 48 seconds... 31.4s filesystem activity, 8.2s compiler execution") implies per-operation *duration* — a start/end span per operation. Rejected as this generation's actual deliverable: every ETW event this project produces (GEN 5-7) is a **point event** with one timestamp, not a span; claiming a duration breakdown from point-event data would be fabricating precision the data doesn't have, exactly what directive §41 forbids. What the data actually supports — event counts and first/last-seen timestamps per process — is what's built instead. Revisit if a future generation starts emitting paired start/end events with a shared correlation id (GEN 8 already deferred building a general multi-event correlation ID for exactly this reason — no real producer needed it yet; this would be one).

**Build-specific analysis.** Rejected for this generation — directive's roadmap assigns "Build Intelligence" to GEN 13 by name, and no build-start/build-end event exists yet to anchor a build-specific breakdown against.

**Anomaly detection: a threshold-based rate heuristic** (chosen) vs. a real statistical model (z-scores, moving averages, etc.). The simpler heuristic was chosen deliberately and documented as a heuristic, not dressed up as more rigorous than it is (directive §41) — it's also literally the same reasoning this project's own GEN 7/8 research already used by hand to find and investigate a real ~900 events/sec burst, now made a reusable, general check instead of a one-off manual read. A real statistical model is a legitimate future upgrade if this heuristic proves too noisy or too blunt in practice — not built ahead of that evidence.

**Explanation generation, causality.** Directive §16 explicitly requires distinguishing observed change from inferred cause. `Explanation`/`Anomaly` report what happened, when, from which process, and how much — never *why*. An anomaly's own description says so explicitly ("not a claim about cause, only about volume").

## Decision

New crate `orbit-diagnostics`, depending on `orbit-events` (same domain-crate-depends-on-domain-crate precedent `orbit-snapshot` already set for `orbit-workspace`/`orbit-process`). `category_of(operation)` reads the existing dotted-namespace convention every producer since GEN 4 already follows (`etw.file_*` → `file`, `ipc.*` → `ipc`, etc.) — no new tagging. `explain(events, workspace)` aggregates a slice of already-filtered events into an `Explanation`: total count, window start/end, category totals, per-pid activity (count + first/last-seen + per-pid category breakdown), and rate-based anomalies (a second-by-second bucket count ≥20 *and* ≥5× the window average).

`RequestBody::Diagnose{workspace, limit}` reuses `Events`' exact filter — `filtered_events()`, extracted from the `Events` handler's own logic (GEN 8's `pid_belongs_to_workspace`/`PidHistory` cross-reference) rather than duplicated, the same real refactor discipline this codebase has used before when a second caller needed identical logic. `orbit diagnose [limit] [workspace-path]` mirrors `orbit events`'s argument shape; process names are resolved best-effort from a live snapshot, same cosmetic-not-load-bearing contract every other pid-to-name lookup in this codebase already has.

## Implementation

- `crates/orbit-diagnostics/src/lib.rs` — `Explanation`, `PidActivity`, `Anomaly`, `category_of()`, `explain()`, `detect_rate_anomalies()`.
- `crates/orbit-core/src/server.rs` — `filtered_events()` (extracted, shared with `Events`); `Diagnose` handler; `to_explanation_info()`/`to_millis()` conversions (the latter also de-duplicates `to_event_info`'s own inline timestamp conversion).
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::Diagnose`, `ResponseBody::Diagnosis`, `ExplanationInfo`, `PidActivityInfo`.
- `crates/orbit-cli/src/main.rs` — `orbit diagnose [limit] [workspace-path]`, `print_explanation()`.
- `Cargo.toml` (workspace root) — `orbit-diagnostics` added to `members`.

## Verification

`cargo test --workspace`: 111 tests (up from 104). Real: `category_of_matches_real_operation_strings_already_used_elsewhere` checks every operation-string prefix this codebase's actual producers already emit; `detect_rate_anomalies_flags_a_real_injected_burst` uses the same quiet-then-burst shape GEN 7/8's real ~900 events/sec finding had; the IPC-level `diagnose_reports_real_ipc_activity_it_generates_itself` sends two real `Ping` requests and confirms `Diagnose` counts them under the real `ipc` category, not a mocked fixture.

Real binaries, unelevated: `orbit diagnose` after a real `ping`/`status`/`discover`/`ps` sequence reported 7 real events, correctly categorized (`ipc: 2, file: 1, network: 1, process: 1, query: 1, workspace: 1` — the three `etw.*_unavailable` events land in their real categories even though ETW itself is inactive unelevated), a real millisecond window (~2 seconds, matching the real wall-clock gap between the first and last command), and correctly reported zero anomalies for this genuinely quiet run.

## Performance implications

Not measured; not a hot path — `Diagnose` reuses the same `bus.recent(limit)` + one process snapshot cost `Events`/`Services` already have, run once per explicit request.

## Security implications

No new trust boundary, no new data captured — `Explanation` is purely a read-only aggregation over events already flowing through the bus (GEN 4-8's existing captures and their existing redaction stance, e.g. ADR-006's no-command-line rule, apply unchanged). Process names surfaced here are the same unredacted class of data `orbit ps` already exposes.

## Failure modes

`explain()` on an empty event slice returns a real, valid, all-empty `Explanation` (`explain_on_empty_events_is_a_real_empty_result_not_a_panic`) — never a panic or error. `Diagnose` with a bogus workspace path returns a `total_events: 0` explanation, not an error response, same contract `Events`'s equivalent bogus-path test already established (`diagnose_filtered_by_a_bogus_workspace_path_is_an_empty_explanation_not_an_error`).

## Alternatives rejected

See "Options considered."

## Limitations

No per-operation duration/timing breakdown — directive's own "31.4s filesystem activity" example needs span data this project's event model doesn't have yet (see Options considered). No build-specific analysis (GEN 13's job). No causal explanation, by design (directive §16) — only correlation and volume are reported; the reader infers cause. The anomaly detector is a documented threshold heuristic (≥20 events, ≥5× average), not a statistical model — tuned by judgment, not by a rigorous study of real workload distributions (that's GEN 14's Performance Lab territory if it ever becomes worth doing). No persistence — `Diagnose` is query-fresh over the same in-memory, bounded event bus every other event-reading request already uses (ADR-011's retention policy is unchanged by this generation).
