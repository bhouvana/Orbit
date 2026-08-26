//! ETW consumption (`docs/windows-mechanisms.md` §1/§2, GEN 5/6): observe
//! process start/stop and file create/delete as they happen, not just at
//! snapshot time (GEN 3) or discovery time (GEN 2).
//!
//! Consumes classic NT-Kernel-Logger-family MOF providers through
//! `ferrisetw`, an established Rust ETW consumer crate. Hand-rolling
//! `StartTrace`/`OpenTrace`/`ProcessTrace` and TDH property parsing
//! correctly is a materially bigger undertaking than GEN 3's Toolhelp calls
//! (variable-length `EVENT_TRACE_PROPERTIES` buffers, callback marshaling,
//! TDH schema decoding) — exactly the case workflow step 7 carves out for a
//! well-established dependency over raw FFI.
//!
//! Requires `SeSystemProfilePrivilege` (administrator) — see
//! `docs/threat-model.md`. Starting a trace as a non-elevated user fails
//! with a clear `Err`; the caller (Orbit Core) must keep serving every other
//! request when that happens, not crash or refuse to start.
//!
//! The process trace uses the classic NT-Kernel-Logger-family "Process" MOF
//! provider (ADR-006); the file trace uses the modern manifest-based
//! `Microsoft-Windows-Kernel-File` provider (ADR-007) — the classic "FileIo"
//! MOF provider `windows-mechanisms.md` §2 originally named was tried first
//! and abandoned on real evidence (see the filesystem section below). Both
//! choices are documented, admin-gated mechanisms; which one ended up used
//! for which subsystem was decided at implementation time, not assumed from
//! the GEN 0 doc — exactly what that document's own closing line asks for.

use ferrisetw::native::EvntraceNativeError;
use ferrisetw::parser::Parser;
use ferrisetw::provider::{kernel_providers, Provider};
use ferrisetw::schema_locator::SchemaLocator;
use ferrisetw::trace::{stop_trace_by_name, KernelTrace, TraceError, UserTrace};
use ferrisetw::EventRecord;

// Post-roadmap real finding: a force-killed Core (`taskkill /F`, or any other
// termination that skips `Drop`) leaves its named ETW session registered —
// `ControlTraceW(EVENT_TRACE_CONTROL_STOP)` never runs, so the kernel keeps
// the session alive under Orbit's fixed name until something explicitly
// stops it or the machine reboots. The next Core start then fails all three
// traces with `TraceError::EtwNativeError(EvntraceNativeError::AlreadyExist)`
// — confirmed for real, elevated, on this dev machine (`logman query -ets`
// showed `OrbitProcessTrace`/`OrbitFileTrace`/`OrbitNetworkTrace` still
// `Running` after a hard kill; `logman stop <name> -ets` then a fresh start
// brought all three back to `active`). The old code surfaced this as a flat
// `Err(String)`, which `orbit-core` and the CLI both then guessed was "not
// running elevated" — factually wrong for this cause, and no path existed to
// recover without a human running `logman` by hand. `stop_trace_by_name`
// (public in `ferrisetw::trace`, explicitly documented for exactly this
// case — "close a trace you did not start yourself") retries the fix
// automatically: on `AlreadyExist`, stop the stale session by its known
// fixed name and retry starting once. If the retry still fails (a real
// permission problem, a genuinely different error), that second error is
// what gets returned — no infinite loop, no silent swallowing.
fn is_already_exist(err: &TraceError) -> bool {
    matches!(
        err,
        TraceError::EtwNativeError(EvntraceNativeError::AlreadyExist)
    )
}
use std::net::{IpAddr, Ipv4Addr};
use std::time::SystemTime;

// --- Process lifecycle (GEN 5) ---
//
// Classic "Process" kernel MOF provider — GUID
// `3d6fa8d0-fe05-11d0-9dda-00c04fd7ba7c`, enabled via
// `EVENT_TRACE_FLAG_PROCESS`. Sources:
// [Process class](https://learn.microsoft.com/en-us/windows/win32/etw/process),
// [Process_TypeGroup1 class](https://learn.microsoft.com/en-us/windows/win32/etw/process-typegroup1).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessEventKind {
    /// Opcode 1 — a new process was created while the trace was running.
    Started,
    /// Opcode 2 — a process exited while the trace was running.
    Exited,
    /// Opcode 3 (`DCStart`) — a process that already existed when the trace
    /// started (kernel-session enumeration, not a live creation). Expect a
    /// burst of these right after `run_process_trace` returns, one per
    /// process already running — see ADR-006 for how that interacts with
    /// the event bus's bounded capacity (ADR-011).
    AlreadyRunning,
}

