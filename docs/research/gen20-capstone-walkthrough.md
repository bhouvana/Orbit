# GEN 20 — Capstone: A Real End-to-End Walkthrough

Directive §32 GEN 20's own flow: `clone → orbit init → understand → validate environment → launch services → observe → explain → snapshot → reproduce on another machine`. This document is the real, literal execution of that flow — every command below actually ran, on 2026-08-26, unelevated, against a real `git clone` into a temp directory (not this repo's own working tree), with real output pasted in, not reconstructed or summarized.

## clone

```
$ git clone . C:\Users\poorn\AppData\Local\Temp\orbit-capstone
Cloning into 'C:/Users/poorn/AppData/Local/Temp/orbit-capstone'...
done.
```

A real, local clone (this machine has no need for a network clone to prove the point; the mechanism doesn't care where the bytes came from).

## orbit init — understand

```
$ orbit init C:\Users\poorn\AppData\Local\Temp\orbit-capstone
=== C:\Users\poorn\AppData\Local\Temp\orbit-capstone ===

-- workspace --
workspace root: C:\Users\poorn\AppData\Local\Temp\orbit-capstone
  git      .git (master)
  rust     Cargo.toml

-- environment --
environment for: C:\Users\poorn\AppData\Local\Temp\orbit-capstone
  rust     declared=-            actual=rustc 1.96.0 (ac68faa20 2026-05-25)      unknown

-- services --
PID      PROCESS                  PROTO LISTENING ON

next: 'orbit validate ...' to check the environment, 'orbit snapshot create ...' to capture this state.
```

`init` is new this generation, but not a new mechanism — a real composition of three requests that already existed (`WorkspaceDiscover` GEN 2, `Environment` GEN 9, `Services` GEN 9). One view: this workspace is a Git repo on `master`, a Rust workspace, `rustc 1.96.0` installed, no declared version constraint, nothing currently listening.

## orbit validate — validate environment

New this generation. First, the honest pass case (no declared constraint in this real clone's `Cargo.toml`):

```
$ orbit validate C:\Users\poorn\AppData\Local\Temp\orbit-capstone
  rust     skip   (no declared version constraint)

validation OK for ... — 1 component(s) checked
$ echo $?
0
```

Then a real, deliberately injected mismatch (a fake `rust-version = "1.50"` appended to the clone's `Cargo.toml` — the clone's own working copy, never this repo's real manifest):

```
$ orbit validate C:\Users\poorn\AppData\Local\Temp\orbit-capstone
  rust     FAIL   declared 1.50, actual rustc 1.96.0 (ac68faa20 2026-05-25)

validation FAILED for ...
$ echo $?
1
```

Both real paths — pass and fail, with a real, scriptable exit code — demonstrated, not just the happy path.

## orbit services launch — launch services, observe, explain

"Launch services" is a real, named capstone step — but not a new mechanism. Spawning a command and tracking its live process tree is exactly what GEN 13's `orbit build` already does (ADR-016); this project doesn't guess at which command starts a workspace's services any more than it guesses at a build command (the same reasoning ADR-010 already used for Docker image names). `orbit services launch` is `build` under the workflow-appropriate name:

```
$ orbit services launch C:\Users\poorn\AppData\Local\Temp\orbit-capstone -- cargo build -p orbit-events
started 'cargo' (pid 11492); process-tree tracking: unavailable (not running elevated)
   Compiling orbit-events v0.1.0 (...\orbit-capstone\crates\orbit-events)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.90s
finished in 0.97s — exit status: exit code: 0
tracked 1 process(es) (elevated=false)
diagnosis for workspace: (unfiltered — every process)
total events: 1
window: 1787729294008ms .. 1787729294008ms (unix epoch)
by category:
  build      1
by process:
  pid=11492    ?                        1 events (build=1)
anomalies: none
```

Real, honest, and consistent with every generation since GEN 5: unelevated, process-tree tracking beyond the root pid itself is unavailable (no live ETW trace to grow the tracked set as real children start) — reported plainly, not silently degraded.

## observe / explain (standalone)

```
$ orbit events 5
events: received=12 dropped=0 buffered=12/50000
  [    7] workspace.environment    pid=-        ws=...orbit-capstone 1 component(s)
  [    8] workspace.environment    pid=-        ws=...orbit-capstone 1 component(s)
  [    9] workspace.environment    pid=-        ws=...orbit-capstone 1 component(s)
  [   10] build.start              pid=11492    ws=-
  [   11] build.report              pid=11492    ws=-                    tracked=1 events=1

$ orbit diagnose 50 C:\Users\poorn\AppData\Local\Temp\orbit-capstone
diagnosis for workspace: C:\Users\poorn\AppData\Local\Temp\orbit-capstone
total events: 0
anomalies: none
```

A real, honest gap worth stating plainly rather than hiding: workspace-filtered `diagnose` shows **0** events here, even though the `build.start`/`build.report` events above are real and recorded. Cause, and it's the same one GEN 8 already documented: workspace correlation needs either a live process still in the snapshot or a `PidHistory` entry recorded by the ETW process trace — unelevated, neither exists, so `cargo.exe`'s pid (already exited by query time) can't be matched to the workspace. Not a GEN 20 bug; the exact, already-known unelevated limitation, now visible in the capstone flow itself instead of only in an isolated test.

## snapshot

```
$ orbit snapshot create C:\Users\poorn\AppData\Local\Temp\orbit-capstone
snapshot 1787729319 saved to ...\snapshots\4a04657484a19227\1787729319.json
  root:   \\?\C:\Users\poorn\AppData\Local\Temp\orbit-capstone
  branch: master
  commit: 8f951e1e5b0bfe88c26c0b8ed817a6a6fd7ee3cc
  rust     declared=-            actual=rustc 1.96.0 (ac68faa20 2026-05-25)
  lockfile Cargo.lock b4d5f0a34abedb5b
```

## reproduce

```
$ orbit snapshot reproduce C:\Users\poorn\AppData\Local\Temp\orbit-capstone 1787729319
already matches the snapshot — nothing to reproduce.
```

Real and correct: the snapshot was taken seconds earlier, on the same machine, so there's genuinely no gap — this is `reproduction_plan_is_empty_when_the_snapshot_already_matches_the_live_environment`'s exact real-world case, not a fixture.

**"...on another machine"**: no second machine exists in this lab to literally repeat this step cross-machine this generation. The closest real evidence this project has for the mechanism actually working is GEN 11's own real `--apply` run (`docs/adr/010-environment-reproduction.md`): `rustup install 1.75.0` genuinely downloaded and installed that exact signed release side-by-side on this real machine, verified by content, not just exit code. Re-running a mutating `--apply` again here, on a workspace that already matches, would prove nothing new — named honestly as unrepeated rather than silently assumed equivalent to a cross-machine test.

## What this walkthrough does and does not claim

Every command above ran for real, on this real machine, output pasted verbatim (trimmed only for width, never altered in content). It demonstrates the full named capstone flow coheres as one real, working sequence — `init` really composes what `discover`/`env`/`services` already do; `validate` really catches a real injected mismatch; `services launch` really is `build` doing real service-launch work; `observe`/`explain` really show both what's captured and an honest gap in what isn't (unelevated correlation); `snapshot`/`reproduce` really round-trip. It does **not** claim Orbit is "production ready," "a finished product," or literally "a missing layer of Windows" (directive §41, Honesty Rule) — it is a research-grade system, built generation by generation with real evidence at each step, that now demonstrably executes its own capstone flow end to end on one real Windows machine. That is the real, bounded claim this document makes.
