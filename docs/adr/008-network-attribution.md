# ADR-008 — Network Attribution (GEN 7)

Status: accepted
Generation: GEN 7
Date: 2026-08-25

## Problem

GEN 5/6 gave Orbit live process and filesystem telemetry. Network is the third leg directive §21/§32 GEN 7 asks for: "connection-to-process-to-workspace attribution and coarse volume/duration" — explicitly *not* packet inspection. Without it, Orbit can see that `npm install` ran and what files it touched, but not what it talked to, or which process a stalled/failing connection belongs to.

## Context

`docs/windows-mechanisms.md` §3 already made the kernel-vs-user-space call at GEN 0, and — unlike §2's filesystem call — did not condition it on a measurement: **user-mode ETW (`TCPIP`/`AFD`) + IP Helper reconciliation, no WFP driver.** WFP kernel callouts exist to intercept and decide traffic inline (firewalls, VPN clients); Orbit only needs to observe and attribute, the same "observe, don't veto" reasoning §1 already used to reject `PsSetCreateProcessNotifyRoutineEx` for process lifecycle. This ADR implements that decision and refines it at the implementation level, the same relationship ADR-006/007 have to §1/§2.

## Options considered

- **Classic MOF `TcpIp` kernel provider** (GUID `9a280ac0-c8e0-11d1-84e2-00c04fb998a2`, `EVENT_TRACE_FLAG_NETWORK_TCPIP`) via `KernelTrace` — `ferrisetw` ships a pre-built `kernel_providers::TCP_IP_PROVIDER` const, the same shape as GEN 5's classic Process provider. Rejected: unlike the Process provider, `ferrisetw`'s own examples don't exercise this one at all, and ADR-007 already found that a classic-provider flag can silently deliver nothing (`DISK_FILE_IO_PROVIDER`) or pure unattributed noise (`FILE_IO_PROVIDER`) despite compiling and "working" by every static check — a real, demonstrated risk class for this crate's classic-provider path specifically, not a hypothetical one.
- **Modern manifest-based `Microsoft-Windows-Kernel-Network` provider** (GUID `7dd42a49-5329-4832-8dfd-43d979153a88`) via `UserTrace` + `Provider::by_guid`. Chosen — see Decision. This is also literally what `ferrisetw`'s own `examples/multiple_providers.rs` demonstrates for network events, the same "the crate's own working example is the safer bet" reasoning ADR-007 used to move off the classic `FileIo` provider.
- **`Microsoft-Windows-Winsock-AFD`** as a second live provider, alongside Kernel-Network — named in `windows-mechanisms.md` §3. Deferred: Kernel-Network's connect/disconnect events, attributed by PID, already answer directive §21's actual ask at the IP layer (which process, which peer, roughly how long). AFD would add socket-level detail (bind/accept/closesocket) that's largely redundant for that ask — a scope decision recorded here, not an oversight.
- **IPv6, UDP connect lifecycle, and TCP/UDP send/receive volume** (event IDs 10/11/28/29/42/43) — deferred. Send/receive are connectionless per-datagram/per-segment events, the volume analog of ADR-007's deferred Read/Write, not lifecycle; UDP has no connect/disconnect concept at all. IPv4-only TCP connect(12)/disconnect(13) is this generation's smallest useful slice, the same "lifecycle events only" scoping ADR-007 used for Create/Delete.

## Decision

**Two independent mechanisms, matching `windows-mechanisms.md` §3 exactly:**