#[derive(Debug, Clone)]
pub struct ProcessTraceEvent {
    pub kind: ProcessEventKind,
    pub pid: u32,
    pub ppid: u32,
    /// Path to the executable, when the schema parses cleanly. Deliberately
    /// no `command_line` field here even though the MOF schema offers one
    /// (`CommandLine`, `WmiDataId(9)`) — a command line can contain literal
    /// secrets (`--api-key=...`), which is exactly what
    /// `docs/threat-model.md`'s "Core ↔ Windows" section already flags
    /// ("default to *not* capturing... unless a workspace explicitly opts
    /// in"). Not capturing it at all is the simplest way to honor that for
    /// GEN 5; a redaction pass is only worth building once something
    /// actually needs the field (diagnostics, GEN 12).
    pub image_file_name: Option<String>,
    pub timestamp: SystemTime,
}

/// A running process trace. Dropping it stops the trace (`ferrisetw`'s own
/// behavior); `stop()` does the same but surfaces a `Result` instead of
/// discarding one.
pub struct ProcessTrace(KernelTrace);

impl ProcessTrace {
    pub fn stop(self) -> Result<(), String> {
        self.0.stop().map_err(|e| format!("{e:?}"))
    }
}

/// Start consuming the classic Process kernel provider; `on_event` is called
/// for every Start/End/DCStart record, on `ferrisetw`'s own background
/// thread (`start_and_process` does not block the calling thread — it spawns
/// internally and hands back a live handle).
///
/// Fails immediately, before any events flow, if the session can't be
/// created — most commonly `ERROR_ACCESS_DENIED` when the caller isn't an
/// administrator.
pub fn run_process_trace(
    on_event: impl FnMut(ProcessTraceEvent) + Send + Sync + 'static,
) -> Result<ProcessTrace, String> {
    // `Arc<Mutex<_>>`, not a plain `move` closure, so the callback can be
    // rebuilt (cloning the `Arc`) for a retry without needing `on_event`
    // itself to be `Clone` — see the `is_already_exist` comment above.
    let on_event = std::sync::Arc::new(std::sync::Mutex::new(on_event));
    let build = || {
        let on_event = std::sync::Arc::clone(&on_event);
        let callback = move |record: &EventRecord, schema_locator: &SchemaLocator| {
            if let Some(event) = to_process_event(record, schema_locator) {
                (on_event.lock().unwrap())(event);
            }
        };
        let provider = Provider::kernel(&kernel_providers::PROCESS_PROVIDER)
            .add_callback(callback)
            .build();
        KernelTrace::new()
            .named("OrbitProcessTrace".to_string())
            .enable(provider)
            .start_and_process()
    };

    let trace = match build() {
        Ok(trace) => trace,
        Err(e) if is_already_exist(&e) => {
            let _ = stop_trace_by_name("OrbitProcessTrace");
            build().map_err(|e| format!("{e:?}"))?
        }
        Err(e) => return Err(format!("{e:?}")),
    };

    Ok(ProcessTrace(trace))
}

fn to_process_event(
    record: &EventRecord,
    schema_locator: &SchemaLocator,
) -> Option<ProcessTraceEvent> {
    let kind = match record.opcode() {
        1 => ProcessEventKind::Started,
        2 => ProcessEventKind::Exited,
        3 => ProcessEventKind::AlreadyRunning,
        // 4 (DCEnd) marks the end of the enumeration burst, not a process
        // fact; 39 (Defunct) and anything else aren't documented well
        // enough to act on. Skipped, not an error.
        _ => return None,
    };
    let schema = schema_locator.event_schema(record).ok()?;
    let parser = Parser::create(record, &schema);

    // The event *header*'s process id can be the parent's, not the subject
    // process's, for Start events — Microsoft's own docs for the Process
    // class say so explicitly ("Process and thread start events may be
    // logged in the context of the parent process... This is why these
    // events contain the process and thread identifiers in the event data
    // in addition to those in the event header"). The schema-parsed
    // `ProcessId` field is the one that actually identifies the subject.
    let pid = parser.try_parse::<u32>("ProcessId").ok()?;
    let ppid = parser.try_parse::<u32>("ParentId").unwrap_or(0);
    let image_file_name = parser.try_parse::<String>("ImageFileName").ok();

    Some(ProcessTraceEvent {
        kind,
        pid,
        ppid,
        image_file_name,
        timestamp: SystemTime::now(),
    })
}

