//! ETW consumption (`docs/windows-mechanisms.md` §1, GEN 5): observe process
//! start/stop as it happens, not just at snapshot time (GEN 3).
//!
//! Consumes the classic "Process" kernel MOF provider — GUID
//! `3d6fa8d0-fe05-11d0-9dda-00c04fd7ba7c`, enabled via
//! `EVENT_TRACE_FLAG_PROCESS` — through `ferrisetw`, an established Rust ETW
//! consumer crate. Hand-rolling `StartTrace`/`OpenTrace`/`ProcessTrace` and
//! TDH property parsing correctly is a materially bigger undertaking than
//! GEN 3's Toolhelp calls (variable-length `EVENT_TRACE_PROPERTIES` buffers,
//! callback marshaling, TDH schema decoding) — exactly the case workflow
//! step 7 carves out for a well-established dependency over raw FFI.
//! Sources: [Process class](https://learn.microsoft.com/en-us/windows/win32/etw/process),
//! [Process_TypeGroup1 class](https://learn.microsoft.com/en-us/windows/win32/etw/process-typegroup1).
//!
//! ponytail: this is the classic NT-Kernel-Logger-family "Process" MOF
//! provider, not the modern manifest-based `Microsoft-Windows-Kernel-Process`
//! GUID `windows-mechanisms.md` §1 named at GEN 0 — both are legitimate,
//! documented, admin-gated mechanisms for the same capability. See ADR-006,
//! which updates §1 with this implementation-time refinement (exactly what
//! that document's own closing line asks for: verify at implementation
//! time, not against the GEN 0 doc).
//!
//! Requires `SeSystemProfilePrivilege` (administrator) — see
//! `docs/threat-model.md`. Starting the trace as a non-elevated user fails
//! with a clear `Err`; the caller (Orbit Core) must keep serving every other
//! request when that happens, not crash or refuse to start.

use ferrisetw::parser::Parser;
use ferrisetw::provider::{kernel_providers, Provider};
use ferrisetw::schema_locator::SchemaLocator;
use ferrisetw::trace::KernelTrace;
use ferrisetw::EventRecord;
use std::time::SystemTime;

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
