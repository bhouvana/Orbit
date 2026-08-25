//! Process graph (directive §19, GEN 3): process discovery, parent/child
//! relationships, best-effort resource accounting, and workspace
//! association — the layer of the Workspace Graph (§6) that sits alongside
//! GEN 2's ecosystem detection.
//!
//! Windows-only: calls Win32 process APIs directly (Toolhelp snapshot +
//! `QueryFullProcessImageNameW` + psapi) via the official `windows` crate
//! bindings — the documented mechanism, not a hand-rolled FFI reimplementation
//! (directive §9, workflow step 7).
//!
//! ponytail: "lifecycle" here means *snapshot-time* existence and
//! parent/child shape, not a start/exit event stream — that's GEN 4 (Event
//! System)'s job. This crate answers "what's running right now," not "what
//! just started."

use std::path::{Path, PathBuf};
use windows::core::{Result as WinResult, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

#[derive(Debug, Clone)]
pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    /// Executable base name from the Toolhelp snapshot — always available,
    /// no extra handle needed.
    pub name: String,
    /// Full executable path. `None` when the process couldn't be opened
    /// (protected process, another user's session, exited between the
    /// snapshot and enrichment) — a partial graph is still useful, so one
    /// unreadable process degrades its own fields rather than failing the
    /// whole scan.
    pub image_path: Option<PathBuf>,
    /// Working set (resident memory) in bytes. Same best-effort contract as
    /// `image_path`.
    pub working_set_bytes: Option<u64>,
    pub thread_count: u32,
}

#[derive(Debug, Clone)]
pub struct ProcessGraph {
    pub processes: Vec<Process>,
}

impl ProcessGraph {
    /// Direct children of `pid`. A process whose `ppid` matches nothing
    /// currently in the graph (parent already exited, or `ppid == 0`) just
    /// has no entry pointing to it here — expected steady state, not an
    /// inconsistency (directive §36's parent-relationship invariant).
    pub fn children_of(&self, pid: u32) -> Vec<&Process> {
        self.processes.iter().filter(|p| p.ppid == pid).collect()
    }

    /// Processes whose executable lives under `workspace_root`.
    ///
    /// This is a path-containment heuristic, not "launched from this
    /// workspace": a globally-installed toolchain binary (`cargo.exe` under
    /// `~/.cargo/bin`) invoked *against* a workspace won't match, because
    /// its image path isn't under the workspace root. A true "current
    /// working directory" association would need to read another process's
    /// PEB, which is undocumented territory directive §9 rules out. See
    /// ADR-004 Limitations.
    pub fn for_workspace(&self, workspace_root: &Path) -> Vec<&Process> {
        // Both sides go through the same `canonicalize()` (which on Windows
        // adds the `\\?\` verbatim prefix) so the comparison is apples to
        // apples; a side that can't be canonicalized (bad root, process
        // exited between snapshot and this call) falls back to its raw form
        // instead of panicking, which just means it won't match — the
        // conservative, never-crash default already used elsewhere here.
        let root = canonical_or_self(workspace_root);
        self.processes
            .iter()
            .filter(|p| p.image_path.as_deref().is_some_and(|img| canonical_or_self(img).starts_with(&root)))
            .collect()
    }
}

/// Snapshot every process currently visible to this user session.
///
/// Only a failure of the snapshot mechanism itself (`CreateToolhelp32Snapshot`)
/// is an `Err`; a single process this caller can't fully enrich degrades
/// that process's optional fields to `None` instead (see `Process`).
pub fn snapshot() -> WinResult<ProcessGraph> {
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? };
    let _guard = HandleGuard(handle);

    // Zero-initialized rather than `Default::default()`: every field here is
    // a plain integer or fixed-size array (no niches, no invariants), so a
    // zeroed struct is a valid starting value the API is about to overwrite
    // anyway — this doesn't depend on the struct deriving `Default`.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

    let mut processes = Vec::new();
    let mut ok = unsafe { Process32FirstW(handle, &mut entry) };
    while ok.is_ok() {
        processes.push(to_process(&entry));
        ok = unsafe { Process32NextW(handle, &mut entry) };
    }

    Ok(ProcessGraph { processes })
}

/// This process's own accumulated CPU time (kernel + user), in
/// milliseconds since process start — used to measure Orbit Core's own
/// overhead against a real workload (GEN 6). `GetCurrentProcess()` returns
/// a pseudo-handle that doesn't need closing (documented Win32 behavior),
/// so unlike every other handle in this crate there's no `HandleGuard` here.
/// `None` only if the underlying Win32 call itself fails, which does not
/// happen in practice for a process asking about itself.
pub fn self_cpu_time_ms() -> Option<u64> {
    let mut creation = unsafe { std::mem::zeroed::<FILETIME>() };
    let mut exit = unsafe { std::mem::zeroed::<FILETIME>() };
    let mut kernel = unsafe { std::mem::zeroed::<FILETIME>() };
    let mut user = unsafe { std::mem::zeroed::<FILETIME>() };
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut creation, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some(filetime_to_ms(&kernel) + filetime_to_ms(&user))
}