// --- Filesystem activity (GEN 6) ---
//
// Modern manifest-based "Microsoft-Windows-Kernel-File" provider — GUID
// `edd08927-9cc4-4e65-b970-c2560fb5c289` (verified against the published
// manifest at
// https://github.com/repnz/etw-providers-docs/blob/master/Manifests-Win10-18990/Microsoft-Windows-Kernel-File.xml).
// Filtered by keyword (`ProviderBuilder::any`, `MatchAnyKeyword`) to just
// `KERNEL_FILE_KEYWORD_CREATE` (`0x80`) and `KERNEL_FILE_KEYWORD_DELETE_PATH`
// (`0x400`) — the kernel itself only generates events tagged with one of
// these, instead of every FileIo-class event flowing through and getting
// discarded client-side. Event ID 12 (`Create`) carries the path in its
// `FileName` field; event ID 26 (`DeletePath`) carries it in `FilePath`
// (a *different* field name — not a typo).
//
// This mechanism (not the original plan) and this exact keyword scoping
// (not the mechanism's first working cut either) are both the product of
// real elevated measurement, not documentation alone:
//
// 1. The classic MOF "FileIo" provider (GUID
//    `90cbdc39-4a3e-11d1-84f4-0000f80464e3`, `windows-mechanisms.md` §2's
//    original pick, mirroring GEN 5's classic Process provider choice) was
//    tried first. `DISK_FILE_IO_PROVIDER` alone: zero events of any kind —
//    not even to a raw-opcode diagnostic catch-all — across a full `cargo
//    build` and an isolated `Out-File`/`Remove-Item`, with `dropped: 0`
//    proving it wasn't an eviction problem; nothing arrived at all. Adding
//    `FILE_IO_PROVIDER` to test the flag combination instead revealed
//    `FileIo_OpEnd` firing for every file I/O completion system-wide:
//    29,282 events for that one file, 28,258 dropped, pure noise.
// 2. Switched to this modern provider (`UserTrace` + GUID, not
//    `KernelTrace` + flags). First cut enabled the whole provider
//    unfiltered: real `Create`/delete events appeared with correct
//    filenames and PIDs — the mechanism itself works — but so did enormous
//    volume of unrelated per-handle lifecycle noise (Cleanup, Close,
//    QueryInfo, ...) from ordinary desktop activity (a single PowerShell
//    session loading its own module manifests generated tens of thousands
//    of events), which is what led to the keyword filter above.
//
// Full story in ADR-007.
//
// Neither template includes `ProcessId` — `Create`'s has `IssuingThreadId`,
// not a process id — so `record.process_id()` (the event header PID) is
// used, same reasoning as the classic-provider attempt: file operations are
// logged synchronously in the calling thread's own context.
//
// ponytail: even keyword-scoped to just Create+DeletePath, this is
// system-wide — every process's file creates, not just a workspace's. A
// real elevated measurement showed ~10,800 events in a few seconds from
// ordinary background Windows activity (NGEN native-image compilation,
// catalog verification) alone, unrelated to anything a developer workspace
// would care about — 90%+ of them evicted against the default 1024-entry
// bus. `ferrisetw`'s own `EventFilter::ByPids` exists for PID-scoping but
// is documented (in the crate's own test suite) as having known
// limitations; doing this properly means joining against GEN 3's process
// graph (which processes belong to which workspace) — real scope beyond
// GEN 6's smallest useful slice. Measured CPU overhead was low regardless
// (~0.7% of Core's own process time across both traces during that same
// burst) — the constraint is bus capacity/attribution scope, not raw
// mechanism cost. See ADR-007.

