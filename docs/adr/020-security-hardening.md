# ADR-020 — Security Hardening (GEN 17)

Status: accepted
Generation: GEN 17
Date: 2026-08-26

## Problem

Roadmap (`CLAUDE.md` §32 GEN 17): "Threat modeling, privilege analysis, IPC fuzzing, malformed message testing, access-control testing, kernel boundary testing. Milestone: documented security model for privileged components." `docs/threat-model.md` named itself, at GEN 0: "GEN 17 is where these threats get tested against real implementation... and this document gets rewritten from evidence."

## Context

Walking the threat model's own IPC threat table against the real, current implementation surfaced one real, unclosed gap: the table's own GEN 1 design requirement — "Default IPC endpoint scoped to the current user session only" — had never actually been verified against real code. `orbit-core::server::run` built its listener with `interprocess::local_socket::ListenerOptions`, the cross-platform API this project has used since GEN 1.

Everything else in the threat table was already real and closed, not rebuilt: malformed-but-complete requests (GEN 1), corrupted on-disk snapshots and a hung connection (GEN 16), the confused-deputy construction (GEN 11/13, re-verified this generation by reading `server.rs` end to end — no execution call exists anywhere in Core's snapshot/build handlers). Kernel boundary testing is inapplicable — zero kernel components exist (CLAUDE.md §10).

## Investigation

Reading `interprocess` 2.4.3's own source (`local_socket/listener/options.rs`) found `security_descriptor: Option<SecurityDescriptor>` as a real field on `ListenerOptions` — but `pub(crate)`, with no public setter anywhere in the crate for the cross-platform API. So Core's pipe had always been created with `None`, meaning Windows's own default security descriptor applied. Fetched Microsoft's own `CreateNamedPipeW` documentation (Microsoft Learn, not memory) to state that default precisely rather than assume it: "If `lpSecurityAttributes` is NULL, the named pipe gets a default security descriptor... The ACLs in the default security descriptor for a named pipe grant full control to the LocalSystem account, administrators, and the creator owner. They also grant read access to members of the Everyone group and the anonymous account." Confirmed the pipe genuinely existed at `\\.\pipe\orbit-core` (`Get-ChildItem \\.\pipe\`, real, against a real running Core) — real evidence the gap wasn't theoretical.

The Windows-native `interprocess::os::windows::named_pipe::PipeListenerOptions` (a lower-level API this project hadn't used before) does expose a real, public `.security_descriptor(Option<SecurityDescriptor>)` setter (`builder_setters!` macro, checked directly). `SecurityDescriptor::deserialize(&U16CStr)` parses a real, documented Windows format — SDDL (Security Descriptor Definition Language) — rather than requiring hand-built binary ACL structures. Fetched Microsoft's own SID-strings reference to confirm the exact two-letter SDDL codes used (`OW` = Owner Rights, dynamically resolves to the object's real owner; `SY` = Local System; `BA` = Built-in Administrators) rather than trusting memory for a security-relevant string.

## Decision

`orbit-core::server::run` now builds its listener via `PipeListenerOptions` with an explicit DACL: `D:(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)` — full control to the pipe's real owner (the user Core runs as), Local System, and Built-in Administrators. No `Everyone` (`WD`), no `Authenticated Users` (`AU`), no anonymous. The client side (`orbit-cli`, still `interprocess::local_socket::Stream::connect`) is unaffected — both APIs create/open the same real OS object (`\\.\pipe\orbit-core`), so nothing about the wire protocol or the CLI changes.

Second, real, related finding from the same pass: `orbit_ipc::read_message`'s `read_line` has no size cap, so an unterminated write from another local process could grow Core's memory without bound — the threat table's own "bound message size" mitigation, never actually implemented. Fixed: `read_message_bounded`/`MAX_MESSAGE_BYTES` (16 MiB — vastly larger than any real payload GEN 14 ever measured, existing only as a real ceiling) walks `fill_buf`/`consume` by hand (the primitives `read_line` itself is built on, since `read_line` has no way to abort mid-line) and is used server-side, where a same-user (or more privileged — now the only reachable class of peer, post-ACL-fix) process's input is what's actually exposed to this project's own request-handling code.

Third: a real, fixed-batch IPC fuzz pass — invalid UTF-8, truncated JSON, control bytes, unbalanced braces, embedded NULs, large-but-under-the-limit unterminated data — each sent at a real running Core, asserting only that the server survives and keeps serving. Not a coverage-guided fuzzer (`cargo-fuzz`/AFL); a fixed real batch is the right-sized tool for this generation's actual finding (directive's "stdlib/simplest-tool-first" reasoning, applied to a security pass rather than a code-generation one).

## Implementation

- `crates/orbit-core/Cargo.toml` — `widestring` dependency (same version `interprocess` already pulls transitively) for `SecurityDescriptor::deserialize`.
- `crates/orbit-core/src/server.rs` — `PIPE_DACL_SDDL`, native `PipeListenerOptions`/`DuplexPipeStream`/`pipe_mode` imports replacing the cross-platform `local_socket` listener API; `read_message_bounded` wired into `handle_connection`.
- `crates/orbit-ipc/src/lib.rs` — `MAX_MESSAGE_BYTES`, `read_message_bounded`, 4 new unit tests (parses under the limit, `None` on clean EOF, rejects an oversized unterminated line, accepts a line exactly at the limit).
- `crates/orbit-core/tests/ipc_roundtrip.rs` — `a_request_line_exceeding_the_size_limit_is_rejected_not_hung_or_crashed`, `a_batch_of_malformed_inputs_never_crashes_the_server`.
- `docs/threat-model.md` — GEN 17 update recording the real finding and fix directly in the threat table, plus a closing "what GEN 17 tested against real code" section.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 132 tests passing (126 before this generation + 2 new integration tests + 4 new `orbit-ipc` unit tests). The full 38-test IPC integration suite passes under the new restrictive ACL — real, direct evidence that legitimate same-user access still works, not just an assumption. Real binaries: a fresh `orbit-core.exe` under the new listener, then a real CLI session (`ping`, `status`, `discover .`, `ps`, `snapshot create .`) — every command worked identically to before this generation. `Get-ChildItem \\.\pipe\` confirmed the real pipe object exists at the expected path both before and after the fix.

Attempted and inconclusive, recorded honestly rather than omitted: reading the live pipe's SDDL back out via ad-hoc `GetNamedSecurityInfoW` P/Invoke from PowerShell returned `ERROR_INVALID_PARAMETER` on repeated attempts (marshaling issue in the throwaway script, not evidence against the fix — the fix's own construction is independently verified via the crate's source and Microsoft's documentation, and via the real functional test suite passing). `icacls` against the live pipe returned "All pipe instances are busy" (`ERROR_PIPE_BUSY`), a real, observed limitation of that tool against this pipe's instance-availability semantics — every real `local_socket::Stream::connect` call from this generation's own tests and CLI session succeeded without issue, so this is a tooling gap, not a functional one.

## Performance implications

None measurable. `SecurityDescriptor::deserialize` and listener construction happen once at Core startup, not per-request. `read_message_bounded`'s `fill_buf`/`consume` loop is the same work `read_line` already did internally, just with one comparison added per chunk — GEN 14's `ipc.ping` benchmark (74-153µs round trip) is not expected to move, not re-benchmarked this generation since nothing in the hot path changed algorithmically.

## Security implications

This ADR *is* the security-implications record for this generation. Real gap closed: the pipe's ACL, previously the Windows default (Everyone + anonymous read), now explicit and restrictive (owner + SYSTEM + Administrators only). Real gap partially closed: message size, previously unbounded, now capped at 16 MiB server-side. Real gaps still open, named rather than hidden: connection-count/backpressure bounding (a flood of simultaneous connections is unaddressed — GEN 16's thread-per-connection fix bounds one *hung* connection's blast radius, not a flood of many); cross-user ACL *denial* was not empirically tested (no second Windows account in this dev environment).

## Failure modes

An oversized, unterminated request now fails with a real `InvalidData` error instead of growing memory forever — the connection's thread reports the error and the connection closes, the same "malformed request" path GEN 1 already established, just reached via a new cause. A malformed SDDL string would fail at Core startup (`SecurityDescriptor::deserialize` returning `Err`, propagated via `?` out of `run()`, the same clean-exit contract `Config::load_or_default`'s corrupted-file case already has) — not a risk in practice since `PIPE_DACL_SDDL` is a fixed, tested constant, not user input.

## Alternatives rejected

Cross-platform `local_socket::ListenerOptions` with no security descriptor (the status quo through GEN 16) — rejected because it's the actual bug this generation exists to fix. A coverage-guided fuzzer (`cargo-fuzz`) for the IPC layer — considered, not built: this generation's fuzz pass exists because a real, specific finding (message-size) demanded verification, not because fuzzing infrastructure was judged independently worth standing up; revisit if a future finding needs it.

## Limitations

**No connection-count/backpressure bounding.** A flood of many simultaneous connections (not just one hung one) could still exhaust threads — named in both this ADR and `docs/threat-model.md`'s GEN 17 update, not silently accepted. **No cross-user ACL denial test.** The fix is verified via documentation, source inspection, and a full passing test suite (proving it doesn't break legitimate access) — not via an empirical test proving a different user's process is actually denied, since no second Windows account exists in this dev environment. A real, named gap, not assumed closed. **SDDL, not a general-purpose ACL API.** The DACL is a fixed string, not configurable — matches every other fixed-constant precedent in this codebase (`PidHistory`/`BuildTracker` capacities, `CONNECTION_TIMEOUT`'s GEN 16 predecessor); revisit together if a real need for per-deployment ACL customization ever appears. **Windows-only investigation and fix**, consistent with this whole project's Windows-first scope (directive §9) — makes no claim about any other platform.
