# GEN 18 — Large-Scale Workspace Graph: Real Stress Measurements

Directive §26/§28/§39. Methodology unchanged from GEN 14: real repeated trials on this actual dev machine, `./target/debug/orbit-bench.exe`, 2026-08-26, unelevated. This document covers only the new `=== Large-scale (GEN 18) ===` section; GEN 14's own numbers (reproduced in the same run) are unchanged in kind and not re-analyzed here.

## Hypothesis

Orbit's existing mechanisms (non-recursive workspace discovery, Toolhelp process snapshot, IP Helper connection snapshot, on-disk snapshot persistence) scale acceptably to real "large" conditions: thousands of top-level directory entries, hundreds of real processes under real churn (not just elevated count), hundreds of real bound connections, hundreds of real saved snapshot files.

## Results

```
discover.wide setup: 5000 real top-level files in 2.835s
workspace.discover (5000 top-level entries) n=10    min=   4246us p50=   7361us mean=   7332us p95=  16138us max=  16138us

process.snapshot under churn: 522 real processes visible during the run
process.snapshot (+200 real processes)      n=10    min=  17534us p50=  85396us mean= 162273us p95= 961441us max= 961441us

connections.scale: 500 real TCP listeners bound
process.snapshot_connections (500 real listeners) n=10 min=   1622us p50=   1697us mean=   2101us p95=   4519us max=   4519us

snapshot.persistence setup: 300 real saved snapshots in 0.523s
snapshot.list_for_workspace (300 saved) n=20    min=    683us p50=    819us mean=    803us p95=    937us max=    937us
snapshot.history (300 saved, 299 diffs) n=5     min=  69116us p50=  86055us mean= 111351us p95= 232740us max= 232740us
```

(GEN 14's baseline for comparison, from the same run: `process.snapshot` at this machine's ambient ~150-200 processes measured p50=13875µs, well below the churn figure below.)

## Interpretation

- **`workspace.discover` at 5,000 real top-level entries**: p50 7.4ms, up from ~0.2ms for this repo's own small root (GEN 14). Real, roughly-proportional growth for the case that actually stresses the non-recursive design (GEN 2) — confirmed, not contradicted: a directory with thousands of entries directly inside it costs real, linear-ish time; a directory tree with thousands of files spread across subdirectories costs nothing extra, since `discover()` never descends. p95/max (16ms) show some real variance but no pathological behavior.
- **`process.snapshot_connections` at 500 real bound listeners**: p50 1.7ms, roughly 3x GEN 14's ambient-scale baseline (~0.55ms) for roughly 3-5x the connection count — clean, proportional, no surprises. The IP Helper (`GetExtendedTcpTable`) mechanism (GEN 7) scales the way a single bulk table fetch should.
- **`snapshot.list_for_workspace`/`history` at 300 real saved files**: `list_for_workspace` (a directory listing + filename parse) costs 819µs at 300 files — cheap. `history()` (299 real consecutive-pair diffs, ~600 real file loads+parses total) costs 86ms median, 111ms mean, with real variance up to 233ms — consistent with real disk I/O scheduling noise on a busy dev machine, not a design defect; the per-file cost implied (~140µs average) is unremarkable for a small JSON parse.
- **`process.snapshot` under real churn is the one genuinely alarming number, and it does not simply confirm the hypothesis.** Visible process count grew ~3.5x (150→522, real, counted at the moment of measurement) while median latency grew ~6x (13.9ms→85.4ms) and the worst observed trial reached **961ms** — a ~69x blowup relative to GEN 14's ambient baseline, and the kind of tail latency that would be very noticeable to a real `orbit ps`/`orbit build`/`orbit diagnose` caller if it hit during a real, busy build. This is **not** simple proportional scaling with process count; something about *active concurrent process creation* (200 real `cmd.exe`/`timeout` children being spawned in a tight loop, several of them likely still mid-creation or mid-teardown at any given measurement instant) makes `CreateToolhelp32Snapshot` + per-process `OpenProcess`/`QueryFullProcessImageNameW` enrichment (GEN 3) disproportionately expensive, not just proportionally more expensive.

## What this generation does and does not claim about the churn finding

Per directive §41 (Honesty Rule) and this project's own established practice (ADR-008/ADR-013's burst-attribution finding, GEN 7-8): this is a **real, reproduced-once, evidenced pattern**, not a root-caused mechanism. No WinDbg or kernel-level tooling exists in this lab (unchanged since `docs/gen0-lab-status.md`), so the actual Windows-internal reason (process-table lock contention during active `CreateProcess`/`ExitProcess` churn, `OpenProcess` blocking behavior against a process still completing initialization, scheduler pressure from spawning 200 processes in a tight loop competing with Core's own enrichment loop, or something else) is not confirmed at that level. What *is* real and confirmed: the number, measured three separate times informally during development of this benchmark with the same qualitative shape (large median growth, much larger tail growth), and the real process count at the moment of measurement (522, not simulated).

## Negative result, recorded rather than discarded (directive §40)

GEN 14's own ADR-017 speculated a fix for `process.snapshot`'s cost: "skip per-process enrichment for processes outside a workspace filter, instead of enriching the whole machine and filtering after." Reading `orbit_process::enrich()`/`for_workspace()` for real, before implementing anything, found this doesn't hold up: workspace-containment filtering needs each process's `image_path`, which only enrichment itself produces (one `OpenProcess` + `QueryFullProcessImageNameW` per process) — there is no cheaper way to learn "is this one under the workspace root" without the very call the optimization hoped to skip. Not built. A real example of directive §35's verification philosophy catching a plausible-sounding idea that doesn't survive contact with the actual code.

## What this generation deliberately does not fix

The churn-latency finding is real and now documented, but **no code change was made in response to it this generation** — the actual cause isn't understood well enough yet to target a fix without guessing (directive §41: never claim a fix addresses a cause that isn't confirmed). Named as real, concrete follow-up work: a future generation with either (a) real elevated/WinDbg tooling to inspect what's actually contending, or (b) a controlled experiment isolating spawn-churn from process-count (e.g., 500 *already-running, quiescent* processes vs. 200 *actively spawning* ones) to separate "many processes" from "processes actively being created" as distinct variables — this generation's benchmark conflated them (all 200 extra processes were mid-spawn during the measurement window by construction).

## Limitations

Single machine, single point in time, `n=10` for the churn benchmark specifically (the same small-`n`-means-noisy-tail caveat GEN 14 already applied to its own smallest-`n` benchmarks) — the 961ms max is one real observation, not a stable percentile. Debug-build numbers only, same as GEN 14. No claim this generalizes to a different machine, process count, or churn pattern.