/// `KERNEL_FILE_KEYWORD_CREATE | KERNEL_FILE_KEYWORD_DELETE_PATH`.
const FILE_TRACE_KEYWORDS: u64 = 0x80 | 0x400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileEventKind {
    /// Event ID 12 — a file was created or opened.
    Created,
    /// Event ID 26 — a file was deleted (or marked for deletion).
    Deleted,
    /// Any other Kernel-File event ID that slips past the keyword filter,
    /// carrying the raw value — kept as a safety net after the two rounds
    /// of course correction above, not expected to fire often now.
    Other(u16),
}

#[derive(Debug, Clone)]
pub struct FileTraceEvent {
    pub kind: FileEventKind,
    pub pid: u32,
    /// Full path, when the schema parses cleanly. `Created` reads it from
    /// the `FileName` field; `Deleted` from `FilePath` — genuinely
    /// different field names on genuinely different event templates, not a
    /// typo (see the module comment above).
    pub file_name: Option<String>,
    pub timestamp: SystemTime,
}

/// A running file-activity trace. Same `Drop`/`stop()` contract as
/// `ProcessTrace`.
pub struct FileTrace(UserTrace);

impl FileTrace {
    pub fn stop(self) -> Result<(), String> {
        self.0.stop().map_err(|e| format!("{e:?}"))
    }
}

/// The `Microsoft-Windows-Kernel-File` provider GUID, as a plain integer
/// literal grouped to match the GUID's own `8-4-4-4-12` hex-digit fields —
/// same literal style `ferrisetw`'s own test suite uses for
/// `Microsoft-Windows-Kernel-Process` (`tests/file_trace.rs`, an
/// unfortunately-named file about ETL log files, not filesystem activity).
const KERNEL_FILE_PROVIDER_GUID: u128 = 0xedd08927_9cc4_4e65_b970_c2560fb5c289;

/// Start consuming file activity; same non-blocking, fails-fast-if-not-
/// elevated contract as `run_process_trace`. A `UserTrace` (not
/// `KernelTrace` — see the module comment above), so it doesn't compete
/// with the process trace's kernel-logger-family session at all.
pub fn run_file_trace(
    on_event: impl FnMut(FileTraceEvent) + Send + Sync + 'static,
) -> Result<FileTrace, String> {
    let on_event = std::sync::Arc::new(std::sync::Mutex::new(on_event));
    let build = || {
        let on_event = std::sync::Arc::clone(&on_event);
        let callback = move |record: &EventRecord, schema_locator: &SchemaLocator| {
            if let Some(event) = to_file_event(record, schema_locator) {
                (on_event.lock().unwrap())(event);
            }
        };
        let provider = Provider::by_guid(KERNEL_FILE_PROVIDER_GUID)
            .any(FILE_TRACE_KEYWORDS)
            .add_callback(callback)
            .build();
        UserTrace::new()
            .named("OrbitFileTrace".to_string())
            .enable(provider)
            .start_and_process()
    };

    let trace = match build() {
        Ok(trace) => trace,
        Err(e) if is_already_exist(&e) => {
            let _ = stop_trace_by_name("OrbitFileTrace");
            build().map_err(|e| format!("{e:?}"))?
        }
        Err(e) => return Err(format!("{e:?}")),
    };

    Ok(FileTrace(trace))
}

fn to_file_event(record: &EventRecord, schema_locator: &SchemaLocator) -> Option<FileTraceEvent> {
    let (kind, field) = match record.event_id() {
        12 => (FileEventKind::Created, "FileName"),
        26 => (FileEventKind::Deleted, "FilePath"),
        other => (FileEventKind::Other(other), "FileName"),
    };
    let schema = schema_locator.event_schema(record).ok()?;
    let parser = Parser::create(record, &schema);
    let file_name = parser.try_parse::<String>(field).ok();

    Some(FileTraceEvent {
        kind,
        pid: record.process_id(),
        file_name,
        timestamp: SystemTime::now(),
    })
}

