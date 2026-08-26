# GEN 17 Implementation Plan — Security Hardening

Roadmap (`CLAUDE.md` §32 GEN 17): "Threat modeling, privilege analysis, IPC fuzzing, malformed message testing, access-control testing, kernel boundary testing. Milestone: documented security model for privileged components." `docs/threat-model.md` (GEN 0) named itself: "GEN 17 is where these threats get tested against real code, not just reasoned about."

Written after most of the investigation, not fully before it — this generation was inspection-driven (like GEN 16): the headline finding (the pipe's real ACL) only surfaced by reading `interprocess`'s source and Microsoft's own docs, not by planning to find it in advance. Recorded honestly rather than backfilled as if foreseen.

## Inspection first

Walked `docs/threat-model.md`'s own threat table against the real, current implementation:

- **Kernel boundary testing**: N/A. Zero kernel components exist (CLAUDE.md §10) — nothing to test. Stated plainly, not skipped silently.
- **Malformed message testing**: already real since GEN 1 (`malformed_request_gets_an_error_response_and_the_server_keeps_serving`) and GEN 16 (corrupted snapshot, hung connection). Not rebuilt.
- **Access-control testing**: the threat model's own GEN 1 design requirement — "Default IPC endpoint scoped to the current user session only" — was never actually verified against real code until this generation looked. Real finding: it wasn't true. `orbit-core::server::run` used `interprocess::local_socket::ListenerOptions`, which has no public way to set a security descriptor at all (checked against the crate's own source). Windows's own default security descriptor for a pipe created with no explicit one is real and documented (Microsoft Learn, `CreateNamedPipeW`): "grant full control to the LocalSystem account, administrators, and the creator owner. They also grant read access to members of the Everyone group and the anonymous account." Any local process, any user, could read from Core's pipe.
- **Privilege analysis**: the confused-deputy construction (GEN 11/13 — Core computes, CLI executes) re-inspected by reading `server.rs` end to end — no execution call exists anywhere in Core's snapshot/build handlers, confirming the contract holds by construction, not just by convention. No new test needed; nothing to fix.
- **IPC fuzzing**: real, but never done as a dedicated pass — GEN 16's tests covered specific real bugs, not a batch of hostile inputs for their own sake.

## Scope this generation

1. **Fix the real ACL gap.** Switch `orbit-core::server::run`'s listener from the cross-platform `interprocess::local_socket` API (no security-descriptor setter) to the Windows-native `interprocess::os::windows::named_pipe::PipeListenerOptions` (which has one), with an explicit SDDL DACL (`D:(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)` — owner, Local System, Administrators; no Everyone, no anonymous). The client side (`orbit-cli`, still `local_socket::Stream::connect`) is unaffected — both APIs create/open the same underlying OS object.
2. **Bound message size.** `orbit-ipc` gains `read_message_bounded`/`MAX_MESSAGE_BYTES` (16 MiB) — `read_line` has no size cap, so an unterminated write could grow Core's memory without limit. Server-side only (the side actually exposed to another local process's input).
3. **A real IPC fuzz pass**: a fixed batch of hostile byte sequences (invalid UTF-8, truncated JSON, control bytes, unbalanced braces, embedded NULs, large-but-under-limit unterminated data) sent at a real running Core, asserting only that it survives and keeps serving.
4. **Real oversized-message regression test.**

## Explicitly not built

- No kernel-boundary hardening — nothing exists to harden.
- No formal/coverage-guided fuzzer (`cargo-fuzz`, AFL) — a fixed real batch is the right-sized tool for this generation's actual finding; revisit if evidence ever shows the fixed batch missing something a real fuzzer would catch.
- No cross-user ACL test with a second Windows account — not available in this dev environment; not provisioned without asking. The fix is verified via Microsoft's documented default (what it replaces) and the crate's own source (why the old code couldn't set one), plus every real IPC test in the suite still passing under the new restrictive ACL (proving legitimate same-user access still works) — not by an empirical cross-user negative test. Named as a real limitation, not silently assumed proven.

## Files touched

- `crates/orbit-core/Cargo.toml` — `widestring` dependency (for `SecurityDescriptor::deserialize`).
- `crates/orbit-core/src/server.rs` — native `PipeListenerOptions` + real DACL; `read_message_bounded`.
- `crates/orbit-ipc/src/lib.rs` — `read_message_bounded`, `MAX_MESSAGE_BYTES`, unit tests.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — oversized-message and fuzz-batch tests.
- `docs/adr/020-security-hardening.md` (new), `docs/threat-model.md` (updated), status docs.

## Exit criteria

- [x] `cargo build --workspace` clean.
- [x] `cargo test --workspace` passes (132 tests, up from 126).
- [x] Real binaries: full CLI command set (`ping`/`status`/`discover`/`ps`/`snapshot create`) against the new ACL'd, bounded-read Core — all work exactly as before.
- [x] ADR-020 written; `docs/threat-model.md` updated with the real finding and fix.
- [x] Status docs updated.
