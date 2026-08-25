# Phase Workflow

The process to run for every generation (GEN N) and every significant unit of work inside one. This is [`CLAUDE.md`](../CLAUDE.md) §33/§35/§36/§44 turned into a checklist. Follow it in order; don't skip a step because the work "obviously" doesn't need it — GEN 0 and GEN 1 both went through all of it and it caught real things (the WDK gap, the borrow-checker shape of the IPC loop, the malformed-message test).

## 1. Inspect

Before writing anything: read the current state.

- What exists in the repo already (`git log`, `docs/adr/README.md`, the crate/module this touches)?
- What does `CLAUDE.md`'s Current Status section say is done vs. next?
- What does the relevant ADR (if any) already decide? Don't re-decide it.
- What build tooling and dependencies are already in play (`Cargo.toml`, `docs/gen0-lab-status.md` for the Windows toolchain)?

Skipping this is how you re-implement something two files over, or re-litigate a decision that already has an ADR.

## 2. Research

For anything touching a Windows mechanism (API, ETW provider, driver concept, signing requirement): confirm it against current, authoritative documentation before designing around it — Microsoft Learn, WDK/SDK headers actually present on the machine, or a targeted web search if you're not certain. Never hallucinate a Windows API or assume undocumented behavior (`CLAUDE.md` §9). If a mechanism decision was already made in `docs/windows-mechanisms.md`, start there instead of re-researching from scratch.

## 3. Identify the highest-risk decision

Every generation has one or two decisions that are expensive to get wrong (a wire format, a threading model, a kernel-vs-user-space call). Name it explicitly before writing code. That's usually the thing worth an ADR.

## 4. Ask, only if it's genuinely the user's call

Proceed on sensible defaults for ordinary implementation choices — state the default chosen and move on. Stop and ask only when a decision materially changes **scope, security, compatibility, architecture, implementation language, or long-term direction** (`CLAUDE.md` §44's list). GEN 1's "application vs. Windows Service" was a default worth stating, not a question worth blocking on. A kernel-vs-ETW call for GEN 6, if the evidence is ambiguous, is worth asking about.

## 5. Scope

State the smallest slice that's actually useful for this generation, and say what's explicitly deferred and why (YAGNI, anti-slop §45). Every deferral either gets a `ponytail:` comment at the point it's cut, or a "Limitations" line in the eventual ADR — not silence. Don't scaffold for a future generation's code (no empty crates, no placeholder abstractions) — `docs/repo-structure.md` says which generation creates what; don't create it early.

## 6. Plan

For anything more than a trivial change: write or update a short plan (a `PLAN-GENn.md` at the repo root, following the pattern in `PLAN-GEN0.md`) listing the files that will be touched and the exit criteria. Keep it a checklist, not a design essay — the design reasoning belongs in the ADR once it's built.

## 7. Build

Follow the existing patterns in the repo (module layout, naming, error handling style already established in `orbit-core`/`orbit-ipc`). Minimum dependencies that actually solve the problem — stdlib first, then a well-established crate, never a hand-rolled reimplementation of what one already does correctly (e.g. `interprocess` for named pipes, not raw `CreateNamedPipeW` FFI, unless a real reason forces it). Mark deliberate shortcuts with a `ponytail:` comment naming the ceiling and the upgrade trigger.

## 8. Verify

Every non-trivial branch, loop, parser, or security-relevant path gets a runnable check — a unit test at minimum. For anything crossing a trust boundary (IPC, config parsing, future kernel input), the check must include the adversarial case: malformed input, missing file, wrong version, unreachable path — and confirm the system degrades to an `Error` response or documented failure, not a crash or a hang. Run the checks and read the actual output before claiming anything passes (`superpowers:verification-before-completion` — evidence before assertions, always).

## 9. Test end-to-end, not just unit-level

Where the unit under test is meant to be used as a real running program (a server, a CLI), actually run the built binaries against each other at least once per generation, the way GEN 1 ran `orbit-core.exe` + `orbit.exe` over a live named pipe. Unit tests catch logic bugs; running the real artifact catches integration bugs unit tests can't see (wrong pipe name, wrong working directory, a flag that doesn't do what the test harness assumed).

## 10. Document

- Write the ADR(s) for decisions actually made this generation — **after** they're implemented and verified, describing what was actually built (`CLAUDE.md` §34). Use `docs/adr/000-template.md`.
- Update `docs/adr/README.md`'s status column.
- Update any GEN 0 planning doc the new work supersedes or extends (`docs/repo-structure.md`, `docs/threat-model.md` if a new trust boundary appeared, `docs/windows-mechanisms.md` if new evidence changes a prior call).
- Update `CLAUDE.md`'s **Current Status** section and the root `README.md` status section.
- If this generation measured something (`CLAUDE.md` §26–§28), the numbers go in the ADR's "Performance implications" section or a `docs/research/` artifact (§39) — never asserted without a benchmark backing them, and negative results get written up too (§40).

## 11. Commit

Small, meaningful commits (`CLAUDE.md` §43) — one per coherent engineering step, not one giant "finished GEN N." Never `--no-verify`, never force-push, never auto-push without being asked.

## Definition of done (apply before calling a generation complete)

Straight from `CLAUDE.md` §33 — all ten, not a subset:

1. architecture documented
2. implementation exists
3. invariants defined
4. tests exist
5. failure modes tested
6. performance measured where relevant
7. security implications considered
8. reproducibility addressed where relevant
9. limitations documented
10. an ADR records the actual decision

If any of these is missing, the generation isn't done — say so plainly rather than rounding up.

## Anti-patterns this workflow exists to prevent

- Building GEN N+2's scaffolding while doing GEN N (violates §5/§45 — caught by step 5).
- Claiming "tests pass" without having actually run them this session (violates verification-before-completion — caught by step 8).
- A kernel component built because it's the "proper" way, without a measured reason (violates §10/§46 — caught by step 3/4).
- An ADR that describes what was *planned* rather than what was *built and verified* (violates §34 — caught by step 10's ordering: document after, not before).
- A generation marked complete because "the demo works" (violates §33 explicitly — caught by the Definition of Done list).