// --- Network activity (GEN 7) ---
//
// Modern manifest-based "Microsoft-Windows-Kernel-Network" provider — GUID
// `7dd42a49-5329-4832-8dfd-43d979153a88` (verified against the published
// manifest at
// https://github.com/repnz/etw-providers-docs/blob/master/Manifests-Win10-18990/Microsoft-Windows-Kernel-Network.xml).
// `docs/windows-mechanisms.md` §3 named "TCPIP"/"AFD" ETW providers at GEN
// 0; at implementation time this is the one actually used — same kind of
// implementation-time refinement ADR-006/007 made for process/file, and
// this time it also matches `ferrisetw`'s own tested path: its
// `examples/multiple_providers.rs` consumes this exact GUID via `UserTrace`
// + `Provider::by_guid`, not the classic MOF `TcpIp` provider
// (`kernel_providers::TCP_IP_PROVIDER` exists in the crate but has no
// example exercising it) — the same "prefer the mechanism the crate's own
// working example uses" reasoning ADR-007 already applied.
//
// Filtered by keyword (`ProviderBuilder::any`) to just
// `KERNEL_NETWORK_KEYWORD_IPV4` (`0x10`). Event ID 12 (`Connectionattempted`)
// and 13 (`Disconnectissued`) are the connection-*lifecycle* events — the
// network analog of ADR-007's Create/Delete. IPv6, UDP, and TCP/UDP
// send/receive (per-datagram volume, not lifecycle — the analog of
// ADR-007's deferred Read/Write) are deliberately out of scope; see
// PLAN-GEN7.md.
//
// `daddr`/`saddr`/`dport`/`sport` are documented (via the classic
// `TcpIp_TypeGroup1` MOF class this manifest was generated from —
// https://learn.microsoft.com/en-us/windows/win32/etw/tcpip-typegroup1 —
// `Extension("IPAddrV4")`/`Extension("Port")`) as carrying raw network-byte-
// order values, not TDH-formatted ones — parsed accordingly below
// (`parse_ipv4`/`parse_port`). This is implemented against documented field
// semantics, not yet checked against a live capture (no elevated session in
// this environment) — flagged here, not asserted as verified; the pending
// elevated round (PLAN-GEN7.md) either confirms it or corrects it, the same
// discipline ADR-006/007 already established for other surprises (e.g.
// `SetDelete` vs. `DeletePath`).

/// `KERNEL_NETWORK_KEYWORD_IPV4`.
const NETWORK_TRACE_KEYWORDS: u64 = 0x10;

/// The `Microsoft-Windows-Kernel-Network` provider GUID.
const KERNEL_NETWORK_PROVIDER_GUID: u128 = 0x7dd42a49_5329_4832_8dfd_43d979153a88;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkEventKind {
    /// Event ID 12 — an outbound TCP connection was attempted.
    TcpConnectAttempted,
    /// Event ID 13 — a TCP disconnect was issued.
    TcpDisconnectIssued,
    /// Event ID 10 — real, previously-discarded finding (post-roadmap):
    /// this event was already arriving through the existing
    /// `KERNEL_NETWORK_KEYWORD_IPV4` subscription the whole time (event
    /// IDs 10/11 share that same keyword per the published manifest —
    /// verified against `github.com/repnz/etw-providers-docs`'s
    /// `Microsoft-Windows-Kernel-Network.xml` before writing this, not
    /// assumed) — just parsed into `Other(10)` and thrown away. No new
    /// trace subscription needed, only real parsing of a field that was
    /// already there.
    TcpDataSent,
    /// Event ID 11 — same real finding as `TcpDataSent`, the receive side.
    TcpDataReceived,
    /// Any other Kernel-Network event ID that slips past the keyword
    /// filter — same diagnostic-safety-net role as `FileEventKind::Other`.
    Other(u16),
}

#[derive(Debug, Clone)]
pub struct NetworkTraceEvent {
    pub kind: NetworkEventKind,
    pub pid: u32,
    pub local_addr: Option<IpAddr>,
    pub local_port: Option<u16>,
    pub remote_addr: Option<IpAddr>,
    pub remote_port: Option<u16>,
    /// Bytes transferred — only ever `Some` for `TcpDataSent`/
    /// `TcpDataReceived` (the manifest's `size` field, `win:UInt32`,
    /// verified against the same published manifest cited on
    /// `NetworkEventKind::TcpDataSent`, not assumed). `None` for every
    /// other event kind, which has no such field at all.
    pub bytes: Option<u32>,
    pub timestamp: SystemTime,
}

/// A running network-activity trace. Same `Drop`/`stop()` contract as
/// `ProcessTrace`/`FileTrace`.
pub struct NetworkTrace(UserTrace);

impl NetworkTrace {
    pub fn stop(self) -> Result<(), String> {
        self.0.stop().map_err(|e| format!("{e:?}"))
    }
}