1. **Live connection lifecycle** — `orbit_etw::run_network_trace`, a third independent `UserTrace` (alongside ADR-007's file trace), consuming `Microsoft-Windows-Kernel-Network` keyword-filtered to `KERNEL_NETWORK_KEYWORD_IPV4` (`0x10`). Event 12 (`Connectionattempted`) → `NetworkEventKind::TcpConnectAttempted`, event 13 (`Disconnectissued`) → `TcpDisconnectIssued`, mapped from the schema's `PID`/`saddr`/`daddr`/`sport`/`dport` fields (not the event header — same reasoning as ADR-006's Process events: "you may not be able to use the ProcessId... members of EVENT_TRACE_HEADER," per the classic [`TcpIp` class docs](https://learn.microsoft.com/en-us/windows/win32/etw/tcpip) this manifest descends from).
2. **Point-in-time PID-to-socket reconciliation** — `orbit_process::{tcp_connections, udp_connections, snapshot_connections}`, a plain user-mode `GetExtendedTcpTable`/`GetExtendedUdpTable` query (IP Helper API). Lives in `orbit-process`, not `orbit-etw`, because it isn't ETW at all — same class of mechanism as that crate's existing Toolhelp snapshot (query fresh, no session, no elevation), not the live-trace class of mechanism `orbit-etw` houses. This is the half `windows-mechanisms.md` §3 called "fine for periodic reconciliation... not an event stream," implemented as exactly that.

`Status` gains `etw_network_active`; `RequestBody::NetConnections { workspace }` / `orbit net [workspace-path]` mirror `ProcessList`/`orbit ps`, filtering client-side against `ProcessGraph::for_workspace`'s pid set — the mechanism itself is system-wide, not workspace-scoped, the same open item ADR-007 left for the file trace.

## Implementation

- `crates/orbit-etw/src/lib.rs` — `NetworkEventKind`, `NetworkTraceEvent`, `NetworkTrace`, `run_network_trace()`, `to_network_event()`, `parse_ipv4()`, `parse_port()`.
- `crates/orbit-process/src/lib.rs` — `ConnectionProtocol`, `TcpState`, `Connection`, `tcp_connections()`, `udp_connections()`, `snapshot_connections()`, `network_order_addr()`, `network_order_port()`, `fetch_table()`.
- `crates/orbit-process/Cargo.toml` — `Win32_NetworkManagement_IpHelper`, `Win32_Networking_WinSock` features added.
- `crates/orbit-ipc/src/lib.rs` — `RequestBody::NetConnections`, `ResponseBody::NetConnections`, `ConnectionInfo`; `Status.etw_network_active` (`#[serde(default)]`).
- `crates/orbit-core/src/server.rs` — `ServerState.etw_network_active`; third independent trace startup; `NetConnections` handling with the workspace pid-filter.
- `crates/orbit-cli/src/main.rs` — `orbit net [workspace-path]`; `status` prints `etw.net=`.

## Verification

**IP Helper reconciliation — fully verified, unelevated, in this session, with real assertions against real sockets, not mocks:** `tcp_connections_finds_a_real_listener_this_test_opens` binds a real `TcpListener` on an ephemeral loopback port and asserts it appears with the correct PID, `127.0.0.1` local address, `Listen` state, and no fabricated peer; `udp_connections_finds_a_real_socket_this_test_opens` does the same for a real `UdpSocket`. These are also the real test of `network_order_addr`/`network_order_port`'s byte-order reasoning — if that reasoning were wrong, the port/address wouldn't match, and it does. Real end-to-end run (unelevated `orbit-core.exe` + `orbit.exe net`) additionally showed correctly attributed, correctly formatted real system state beyond the test's own sockets: real `LISTEN`/`TIME_WAIT`/`ESTABLISHED` rows with correct PIDs, including real outbound HTTPS connections (port 443) to real external IPs from real running processes on the user's machine — not fabricated data.

**ETW traces, all three, unelevated (this environment's only privilege level) — the graceful-degradation contract holds:** `cargo test --workspace`, 44 tests (up from 39), all pass, including the extended `etw_traces_unavailable_without_elevation_are_reported_not_a_crash` (now asserting all three `etw_*_active` flags are `false`, and `etw.net_unavailable` is recorded) and the two new `NetConnections` IPC tests. Real binaries: `orbit-core.exe` started and stayed up unelevated; `orbit.exe status` reported `etw.net=unavailable (not running elevated)`; Core kept serving every other request. **A real, unplanned finding, not a bug in this generation's own code:** the unelevated failure surfaced as `EtwNativeError(AlreadyExist)` rather than the expected `Access is denied` — traced to `logman query -ets` showing `OrbitProcessTrace`/`OrbitFileTrace`/`OrbitNetworkTrace` all still `Running` after this session's own earlier unelevated `cargo test` runs and a killed `orbit-core.exe`, and `logman stop <name> -ets` itself refusing without elevation. This is ADR-001's already-documented "no graceful shutdown leaks the kernel trace session" limitation (first observed in GEN 6's exit criteria) now confirmed to extend to a third trace name and to `UserTrace` sessions, not a new failure mode this generation introduced — the boolean contract (`etw_network_active: false`, Core keeps serving) held regardless of which underlying OS error caused it.

**Elevated verification — done by the user, same division of labor as GEN 5/6 (this agent cannot self-elevate; no UAC prompt was triggered by Claude).** With `orbit-core.exe` running as Administrator (`orbit status`: `etw.process=active etw.file=active etw.net=active`) and a real `Invoke-WebRequest` generating fresh traffic, `orbit events 5000 | Select-String net_tcp` showed real, correctly-attributed pairs:

```
[5557] etw.net_tcp_connect      pid=13148 127.0.0.1:60085 -> 127.0.0.1:4973
[5563] etw.net_tcp_disconnect   pid=8432  127.0.0.1:4973  -> 127.0.0.1:60085
[5564] etw.net_tcp_disconnect   pid=13148 127.0.0.1:60085 -> 127.0.0.1:4973
[7350] etw.net_tcp_disconnect   pid=8008  192.168.68.105:56656 -> 160.79.104.10:443
```

This confirms the `parse_ipv4`/`parse_port` byte-order reasoning above, not just the documentation it was built from: (1) the client (`13148`) and server (`8432`) sides of the *same* local connection report their local/remote endpoints correctly swapped relative to each other — self-consistent, not two independently-plausible-looking guesses; (2) `192.168.68.105 → 160.79.104.10:443` for pid `8008` matches, address-for-address, what this same generation's independently-implemented IP Helper snapshot (`tcp_connections()`) had already shown for that exact pid in an earlier unelevated run — two different mechanisms agreeing on the same real data; (3) port `4973` decoded correctly — had `parse_port`'s `swap_bytes` been wrong, this would have shown `27923` (the byte-swapped value) instead, and it didn't. No corrections were needed this generation, unlike ADR-007's `SetDelete`/`DeletePath` surprise — the documented field semantics held up against the real capture.

**A real, expected side effect surfaced during this round, not a bug:** the default 1024-entry event bus (ADR-011) was overwhelmed within seconds by unrelated background file-creation noise (Brave/Dell services), evicting the net events before they could be read — the same bus-capacity problem ADR-007 already found for the file trace, now confirmed to also starve the network trace when both run together. Worked around for this verification by raising `event_buffer_capacity` in `config.toml` to 50000; not fixed at the default, same "visible, not silently fixed" stance ADR-007 took — see Limitations.

## Performance implications

Not measured this generation — same position ADR-006 took for GEN 5 (a real number needs GEN 14's benchmark lab to mean anything), and consistent with ADR-007's finding that ETW trace overhead is small (~0.73% CPU across two traces under real load) — a third trace of the same kind is not expected to change that order of magnitude, but that expectation is not asserted as measured. `cpu_time_ms` (ADR-007) is already wired to include this trace's cost in Core's own accounting the moment it runs elevated, so a real before/after number is available the next time someone runs the elevated round — not a separate instrument needed for this ADR.

## Security implications

No new trust boundary beyond ADR-006/007's existing "Core ↔ Windows" boundary (`docs/threat-model.md`) — a third kernel-adjacent ETW consumer under the same elevation requirement. New data class captured, though: IP addresses and ports, both local and remote — this is directive §31's "network endpoints" asset, explicitly named in `docs/threat-model.md`'s Assets section since GEN 0. No hostnames, no packet payloads, no TLS contents — only the 4-tuple + PID + connection lifecycle, matching directive §21's explicit "not packet inspection" boundary. `orbit net`'s IP Helper half exposes the same class of information any unprivileged user can already see via `netstat -ano` — no new privilege is required to obtain it, and none is granted by Orbit having it.

## Failure modes

Same contract as ADR-006/007 for all three failure surfaces:
- `run_network_trace` failing (not elevated, or any other `start_and_process` error) → `etw.net_unavailable` event, `etw_network_active: false`, Core continues normally — verified unelevated in this session (see Verification), including the `AlreadyExist` variant.
- A record whose schema doesn't parse, or a field that doesn't parse as expected → `to_network_event`/`parse_ipv4`/`parse_port` return `None` for that field/event, never a panic — same "one bad element doesn't take the operation down" pattern as every prior ETW consumer here.
- `tcp_connections`/`udp_connections` failing (the IP Helper call itself erroring, not a per-row issue — there is no per-row best-effort case for this mechanism, see Implementation) → `NetConnections` returns `ResponseBody::Error`, not a crash — same pattern as `ProcessList`'s `snapshot()` failure path. Not yet observed to actually fail in this environment (IP Helper table queries don't require elevation and succeeded in every test and manual run this generation).

## Alternatives rejected

See "Options considered."

## Limitations

Same workspace-scoping gap as ADR-007 (system-wide capture, client-side pid filtering only). IPv4 only. TCP connection lifecycle only — no UDP lifecycle (UDP has none), no send/receive volume, no bytes-transferred accounting (directive §21's "how much traffic" is only answered by "a connection existed for this long," not a byte count — a real, honest gap, not silently dropped). No inbound/Accept-side attribution (event 15) — outbound only. No AFD provider — Kernel-Network's PID+endpoint attribution was judged sufficient for this generation's scope (see Options considered); revisit if a concrete need for socket-level (not IP-level) detail shows up. The `logman`-visible leaked-session behavior (Verification) means repeated unelevated test/dev cycles in this same environment will keep hitting `AlreadyExist` instead of a clean `Access is denied` until an elevated session runs `logman stop Orbit*Trace -ets` — cosmetic (the boolean contract is unaffected) but worth knowing before reading too much into the exact error string in `orbit events`. **The default 1024-entry event bus (ADR-011) cannot hold real network-trace volume alongside the file trace's** — confirmed again this generation (see Verification), same open problem ADR-007 already flagged; still not fixed at the default, only worked around for this one verification run. GEN 14's benchmark lab or a real workspace-scoping pass (either ADR-007's deferred option) is the actual fix, not a bigger default number.
