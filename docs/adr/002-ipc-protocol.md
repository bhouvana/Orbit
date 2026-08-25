# ADR-002 — IPC Protocol (CLI ↔ Core)

Status: accepted
Generation: GEN 1
Date: 2026-08-25

## Problem

The CLI and Core are separate processes; they need a way to talk that satisfies `docs/threat-model.md`'s GEN 0 requirements (versioned, malformed-input-safe, local-only) without pulling in more machinery than GEN 1 needs.

## Context

Threat model (GEN 0) requires: local-only reachability, message versioning, no crash on malformed input, no confused-deputy elevation. Directive §24 requires an explicit typed protocol, not raw serialized objects.

## Options considered

- **Raw TCP loopback socket.** Rejected: reachable from any local process regardless of user session semantics are murkier than a named pipe's default DACL, and it's one more thing to firewall/explain. A named pipe (via `interprocess`'s local-socket abstraction) is the idiomatic Windows-local IPC primitive and gets a sane default ACL from the OS.
- **Length-prefixed binary (bincode) framing.** Rejected for GEN 1: no measured need for wire efficiency yet at "a few CLI calls a minute" volume, and newline-delimited JSON is trivially debuggable by eye during this phase. Flagged in `orbit-ipc/src/lib.rs` as a `ponytail:` item to revisit once GEN 4+ pushes real event volume over a similar path.
- **Persistent multi-request session per connection.** Rejected for GEN 1: adds a borrow/ownership complication (see Implementation) for no current client that needs it. One request per connection, chosen.

## Decision

`orbit-ipc` (new crate) defines `Request { version, body: RequestBody }` / `Response { version, body: ResponseBody }`, both `serde`-derived, sent as one `\n`-terminated JSON object per message over an `interprocess` local socket named `orbit-core`. `PROTOCOL_VERSION` is checked server-side; a mismatch produces an `Error` response, not a crash or a silent misinterpretation.

## Implementation

- `crates/orbit-ipc/src/lib.rs` — types, `PROTOCOL_VERSION`, `PIPE_NAME`, `write_message`/`read_message` (the latter returns `Ok(None)` on clean EOF vs. `Err` on a malformed line, so a server can tell "client hung up" from "client sent garbage").
- `crates/orbit-core/src/server.rs::handle_connection` — reads one message via a `BufReader` owning the connection, then calls `.into_inner()` to get the connection back for writing the response. This sidesteps a double-borrow (`Read` via `&Stream` while also needing `Write` via `&mut Stream` in a loop) by design: GEN 1 never loops on one connection, so there's no live borrow conflict to route around with `try_clone`.
- `crates/orbit-cli/src/main.rs::send` — mirrors the client half.

## Verification

Integration tests in `crates/orbit-core/tests/ipc_roundtrip.rs` cover: ping round-trip with correct pid, status round-trip, workspace-id round-trip (including path-spelling stability), missing-path error response, malformed-JSON input producing an `Error` response *and* the server continuing to serve subsequent connections (directly verifies the threat model's "malformed messages must never crash Orbit" requirement), and a protocol-version mismatch producing an `Error` response. All pass (`cargo test --workspace`). Also manually exercised via the compiled `orbit-core.exe`/`orbit.exe` binaries.

## Performance implications

Not benchmarked. One thread per connection, one accept loop — fine at CLI-invocation volume, unverified beyond that.

## Security implications

Named pipe with the OS default ACL (same-user reachability) — not yet explicitly hardened or tested against a cross-user connection attempt. That's a gap against `docs/threat-model.md`'s "Spoofing" mitigation row, tracked for GEN 17 (Security Hardening), not closed here. No privileged action exists yet for a confused-deputy scenario to apply to — revisit when Core does anything privileged (GEN 5+).

## Failure modes

Malformed JSON → `Error` response, connection continues to be usable for the *next* connection (not the same one — GEN 1 is one-shot per connection). Version mismatch → `Error` response. Connection dropped mid-message → `read_message` returns `Ok(None)` or an `io::Error`, handled without panicking (`handle_connection` never calls `.unwrap()` on network input).

## Alternatives rejected

See "Options considered."

## Limitations

No authentication beyond OS-level pipe ACL (untested). No encryption (unnecessary for same-machine loopback IPC). No persistent sessions, no streaming/subscription model — needed once a `watch`-style command exists (post-GEN-4, once there's an event stream to watch).