/// Start consuming TCP connection-lifecycle events; same non-blocking,
/// fails-fast-if-not-elevated contract as `run_process_trace`/`run_file_trace`.
/// A third, independent `UserTrace` — can fail without affecting the other
/// two traces, same reasoning as ADR-007's file trace being independent of
/// the process trace.
pub fn run_network_trace(
    on_event: impl FnMut(NetworkTraceEvent) + Send + Sync + 'static,
) -> Result<NetworkTrace, String> {
    let on_event = std::sync::Arc::new(std::sync::Mutex::new(on_event));
    let build = || {
        let on_event = std::sync::Arc::clone(&on_event);
        let callback = move |record: &EventRecord, schema_locator: &SchemaLocator| {
            if let Some(event) = to_network_event(record, schema_locator) {
                (on_event.lock().unwrap())(event);
            }
        };
        let provider = Provider::by_guid(KERNEL_NETWORK_PROVIDER_GUID)
            .any(NETWORK_TRACE_KEYWORDS)
            .add_callback(callback)
            .build();
        UserTrace::new()
            .named("OrbitNetworkTrace".to_string())
            .enable(provider)
            .start_and_process()
    };

    let trace = match build() {
        Ok(trace) => trace,
        Err(e) if is_already_exist(&e) => {
            let _ = stop_trace_by_name("OrbitNetworkTrace");
            build().map_err(|e| format!("{e:?}"))?
        }
        Err(e) => return Err(format!("{e:?}")),
    };

    Ok(NetworkTrace(trace))
}

fn to_network_event(
    record: &EventRecord,
    schema_locator: &SchemaLocator,
) -> Option<NetworkTraceEvent> {
    let kind = match record.event_id() {
        12 => NetworkEventKind::TcpConnectAttempted,
        13 => NetworkEventKind::TcpDisconnectIssued,
        10 => NetworkEventKind::TcpDataSent,
        11 => NetworkEventKind::TcpDataReceived,
        other => NetworkEventKind::Other(other),
    };
    let schema = schema_locator.event_schema(record).ok()?;
    let parser = Parser::create(record, &schema);

    let pid = parser.try_parse::<u32>("PID").ok()?;
    let local_addr = parse_ipv4(&parser, "saddr");
    let remote_addr = parse_ipv4(&parser, "daddr");
    let local_port = parse_port(&parser, "sport");
    let remote_port = parse_port(&parser, "dport");
    let bytes = matches!(
        kind,
        NetworkEventKind::TcpDataSent | NetworkEventKind::TcpDataReceived
    )
    .then(|| parser.try_parse::<u32>("size").ok())
    .flatten();

    Some(NetworkTraceEvent {
        kind,
        pid,
        local_addr,
        local_port,
        remote_addr,
        remote_port,
        bytes,
        timestamp: SystemTime::now(),
    })
}

/// TDH only formats a field as `IpAddr` when the schema declares an IPv4/v6
/// `outType`; if the manifest omits it (plausible — see module comment),
/// `try_parse::<IpAddr>` fails and this falls back to reading the field as a
/// raw `u32` and reconstructing the original wire-order octets through a
/// same-endianness round trip (`to_ne_bytes` after `from_ne_bytes` is an
/// identity on any single host, unlike `to_be_bytes`, so it recovers the
/// original 4 bytes regardless of the host's endianness) — never a value
/// worth crashing over either way, hence the `Option`, same as every other
/// best-effort field in this module.
fn parse_ipv4(parser: &Parser, field: &str) -> Option<IpAddr> {
    if let Ok(addr) = parser.try_parse::<IpAddr>(field) {
        return Some(addr);
    }
    let raw = parser.try_parse::<u32>(field).ok()?;
    Some(IpAddr::V4(Ipv4Addr::from(raw.to_ne_bytes())))
}

/// Ports in this schema are carried in raw network byte order (the classic
/// `Extension("Port")` MOF qualifier this manifest descends from);
/// `try_parse::<u16>` does a raw native-endian reinterpretation with no TDH
/// formatting applied, so the byte swap here is explicit — see module
/// comment for why this is a documented-but-unverified assumption.
fn parse_port(parser: &Parser, field: &str) -> Option<u16> {
    parser.try_parse::<u16>(field).ok().map(u16::swap_bytes)
}
