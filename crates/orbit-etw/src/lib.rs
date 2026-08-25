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
//! ponytail: both traces use the classic NT-Kernel-Logger-family MOF
//! providers, not the modern manifest-based GUIDs `windows-mechanisms.md`
//! §1/§2 named at GEN 0 — both are legitimate, documented, admin-gated
//! mechanisms for the same capability. See ADR-006/ADR-007, which update §1
//! and §2 with this implementation-time refinement (exactly what those
//! documents' own closing lines ask for: verify at implementation time, not
//! against the GEN 0 doc).

use ferrisetw::parser::Parser;
use ferrisetw::provider::{kernel_providers, Provider};
use ferrisetw::schema_locator::SchemaLocator;
use ferrisetw::trace::KernelTrace;
use ferrisetw::EventRecord;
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
pub fn run_process_trace(mut on_event: impl FnMut(ProcessTraceEvent) + Send + Sync + 'static) -> Result<ProcessTrace, String> {
    let callback = move |record: &EventRecord, schema_locator: &SchemaLocator| {
        if let Some(event) = to_process_event(record, schema_locator) {
            on_event(event);
        }
    };

    let provider = Provider::kernel(&kernel_providers::PROCESS_PROVIDER).add_callback(callback).build();

    let trace = KernelTrace::new()
        .named("OrbitProcessTrace".to_string())
        .enable(provider)
        .start_and_process()
        .map_err(|e| format!("{e:?}"))?;

    Ok(ProcessTrace(trace))
}

fn to_process_event(record: &EventRecord, schema_locator: &SchemaLocator) -> Option<ProcessTraceEvent> {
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

    Some(ProcessTraceEvent { kind, pid, ppid, image_file_name, timestamp: SystemTime::now() })
}

// --- Filesystem activity (GEN 6) ---
//
// Classic "FileIo" kernel MOF provider — GUID
// `90cbdc39-4a3e-11d1-84f4-0000f80464e3`, documented at
// [FileIo class](https://learn.microsoft.com/en-us/windows/win32/etw/fileio)/
// [FileIo_Name class](https://learn.microsoft.com/en-us/windows/win32/etw/fileio-name).
// The intended scope is the `FileIo_Name` event group (opcodes 32/35 —
// Create/Delete): its schema is just `FileObject` + `FileName`, enough to
// answer "what file was created/deleted by what process" — GEN 6's
// "attribute filesystem activity to processes/workspaces" milestone —
// without the Read/Write volume (`FileIo_ReadWrite`), whose events only
// carry a `FileObject` key, not a filename (would need a
// `FileObject → FileName` join table this generation doesn't build; see
// ADR-007 Limitations).
//
// ponytail (temporary, first-measurement-pass instrumentation):
// `FileEventKind::Other(opcode)` surfaces *any* `FileIo`-class opcode this
// module doesn't yet interpret, instead of silently discarding it. Two real
// elevated measurements shaped this: `DISK_FILE_IO_PROVIDER` alone first
// showed zero live events across a real `cargo build`; adding
// `FILE_IO_PROVIDER` (`EVENT_TRACE_FLAG_FILE_IO`) to check whether that flag
// was the missing piece instead revealed `FileIo_OpEnd` (opcode 76) firing
// for every file I/O completion *system-wide*, 29,282 events for one
// `Out-File`/`Remove-Item` pair, 28,258 dropped before they could be read —
// pulled back out for exactly that reason (see `run_file_trace` and
// ADR-007). `Other` stays so the next measurement round shows what's
// actually arriving under `DISK_FILE_IO_PROVIDER` alone, cleanly this time.
//
// `FileIo_Name` has no `ProcessId` field at all — unlike the Process class,
// which explicitly documents its header PID as unreliable for Start events,
// nothing here says the opposite for FileIo, and file operations happen
// synchronously in the calling thread's own context (no cross-process
// logging quirk like process creation has). `record.process_id()` (the
// standard ETW event-header PID) is used on that basis.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileEventKind {
    /// Opcode 32 — a file was created or opened.
    Created,
    /// Opcode 35 — a file was deleted.
    Deleted,
    /// Any other `FileIo`-class opcode, carrying the raw value — see the
    /// ponytail note above this enum. Includes opcode 36 (`FileRundown`,
    /// which the docs say fires at the *end* of a trace session, not the
    /// start — an earlier version of this comment wrongly said otherwise).
    Other(u8),
}

#[derive(Debug, Clone)]
pub struct FileTraceEvent {
    pub kind: FileEventKind,
    pub pid: u32,
    /// Full path, not including the drive letter (that's what the schema
    /// gives — see `FileIo_Name.FileName` in the source comment above).
    /// `None` for opcodes whose schema doesn't have a `FileName` field
    /// (e.g. `FileIo_ReadWrite`, reachable via `FileEventKind::Other` while
    /// `FILE_IO_PROVIDER` is enabled for this diagnostic pass).
    pub file_name: Option<String>,
    pub timestamp: SystemTime,
}

/// A running file-activity trace. Same `Drop`/`stop()` contract as
/// `ProcessTrace`.
pub struct FileTrace(KernelTrace);

impl FileTrace {
    pub fn stop(self) -> Result<(), String> {
        self.0.stop().map_err(|e| format!("{e:?}"))
    }
}

/// Start consuming file activity; same non-blocking, fails-fast-if-not-
/// elevated contract as `run_process_trace`. A separate `KernelTrace`
/// session from the process trace (Windows supports multiple concurrently
/// active system-flag sessions with distinct names since Windows 8), so
/// each can fail or be stopped independently.
pub fn run_file_trace(mut on_event: impl FnMut(FileTraceEvent) + Send + Sync + 'static) -> Result<FileTrace, String> {
    let callback = move |record: &EventRecord, schema_locator: &SchemaLocator| {
        if let Some(event) = to_file_event(record, schema_locator) {
            on_event(event);
        }
    };

    // DISK_FILE_IO_PROVIDER only. FILE_IO_PROVIDER (EVENT_TRACE_FLAG_FILE_IO)
    // was tried in an earlier round of this generation's measurement and
    // pulled back out: it fires `FileIo_OpEnd` (opcode 76) for *every* file
    // I/O completion system-wide, not just this process's — a real elevated
    // run measured 29,282 events for one `Out-File`/`Remove-Item` pair,
    // 28,258 of them dropped before they could be read, all noise. See
    // ADR-007 for the full story.
    let provider = Provider::kernel(&kernel_providers::DISK_FILE_IO_PROVIDER).add_callback(callback).build();

    let trace = KernelTrace::new()
        .named("OrbitFileTrace".to_string())
        .enable(provider)
        .start_and_process()
        .map_err(|e| format!("{e:?}"))?;

    Ok(FileTrace(trace))
}

fn to_file_event(record: &EventRecord, schema_locator: &SchemaLocator) -> Option<FileTraceEvent> {
    let kind = match record.opcode() {
        32 => FileEventKind::Created,
        35 => FileEventKind::Deleted,
        other => FileEventKind::Other(other),
    };
    let schema = schema_locator.event_schema(record).ok()?;
    let parser = Parser::create(record, &schema);
    let file_name = parser.try_parse::<String>("FileName").ok();

    Some(FileTraceEvent { kind, pid: record.process_id(), file_name, timestamp: SystemTime::now() })
}
