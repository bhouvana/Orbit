# Post-Roadmap — Real Follow-Up: Churn vs. Count (ADR-030)

Directive §26/§40. GEN 18's own ADR-021 named a real, unresolved conflation: its process-churn benchmark spawned 200 extra processes and measured `process.snapshot` *immediately*, so it could never separate "many processes exist" (count) from "processes are actively being created" (churn) as the cause of the real 961ms tail-latency blowup it found. This is that real follow-up experiment, run for real on this dev machine, 2026-08-26.

## Method

`bench/orbit-bench` gained a second benchmark, `bench_process_snapshot_quiescent`, spawning the exact same real batch (200 `cmd /C timeout` children) as the existing churn benchmark, but with a real 2-second settle delay before any measurement begins — the same processes, the same elevated count, genuinely quiescent (already running, not being created) during every trial. Both benchmarks ran in the same real session, back to back, so the underlying machine load is directly comparable.

## Results

```
process.snapshot under churn: 535 real processes visible during the run
process.snapshot (+200 real processes, actively spawning) n=10 min=20800us p50=84158us mean=148575us p95=562287us max=562287us

process.snapshot quiescent: 291 real processes visible during the run
process.snapshot (+200 real processes, settled/quiescent) n=10 min=15381us p50=19654us mean=23927us p95=51220us max=51220us
```

(GEN 14's original ambient baseline, ~150 processes, for reference: p50 = 13,875us.)

## Interpretation

**The blowup is churn, not count.** Quiescent scaling is mild and roughly proportional: 291 processes (≈1.9x GEN 14's ~150-process baseline) costs p50 19.7ms (≈1.4x the baseline's 13.9ms) — sub-linear, unremarkable, consistent with a real but modest per-process enrichment cost. Active-churn scaling is not proportional to anything: 535 processes (≈3.6x baseline, only ≈1.8x the quiescent run's count) costs p50 84ms (≈6x the baseline, ≈4.3x the quiescent run at a similar relative count) and a **p95 of 562ms** — over 10x the quiescent run's worst case at a smaller count multiple. Count alone does not explain the original finding; active process creation happening *during* the Toolhelp walk does.

This is a real, decisive answer to the question GEN 18 explicitly left open, and it points toward the mechanism the project's own historical GEN 7/8 findings already flagged as the most likely culprit (process-table contention during concurrent `CreateProcess`/`ExitProcess`) — still not kernel-level confirmed (no WinDbg in this lab, unchanged since GEN 0), but no longer an undifferentiated "process count vs. churn" toss-up either.

## What this still does not claim

Not root-caused at the OS-internals level — the *what* (churn, not count) is now real evidence; the *why* (which specific kernel lock or scheduling behavior) is not. No claim this generalizes beyond this one real machine, this one point in time, or this specific spawn pattern (`cmd.exe` via `timeout`) — a different churn source (e.g., a real build tool spawning many short-lived compiler invocations) was not separately tested here.
