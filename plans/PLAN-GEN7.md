# GEN 7 Implementation Plan — Network Observability

Scope per roadmap (`CLAUDE.md` §32 GEN 7) and `docs/windows-mechanisms.md` §3, which already made the mechanism call (no measurement gate, unlike §2/GEN 6): **user-mode ETW (`TCPIP`/`AFD`) + IP Helper reconciliation, no WFP driver.** This generation implements that decision and verifies it against a real build, not re-decides it.

## Scope (this generation only)

- **Live TCP connection lifecycle**, via `orbit-etw::run_network_trace` — the modern manifest-based `Microsoft-Windows-Kernel-Network` provider (GUID `7dd42a49-5329-4832-8dfd-43d979153a88`), consumed via `UserTrace` + `Provider::by_guid`, same pattern ADR-007 used for the file trace (and the same pattern `ferrisetw`'s own `examples/multiple_providers.rs` uses for this exact provider — the crate's own tested/documented path for network, unlike GEN 6's classic-provider first attempt). Keyword-filtered to `KERNEL_NETWORK_KEYWORD_IPV4` (`0x10`) only. Two event IDs: 12 (TCP connect attempted) and 13 (TCP disconnect issued) — the connection-lifecycle analog of ADR-007's Create/Delete, not send/receive volume (deferred, see below).
- **Point-in-time PID-to-socket reconciliation**, in `orbit-process` (not a new crate — this is a plain user-mode Win32 query, `GetExtendedTcpTable`/`GetExtendedUdpTable`, the same class of mechanism as GEN 3's Toolhelp snapshot, not an ETW/kernel-session mechanism, so it belongs next to `snapshot()` rather than in the ETW-consumption crate). No elevation required — this half is fully verifiable in this unelevated session, unlike the trace.
- IPC surface: `RequestBody::NetConnections { workspace }` / `ResponseBody::NetConnections`, `orbit net [workspace-path]` CLI command, mirroring `ProcessList`/`orbit ps`.
- `Status` gains `etw_network_active`, same `#[serde(default)]` contract as the GEN 5/6 fields.

## Explicitly deferred

- **IPv6** (`KERNEL_NETWORK_KEYWORD_IPV6`, events 28/29, different templates) — IPv4 covers the overwhelming majority of a dev workspace's outbound traffic; doubling the field-mapping surface for v6 isn't this generation's smallest useful slice.
- **UDP connect/accept lifecycle events, and TCP/UDP send/receive volume** (event IDs 10/11/42/43) — connectionless per-datagram events are the volume analog of ADR-007's deferred Read/Write, not a connection lifecycle; same reasoning, same deferral.
- **`Microsoft-Windows-Winsock-AFD`** as a second live provider — `windows-mechanisms.md` §3 named it alongside TCPIP, but `Kernel-Network`'s connect/disconnect+PID already answers directive §21's actual ask (connection-to-process attribution, coarse duration) at the IP layer; AFD would add socket-level (bind/accept/closesocket) detail that's largely redundant for that ask. Scope decision, not an oversight — recorded here and in ADR-008.
- **TCP Accept (event 15, inbound/server-side)** — outbound is the primary case for a dev workspace (package managers, registries, APIs); inbound-listener attribution is a smaller, separate use case.
- Byte-order correctness of `daddr`/`saddr`/`dport`/`sport` parsing is implemented against documented field semantics (network byte order — matches the classic `TcpIp_TypeGroup1`/`Extension("Port")`/`Extension("IPAddrV4")` MOF qualifiers the modern manifest was generated from) but **not yet verified against a live capture** — same "build against documentation, correct against real elevated evidence" discipline as ADR-006/007, explicitly flagged rather than asserted as certain.
- Workspace-scoping of the live trace (PID-filtering the ETW session itself) — same open item ADR-007 already left for the file trace; the IPC layer filters client-side (`for_workspace`'s pid set) the same way `ProcessList` already does.

## Files touched

- `crates/orbit-process/Cargo.toml` — add `Win32_NetworkManagement_IpHelper`, `Win32_Networking_WinSock` features.
- `crates/orbit-process/src/lib.rs` — `ConnectionProtocol`, `TcpState`, `Connection`, `tcp_connections()`, `udp_connections()`, `snapshot_connections()`.
- `crates/orbit-etw/src/lib.rs` — `NetworkEventKind`, `NetworkTraceEvent`, `NetworkTrace`, `run_network_trace()`, `to_network_event()`.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::NetConnections`, `ResponseBody::NetConnections`, `ConnectionInfo`; `Status` gains `etw_network_active` (`#[serde(default)]`).
- `crates/orbit-core/src/server.rs` — `ServerState.etw_network_active`; start the network trace alongside process/file (independent `UserTrace`, can fail on its own); handle `NetConnections`.
- `crates/orbit-cli/src/main.rs` — `orbit net [workspace-path]`; `status` output shows `etw.net=`.
- `crates/orbit-core/tests/ipc_roundtrip.rs` — extend the ETW-unavailable test for the third trace; new `net_connections_includes_a_listener_this_test_opens` (real, unelevated, no admin needed — see Verification).
- `docs/adr/008-network-attribution.md` (new, written after verification).
- `docs/windows-mechanisms.md` §3, `docs/adr/README.md`, `CLAUDE.md`, `README.md` — updated at the end.

## Exit criteria

- [ ] `orbit-etw` network-trace code compiles against the real `ferrisetw` API.
- [ ] `orbit-process` connection-snapshot code compiles against the real `windows` crate IP Helper bindings.
- [ ] `cargo test --workspace` passes, including a real (not mocked) unelevated test that opens a real TCP listener and finds it in `tcp_connections()`.
- [ ] Real binaries, unelevated: all three traces degrade gracefully; `orbit net` returns real connection data (no elevation needed for this half).
- [ ] Elevated verification (user, same as GEN 5/6 — this agent cannot self-elevate): `orbit status` reports `etw.net=active`; `orbit events` shows real `etw.net_tcp_connect`/`etw.net_tcp_disconnect` pairs with correct PIDs during real network activity (e.g. `cargo fetch`, a `curl`/browser request). This is the round that confirms or corrects the unverified byte-order assumption above.
- [ ] ADR-008 written after the above, describing what was actually verified vs. what remains an implementation-time assumption pending that elevated round.
- [ ] Status docs updated.