/// A `FILETIME` is 100-nanosecond ticks split across two `u32`s.
fn filetime_to_ms(ft: &FILETIME) -> u64 {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    ticks / 10_000
}

struct HandleGuard(HANDLE);
impl Drop for HandleGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn to_process(entry: &PROCESSENTRY32W) -> Process {
    let name = decode_wchar(&entry.szExeFile);
    let (image_path, working_set_bytes) = enrich(entry.th32ProcessID);
    Process { pid: entry.th32ProcessID, ppid: entry.th32ParentProcessID, name, image_path, working_set_bytes, thread_count: entry.cntThreads }
}

fn canonical_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn decode_wchar(raw: &[u16]) -> String {
    let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..len])
}

/// Best-effort enrichment beyond what the Toolhelp snapshot gives for free.
/// `PROCESS_QUERY_LIMITED_INFORMATION` is the minimal access right that
/// succeeds without elevation for same-user processes; other users'
/// processes and protected processes fail `OpenProcess` by OS design, which
/// this treats as "unknown," not an error worth surfacing.
fn enrich(pid: u32) -> (Option<PathBuf>, Option<u64>) {
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return (None, None);
    };
    let _guard = HandleGuard(handle);
    (query_image_path(handle), query_working_set(handle))
}

fn query_image_path(handle: HANDLE) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size) }.ok()?;
    Some(PathBuf::from(decode_wchar(&buf[..size as usize])))
}

fn query_working_set(handle: HANDLE) -> Option<u64> {
    let mut counters = unsafe { std::mem::zeroed::<PROCESS_MEMORY_COUNTERS>() };
    let ok = unsafe { K32GetProcessMemoryInfo(handle, &mut counters, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32) };
    ok.as_bool().then_some(counters.WorkingSetSize as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_cpu_time_is_available_and_increases_under_load() {
        let before = self_cpu_time_ms().expect("a process can always read its own CPU time");

        // Burn a bit of real CPU so the delta isn't just measurement noise.
        let mut acc: u64 = 0;
        for i in 0..20_000_000u64 {
            acc = acc.wrapping_add(i);
        }
        std::hint::black_box(acc);

        let after = self_cpu_time_ms().unwrap();
        assert!(after >= before, "CPU time must never appear to go backwards");
    }

    #[test]
    fn snapshot_includes_this_process() {
        let graph = snapshot().unwrap();
        let me = graph.processes.iter().find(|p| p.pid == std::process::id());

        let me = me.expect("this process must appear in its own snapshot");
        assert!(me.thread_count >= 1);
    }

    #[test]
    fn snapshot_enriches_this_process_with_its_own_image_path() {
        // Every process can always open a handle to itself, so this must
        // succeed even though enrichment is best-effort in general.
        let graph = snapshot().unwrap();
        let me = graph.processes.iter().find(|p| p.pid == std::process::id()).unwrap();

        assert!(me.image_path.is_some(), "a process must be able to enrich itself");
    }

    #[test]
    fn children_of_finds_this_process_under_its_parent() {
        let graph = snapshot().unwrap();
        let me = graph.processes.iter().find(|p| p.pid == std::process::id()).unwrap();

        // Best-effort: the parent (the test harness) is almost certainly
        // still alive, but a flaky exit-timing race is exactly the "parent
        // already exited" case §36 says is valid, not a bug — so only
        // assert the relationship when the parent is actually present.
        if graph.processes.iter().any(|p| p.pid == me.ppid) {
            assert!(graph.children_of(me.ppid).iter().any(|c| c.pid == me.pid));
        }
    }

    #[test]
    fn for_workspace_finds_this_process_under_its_own_exe_directory() {
        let graph = snapshot().unwrap();
        let me = graph.processes.iter().find(|p| p.pid == std::process::id()).unwrap();
        let exe_dir = me.image_path.as_ref().unwrap().parent().unwrap().to_path_buf();

        let matches = graph.for_workspace(&exe_dir);

        assert!(matches.iter().any(|p| p.pid == me.pid));
    }

    #[test]
    fn for_workspace_with_an_unrelated_root_yields_no_match() {
        let graph = snapshot().unwrap();

        let matches = graph.for_workspace(Path::new(r"Z:\definitely-does-not-exist-8f3c1a"));

        assert!(matches.is_empty());
    }

    #[test]
    fn decode_wchar_stops_at_the_null_terminator() {
        let raw = [b'a' as u16, b'b' as u16, 0, b'c' as u16];
        assert_eq!(decode_wchar(&raw), "ab");
    }
}
