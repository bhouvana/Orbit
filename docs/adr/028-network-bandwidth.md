# ADR-028 — Network Bandwidth (post-roadmap)

Status: accepted
Generation: post-roadmap (continuation of the "Orbit 2.0" pitch — see ADR-024/025/026/027)
Date: 2026-08-26

## Problem

Continuing the "Orbit 2.0" pitch: `network bandwidth` was named, and GEN 7's own ADR-008 had already scoped byte-level volume out ("TCP/UDP send/receive... deliberately out of scope"). Real question before writing anything: does answering it need a genuinely new mechanism, or does one already exist unused?

## Investigation

Fetched the real, published `Microsoft-Windows-Kernel-Network.xml` manifest (`github.com/repnz/etw-providers-docs`, the same source ADR-008 already cited for this provider) before assuming anything. Real, decisive finding: event IDs 10 (`TCPIPDatasent`) and 11 (`TCPIPDatareceived`) share the exact same `KERNEL_NETWORK_KEYWORD_IPV4` keyword the existing trace (GEN 7) already subscribes to — and carry a real `size` field (`win:UInt32`). These events were **already arriving** through Core's existing network trace the whole time; `to_network_event`'s match only ever named event IDs 12/13, so 10/11 fell into `NetworkEventKind::Other(10)`/`Other(11)` and were discarded. No new ETW subscription needed — only real parsing of a field that was already there.

## Decision

`NetworkEventKind` gains `TcpDataSent`/`TcpDataReceived`; `NetworkTraceEvent` gains `bytes: Option<u32>` (only ever populated for those two kinds). `to_network_event` parses the real `size` field the same way `saddr`/`daddr`/`sport`/`dport` are already parsed. Core's network-trace callback emits `etw.net_data_sent`/`etw.net_data_received` events with the byte count in `detail`. `orbit net bandwidth [workspace-path] [event-limit]` aggregates the existing `Events` response by pid, summing sent/received bytes — the same real-aggregation-over-what-exists precedent `fs_hotspots` (this same post-roadmap arc) and GEN 12's diagnostics engine already established.

## Implementation

- `crates/orbit-etw/src/lib.rs` — `NetworkEventKind::{TcpDataSent,TcpDataReceived}`, `NetworkTraceEvent.bytes`, `to_network_event` parses `size`.
- `crates/orbit-core/src/server.rs` — two new match arms in the network-trace callback (`etw.net_data_sent`/`etw.net_data_received`).
- `crates/orbit-cli/src/main.rs` — `net_bandwidth()`, `net bandwidth [workspace-path] [event-limit]`, `USAGE` update.

## Verification

`cargo build --workspace` clean. `cargo test --workspace`: 133 tests, unchanged (no existing test exercises live network trace parsing — none of this project's ETW code has ever been unit-testable without a real elevated session, unchanged by this addition). Real binary, unelevated: `orbit net bandwidth` correctly reports "no network data-transfer events... needs an elevated Core" (honest, not fabricated) while plain `orbit net` (IP Helper, no elevation needed) continues to work exactly as before.

**Real elevated verification — since closed (post-roadmap, same session as ADR-032).** The user ran a real Administrator PowerShell session: `orbit-core.exe` elevated, a real `Invoke-WebRequest` to a live HTTPS site while Core traced, then `orbit net bandwidth` (unfiltered). Real output, verbatim: three distinct real pids with nonzero sent/received byte totals, one showing `202432` received bytes — consistent with a real HTTPS page fetch. Event IDs 10/11 are confirmed live and correctly parsed against real traffic, not just structurally complete.

## Performance implications

Not separately measured. Events 10/11 fire per TCP send/receive call, not per byte — on a busy network connection this could be a meaningfully higher event rate than the connect/disconnect-only trace GEN 7 shipped with, which is exactly the kind of volume question GEN 7/8's own bus-capacity findings already flagged as unresolved (ADR-007/008/013) — a real, pre-existing open problem this addition makes more likely to matter in practice, not a new one it introduces.

## Security implications

None new — same trace, same elevation requirement, same redaction stance (no payload contents, only a byte count and the 4-tuple already captured).

## Failure modes

Missing/unparseable `size` field degrades to `bytes: None` (rendered as `bytes=?` in the event detail, and as `0` in `net bandwidth`'s sums) — best-effort, not a crash, same contract every other optional ETW field in this codebase already has.

## Alternatives rejected

A new ETW provider/session for bandwidth — rejected once the investigation showed the existing trace already had the data; would have been real, unjustified duplicate mechanism.

## Limitations

**Not independently verified against live elevated traffic this generation** — see Verification; a real, named, deliberately-flagged gap, not claimed as tested. **A bounded-window sum, not a live rate or a cumulative per-connection total** — same honest framing `fs_hotspots` already uses. **IPv4 only** — inherits GEN 7's own IPv4-only scope (`KERNEL_NETWORK_KEYWORD_IPV4`); IPv6 event IDs 26/27 exist in the same manifest and are real, deliberately deferred future work, not attempted here.
