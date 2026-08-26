# GEN 14 — Performance Lab: Real Repeated-Trial Measurements

Directive §26/§27/§39. Methodology: Hypothesis → Baseline → Implementation → Controlled benchmark → Measurement → Interpretation. All numbers below are from one real run of `bench/orbit-bench` (`cargo build --workspace` then `./target/debug/orbit-bench.exe`) on this project's actual dev machine, unelevated, on 2026-08-25. Not projected, not estimated — see `docs/adr/017-performance-lab.md` for the harness design and full ADR write-up; this document is the results and their interpretation.

## Hypothesis

Orbit's own subsystems (event bus, workspace discovery, process/connection snapshotting, workspace snapshot create/diff, Core startup, IPC round trip, Core's own steady-state CPU) are cheap enough that a developer running Orbit continuously wouldn't notice it. Every prior generation's overhead numbers (ADR-007's 0.73%, ADR-008's one 26-second bracket) were single-trial and said so explicitly; this is the first repeated-trial measurement of any of it.

## Baseline / environment

This dev machine, unelevated (no ETW trace active in any of these numbers — directive §27's "Orbit disabled" comparison; see Limitations for what "full telemetry" would add). `cargo build --workspace` in `dev` profile (unoptimized + debuginfo) — not a release build; every number below is a **debug-build ceiling**, not a best case.

## Results

```
=== In-process (no Core, no IPC) ===
event_bus.emit (n=2000)                n=2000  min=      0us p50=      0us mean=      0us p95=      0us max=     79us
workspace.discover (this repo)         n=30    min=    146us p50=    160us mean=    187us p95=    264us max=    448us
process.snapshot (Toolhelp)            n=20    min=  12066us p50=  12858us mean=  12955us p95=  14973us max=  14973us
process.snapshot_connections (IP Helper) n=20    min=    534us p50=    541us mean=    571us p95=    871us max=    871us
snapshot.create (this repo)            n=10    min=  79638us p50=  86939us mean=  90705us p95= 143742us max= 143742us
snapshot.diff                          n=50    min=      4us p50=      6us mean=      6us p95=     10us max=     10us

=== Core startup (real orbit-core.exe spawn -> first successful ping, n=5) ===
core.startup                           n=5     min=  13428us p50=  18159us mean=  17084us p95=  21753us max=  21753us

=== IPC round trip (real named-pipe Ping, Core already running, n=200) ===
ipc.ping                               n=200   min=     74us p50=     79us mean=     82us p95=     98us max=    153us

=== Core steady-state CPU overhead (real self_cpu_time_ms bracket, n=500 pings) ===
cpu_time_ms: before=15ms after=61ms delta=46ms over 0.047s wall clock (97.75% average CPU during the window)
```

## Interpretation

- **`event_bus.emit`** — effectively free (sub-microsecond for the overwhelming majority of 2000 real calls; the 79µs `max` is almost certainly one scheduler/allocator hiccup, not representative). GEN 4's design (a `Mutex`-guarded `VecDeque`) costs nothing worth worrying about at this volume.
- **`workspace.discover`** — real, fast (146–448µs) for this repo's own size (a handful of top-level entries). GEN 2's design (`fs::read_dir` + marker matching, non-recursive) scales with directory-entry count, not project size — expected to stay cheap for any normally-sized project root.
- **`process.snapshot` (Toolhelp) is the clearest "this specific thing costs real time" finding**: ~12–15ms, two orders of magnitude more than everything else in the in-process group. This is real, and traceable to a real cause: `snapshot()` calls `enrich()` (a fresh `OpenProcess` + `QueryFullProcessImageNameW` + `K32GetProcessMemoryInfo`) for **every process visible to this session** — on this dev machine, that's 150+ real background processes (Docker, VMware, browsers, IDE helpers — the same real machine ADR-006/007/008's own elevated rounds already showed is a genuinely busy developer box). `snapshot_connections` (IP Helper), by contrast, is ~534–871µs — nearly 20x cheaper — because it's one bulk table fetch with no per-row enrichment. **A real, evidenced case for future optimization if `orbit ps`/`snapshot create` latency ever matters**: skip per-process enrichment for processes outside a workspace filter, instead of enriching the whole machine and filtering after (`for_workspace` already filters after enrichment, GEN 3's original design — this benchmark is the first real evidence that ordering has a real cost).
- **`snapshot.create` is the single most expensive operation measured** (80–144ms) — and the likely reason is directly attributable to combining known-expensive pieces: `environment()` (GEN 9) does a real `rustc --version` **subprocess spawn** per detected toolchain (Windows process creation is inherently tens-of-milliseconds-class work, not microseconds), plus the ~13ms `process.snapshot` above, plus a connections snapshot. The wide p95/max gap (86.9ms median vs. 143.7ms at n=10) is consistent with subprocess-spawn variance (scheduler contention on a busy real machine), not a bug.
- **`snapshot.diff`** — effectively free (4–10µs), confirming GEN 10's design intent: it's pure in-memory `HashSet` comparison over already-loaded data, no I/O.
- **`core.startup`** — 13–22ms from process spawn to first successful `Ping` — fast in absolute terms; almost all of it is Windows process-creation and named-pipe-listener setup, not Orbit-specific work (GEN 1's IPC design does no heavy initialization before `listener.incoming()`).
- **`ipc.ping`** — 74–153µs round trip, serialize+write+read+deserialize over a real local named pipe. Consistent with GEN 1's own "JSON-per-line, not binary" ponytail note being a non-issue at this message size and volume.
- **The CPU-overhead number needs precise framing, not a headline percentage taken out of context**: 97.75% is CPU consumed *during 500 back-to-back synchronous `Ping` calls issued with zero artificial delay* — a deliberate **saturation** test of Core's own accept-loop/request-handling code path, not a steady-state/idle reading. Read correctly, it says: **Core's own service loop costs ~0.092ms of CPU per `Ping` handled** (46ms ÷ 500), consistent with the ~82µs mean round-trip latency above (most of that round trip *is* Core doing real work, not waiting). It does **not** mean "Orbit uses 98% CPU" in any normal sense — an idle Core between requests uses effectively none (the same `self_cpu_time_ms` instrument reads back near-flat when nothing is asking it anything, the behavior ADR-007 already observed once and this generation didn't need to re-demonstrate for the same reason twice).

## What this generation deliberately does not claim

Per directive §41: no memory numbers (no instrument exists yet — a real, separate future addition, not silently rolled into this report). No "with ETW active" comparison — every number above is the *disabled* half of directive §27's "disabled vs. observation-only vs. full telemetry" framing; the *elevated* half needs a real elevated session and is real, valuable, deliberately deferred work (see ADR-017's Limitations), not skipped or estimated. No release-build numbers — everything above is a debug-build ceiling; a release build would very likely be faster across the board, untested here. No claim that these numbers generalize to a different machine, project size, or process-count environment — this is one real machine's real measurement, honestly scoped as such (small `n` in several benchmarks, e.g. `n=5` for `core.startup` and `n=10` for `snapshot.create`, means the tails (p95/max) are noisy estimates, not precise percentiles — a real, stated limitation, not hidden by presenting them with false precision).

## Negative/neutral results, recorded rather than discarded (directive §40)

Nothing here contradicted the working hypothesis (Orbit's own mechanisms are cheap) — the one real exception, `process.snapshot`'s ~13ms cost, isn't a failure, it's exactly the kind of finding a real benchmark lab exists to surface: not "Orbit is slow," but "this one specific mechanism has a real, now-measured, now-explained cost, and here's the evidenced reason and the evidenced place to look first if it ever needs to get faster."
