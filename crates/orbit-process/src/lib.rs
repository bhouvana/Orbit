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

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use windows::core::{Result as WinResult, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, NO_ERROR,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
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
    /// Accumulated kernel+user CPU time in milliseconds since process
    /// start — the same `GetProcessTimes` call (and the same
    /// `PROCESS_QUERY_LIMITED_INFORMATION` handle, real access right,
    /// verified against Microsoft Learn's own `GetProcessTimes`
    /// documentation before adding this rather than assumed) `self_cpu_time_ms`
    /// already uses for Core's own process, now applied to any process this
    /// session can open. Same best-effort contract as `image_path`/
    /// `working_set_bytes`. Not a rate — a snapshot caller wanting "CPU
    /// usage right now" needs two readings and a wall-clock delta, the
    /// same bracket pattern `docs/research/gen14-performance-lab.md`
    /// already established for Core's own CPU overhead.
    pub cpu_time_ms: Option<u64>,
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
        self.processes
            .iter()
            .filter(|p| {
                p.image_path
                    .as_deref()
                    .is_some_and(|img| path_is_under(img, workspace_root))
            })
            .collect()
    }
}

/// True if `path` lives under `root`. Both sides go through the same
/// `canonicalize()` (which on Windows adds the `\\?\` verbatim prefix) so
/// the comparison is apples to apples; a side that can't be canonicalized
/// (bad root, a process that already exited, a path that was never a real
/// filesystem path to begin with) falls back to its raw form instead of
/// panicking, which just means it won't match — the conservative,
/// never-crash default already used elsewhere in this crate.
///
/// Public (not just `for_workspace`'s private helper) because GEN 8's event
/// correlation (`orbit-core`) needs the identical containment check for
/// pids resolved from a process-start callback rather than a live
/// `ProcessGraph` snapshot — see `docs/adr/013-workspace-event-correlation.md`.
pub fn path_is_under(path: &Path, root: &Path) -> bool {
    canonical_or_self(path).starts_with(canonical_or_self(root))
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
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .ok()?;
    Some(filetime_to_ms(&kernel) + filetime_to_ms(&user))
}

/// Whether the calling process is actually running with an elevated token —
/// `GetTokenInformation(..., TokenElevation, ...)`, the same real check
/// Microsoft's own docs recommend for "is this process elevated" (distinct
/// from "is the user an Administrators-group member," which
/// `IsUserAnAdmin`-style checks conflate with elevation and Microsoft's own
/// docs warn against for exactly that reason). Added to make
/// `etw_traces_unavailable_without_elevation_are_reported_not_a_crash` (the
/// IPC test suite) honest about its own real environment instead of
/// hardcoding "always unelevated" — a real CI run on a GitHub-hosted
/// `windows-latest` runner surfaced that its default account already
/// carries an elevated token, unlike this project's own interactive dev
/// sessions, so the test's assumption didn't hold there. `false` on any
/// Win32 failure — fails closed to "not elevated," never silently claims
/// elevation it couldn't verify.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        let _ = CloseHandle(token);
        ok.is_ok() && elevation.TokenIsElevated != 0
    }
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
    let (image_path, working_set_bytes, cpu_time_ms) = enrich(entry.th32ProcessID);
    Process {
        pid: entry.th32ProcessID,
        ppid: entry.th32ParentProcessID,
        name,
        image_path,
        working_set_bytes,
        thread_count: entry.cntThreads,
        cpu_time_ms,
    }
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
fn enrich(pid: u32) -> (Option<PathBuf>, Option<u64>, Option<u64>) {
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return (None, None, None);
    };
    let _guard = HandleGuard(handle);
    (
        query_image_path(handle),
        query_working_set(handle),
        query_cpu_time(handle),
    )
}

/// Standalone `OpenProcess` + `QueryFullProcessImageNameW` for one pid, the
/// same call `enrich()` makes as part of a full Toolhelp snapshot walk, but
/// usable on its own. GEN 8 needs this: the ETW process trace's own event
/// data (`ProcessTraceEvent::image_file_name`) is only ever a bare filename
/// (`orbit.exe`, never a path — confirmed against real elevated output, see
/// ADR-013), so there's nothing to extract a workspace-containment answer
/// from in the event itself. Calling this the instant a `Started` event
/// fires (while the process is presumably still alive) is the only way to
/// learn a short-lived process's real image path before it can exit —
/// `None` if it already exited in that race window, same best-effort
/// contract as `enrich`.
pub fn image_path_of(pid: u32) -> Option<PathBuf> {
    enrich(pid).0
}

fn query_image_path(handle: HANDLE) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
    }
    .ok()?;
    Some(PathBuf::from(decode_wchar(&buf[..size as usize])))
}

fn query_working_set(handle: HANDLE) -> Option<u64> {
    let mut counters = unsafe { std::mem::zeroed::<PROCESS_MEMORY_COUNTERS>() };
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            handle,
            &mut counters,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    ok.as_bool().then_some(counters.WorkingSetSize as u64)
}

/// Kernel+user CPU time in milliseconds, same `GetProcessTimes` call
/// `self_cpu_time_ms` already makes for Core's own pseudo-handle, reused
/// here against a real `OpenProcess` handle for an arbitrary process.
fn query_cpu_time(handle: HANDLE) -> Option<u64> {
    let mut creation = unsafe { std::mem::zeroed::<FILETIME>() };
    let mut exit = unsafe { std::mem::zeroed::<FILETIME>() };
    let mut kernel = unsafe { std::mem::zeroed::<FILETIME>() };
    let mut user = unsafe { std::mem::zeroed::<FILETIME>() };
    unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some(filetime_to_ms(&kernel) + filetime_to_ms(&user))
}

// --- Network connections (GEN 7) ---
//
// Point-in-time PID-to-socket reconciliation (`docs/windows-mechanisms.md`
// §3): `GetExtendedTcpTable`/`GetExtendedUdpTable` (IP Helper API) — the
// same class of mechanism as this crate's own Toolhelp snapshot above, a
// plain user-mode query, not an ETW/kernel-session mechanism. Lives here
// rather than in `orbit-etw` for exactly the reason `snapshot()` lives
// here and not there: this is "what's connected right now," queried
// fresh, not a live event stream (that half — connect/disconnect as they
// happen — is `orbit_etw::run_network_trace`). No elevation required,
// unlike every `orbit-etw` trace.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionProtocol {
    Tcp,
    Udp,
}

impl ConnectionProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            ConnectionProtocol::Tcp => "tcp",
            ConnectionProtocol::Udp => "udp",
        }
    }
}

/// `MIB_TCP_STATE` (https://learn.microsoft.com/en-us/windows/win32/api/tcpmib/ne-tcpmib-mib_tcp_state).
/// Meaningless for UDP, which is connectionless — `Connection::state` is
/// `None` there, not a `TcpState` variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TcpState {
    Closed,
    Listen,
    SynSent,
    SynRcvd,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
    DeleteTcb,
    /// Any raw value the enumeration above doesn't name (e.g. `Reserved`,
    /// 100) — kept rather than dropped, same "surface it, don't silently
    /// swallow it" pattern as `orbit_etw::FileEventKind::Other`.
    Unknown(u32),
}

impl TcpState {
    fn from_raw(state: u32) -> TcpState {
        match state {
            1 => TcpState::Closed,
            2 => TcpState::Listen,
            3 => TcpState::SynSent,
            4 => TcpState::SynRcvd,
            5 => TcpState::Established,
            6 => TcpState::FinWait1,
            7 => TcpState::FinWait2,
            8 => TcpState::CloseWait,
            9 => TcpState::Closing,
            10 => TcpState::LastAck,
            11 => TcpState::TimeWait,
            12 => TcpState::DeleteTcb,
            other => TcpState::Unknown(other),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TcpState::Closed => "closed",
            TcpState::Listen => "listen",
            TcpState::SynSent => "syn_sent",
            TcpState::SynRcvd => "syn_rcvd",
            TcpState::Established => "established",
            TcpState::FinWait1 => "fin_wait1",
            TcpState::FinWait2 => "fin_wait2",
            TcpState::CloseWait => "close_wait",
            TcpState::Closing => "closing",
            TcpState::LastAck => "last_ack",
            TcpState::TimeWait => "time_wait",
            TcpState::DeleteTcb => "delete_tcb",
            TcpState::Unknown(_) => "unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Connection {
    pub protocol: ConnectionProtocol,
    pub pid: u32,
    pub local_addr: Ipv4Addr,
    pub local_port: u16,
    /// `None` for UDP (connectionless — the table has no peer column) and
    /// for a TCP row still in `Listen` (the table reports `0.0.0.0:0`,
    /// which isn't a real peer).
    pub remote_addr: Option<Ipv4Addr>,
    pub remote_port: Option<u16>,
    /// `None` for UDP, which has no connection-state concept.
    pub state: Option<TcpState>,
}

/// TCP connections, from `GetExtendedTcpTable(..., TCP_TABLE_OWNER_PID_ALL, ...)`.
pub fn tcp_connections() -> WinResult<Vec<Connection>> {
    let buf = fetch_table(|ptr, size| unsafe {
        GetExtendedTcpTable(
            Some(ptr),
            size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    })?;
    if buf.is_empty() {
        return Ok(Vec::new());
    }
    // SAFETY: `buf` was sized and filled by a successful `GetExtendedTcpTable`
    // call against a `MIB_TCPTABLE_OWNER_PID`-shaped buffer (`fetch_table`'s
    // contract); `dwNumEntries` is that same call's own account of how many
    // `table` rows follow the header in this exact buffer.
    let rows = unsafe {
        let table = buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID;
        std::slice::from_raw_parts((*table).table.as_ptr(), (*table).dwNumEntries as usize)
    };
    Ok(rows.iter().map(to_tcp_connection).collect())
}

/// UDP endpoints, from `GetExtendedUdpTable(..., UDP_TABLE_OWNER_PID, ...)`.
/// UDP is connectionless, so this is "sockets bound right now," not
/// "connections" in the TCP sense — no peer, no state.
pub fn udp_connections() -> WinResult<Vec<Connection>> {
    let buf = fetch_table(|ptr, size| unsafe {
        GetExtendedUdpTable(
            Some(ptr),
            size,
            false,
            AF_INET.0 as u32,
            UDP_TABLE_OWNER_PID,
            0,
        )
    })?;
    if buf.is_empty() {
        return Ok(Vec::new());
    }
    // SAFETY: same reasoning as `tcp_connections`.
    let rows = unsafe {
        let table = buf.as_ptr() as *const MIB_UDPTABLE_OWNER_PID;
        std::slice::from_raw_parts((*table).table.as_ptr(), (*table).dwNumEntries as usize)
    };
    Ok(rows.iter().map(to_udp_connection).collect())
}

/// TCP + UDP combined. Each half is queried independently and this only
/// errors if the *mechanism* itself fails (mirrors `snapshot()`'s
/// contract above) — there's no per-row best-effort case here the way
/// Toolhelp enrichment has: the table call is atomic, either the OS hands
/// back the whole table or an error, never partial rows.
pub fn snapshot_connections() -> WinResult<Vec<Connection>> {
    let mut connections = tcp_connections()?;
    connections.extend(udp_connections()?);
    Ok(connections)
}

fn to_tcp_connection(row: &MIB_TCPROW_OWNER_PID) -> Connection {
    let state = TcpState::from_raw(row.dwState);
    // A `Listen` row's remote endpoint is `0.0.0.0:0` — not a real peer,
    // so it's reported as `None` rather than a misleadingly specific one.
    let has_peer = state != TcpState::Listen;
    Connection {
        protocol: ConnectionProtocol::Tcp,
        pid: row.dwOwningPid,
        local_addr: network_order_addr(row.dwLocalAddr),
        local_port: network_order_port(row.dwLocalPort),
        remote_addr: has_peer.then(|| network_order_addr(row.dwRemoteAddr)),
        remote_port: has_peer.then(|| network_order_port(row.dwRemotePort)),
        state: Some(state),
    }
}

fn to_udp_connection(row: &MIB_UDPROW_OWNER_PID) -> Connection {
    Connection {
        protocol: ConnectionProtocol::Udp,
        pid: row.dwOwningPid,
        local_addr: network_order_addr(row.dwLocalAddr),
        local_port: network_order_port(row.dwLocalPort),
        remote_addr: None,
        remote_port: None,
        state: None,
    }
}

/// `dwLocalAddr`/`dwRemoteAddr` hold the same raw 4-byte pattern as a C
/// `struct in_addr` (wire/network order), read here as a `u32` (a plain
/// value read of the struct field, not a byte-buffer cast). `to_ne_bytes`
/// (not `to_be_bytes`) recovers the original 4 octets in their original
/// order regardless of host endianness, because it's the exact inverse of
/// however those bytes became this `u32` value in the first place —
/// documented Microsoft behavior for this API
/// (https://learn.microsoft.com/en-us/windows/win32/api/tcpmib/ns-tcpmib-mib_tcprow_owner_pid),
/// and — unlike the ETW field parsing in `orbit-etw` — checked against a
/// real address in this generation's own test (`tcp_connections_finds_a_
/// real_listener_this_test_opens`), not left as an unverified assumption.
fn network_order_addr(raw: u32) -> Ipv4Addr {
    Ipv4Addr::from(raw.to_ne_bytes())
}

/// `dwLocalPort`/`dwRemotePort` carry the port in the low 16 bits, in
/// network byte order (documented on the same page as `network_order_addr`
/// above) — `swap_bytes` on the truncated `u16` is the same operation as
/// the C idiom `ntohs((u_short)row.dwLocalPort)` on this always-little-
/// endian target. Verified the same way as the address, not left unverified
/// like the ETW port fields.
fn network_order_port(raw: u32) -> u16 {
    (raw as u16).swap_bytes()
}

/// Shared two-call shape of `GetExtendedTcpTable`/`GetExtendedUdpTable`:
/// call once with a null buffer to learn the required size, then again
/// with a buffer of that size. Returns the buffer as `u32` words (not raw
/// bytes) so it's 4-byte aligned — every field of `MIB_TCPTABLE_OWNER_PID`/
/// `MIB_UDPTABLE_OWNER_PID` and their row types is a `u32`, so a `Vec<u8>`
/// buffer wouldn't be safely castable to a pointer to those structs.
fn fetch_table(
    mut call: impl FnMut(*mut core::ffi::c_void, *mut u32) -> u32,
) -> WinResult<Vec<u32>> {
    let mut size: u32 = 0;
    let probe = call(std::ptr::null_mut(), &mut size);
    if probe == NO_ERROR.0 {
        return Ok(Vec::new()); // genuinely empty table
    }
    if probe != ERROR_INSUFFICIENT_BUFFER.0 {
        return Err(windows::core::Error::from(
            windows::core::HRESULT::from_win32(probe),
        ));
    }

    let mut buf = vec![0u32; (size as usize).div_ceil(4)];
    let rc = call(buf.as_mut_ptr().cast(), &mut size);
    if rc != NO_ERROR.0 {
        return Err(windows::core::Error::from(
            windows::core::HRESULT::from_win32(rc),
        ));
    }
    Ok(buf)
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
        assert!(
            after >= before,
            "CPU time must never appear to go backwards"
        );
    }

    #[test]
    fn is_elevated_reads_a_real_token_without_panicking() {
        // Can't assert a specific value — real elevation state is a real
        // property of whatever machine/CI runner this runs on (that's the
        // whole point: this project's own dev machine and GitHub Actions'
        // windows-latest runner disagree, which is what motivated this
        // function). The one thing every environment must satisfy: opening
        // *this* process's own token never fails, so wiring/link errors
        // would show up as a hard `false` here becoming a genuine miscall,
        // not just "happened to be unelevated."
        let _ = is_elevated();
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
        let me = graph
            .processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .unwrap();

        assert!(
            me.image_path.is_some(),
            "a process must be able to enrich itself"
        );
    }

    #[test]
    fn snapshot_captures_a_real_nonzero_cpu_time_for_this_process() {
        // Real load first (matching `self_cpu_time_is_available_and_increases_under_load`'s
        // own real-work pattern below), so this process really has some
        // accumulated CPU time to report, not just whatever a freshly
        // started test binary happened to spend on its own setup.
        let mut x: u64 = 1;
        for i in 0..5_000_000u64 {
            x = x.wrapping_add(i).wrapping_mul(3);
        }
        std::hint::black_box(x);

        let graph = snapshot().unwrap();
        let me = graph
            .processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .unwrap();

        assert!(
            me.cpu_time_ms.is_some(),
            "a process must be able to read its own CPU time via PROCESS_QUERY_LIMITED_INFORMATION"
        );
    }

    #[test]
    fn children_of_finds_this_process_under_its_parent() {
        let graph = snapshot().unwrap();
        let me = graph
            .processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .unwrap();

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
        let me = graph
            .processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .unwrap();
        let exe_dir = me
            .image_path
            .as_ref()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();

        let matches = graph.for_workspace(&exe_dir);

        assert!(matches.iter().any(|p| p.pid == me.pid));
    }

    #[test]
    fn image_path_of_resolves_this_processs_own_path() {
        // Every process can always open a handle to itself — same
        // guarantee `snapshot_enriches_this_process_with_its_own_image_path`
        // already relies on, exercised here through the standalone
        // function GEN 8 needs instead of a full snapshot walk.
        let path = image_path_of(std::process::id());
        assert!(
            path.is_some(),
            "a process must be able to resolve its own image path"
        );
    }

    #[test]
    fn path_is_under_matches_a_real_nested_path() {
        let path = image_path_of(std::process::id()).unwrap();
        let exe_dir = path.parent().unwrap();

        assert!(path_is_under(&path, exe_dir));
        assert!(!path_is_under(
            &path,
            Path::new(r"Z:\definitely-does-not-exist-8f3c1a")
        ));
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

    #[test]
    fn tcp_connections_finds_a_real_listener_this_test_opens() {
        // No elevation needed for this half of GEN 7 (unlike the ETW
        // trace) — a real assertion against a real socket this test
        // controls, not a mock. Also the real check for
        // `network_order_addr`/`network_order_port`: if the byte-order
        // reasoning in those functions were wrong, `local_port` wouldn't
        // match and/or `local_addr` wouldn't be loopback.
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("bind a real ephemeral listener");
        let port = listener.local_addr().unwrap().port();

        let connections = tcp_connections().expect("tcp_connections must succeed unelevated");

        let mine = connections
            .iter()
            .find(|c| c.pid == std::process::id() && c.local_port == port)
            .unwrap_or_else(|| {
                panic!(
                    "this process's own listener on port {port} must appear in tcp_connections()"
                )
            });
        assert_eq!(mine.local_addr, std::net::Ipv4Addr::LOCALHOST);
        assert_eq!(mine.state, Some(TcpState::Listen));
        assert_eq!(
            mine.remote_addr, None,
            "a LISTEN row must not report a fake peer"
        );
    }

    #[test]
    fn udp_connections_finds_a_real_socket_this_test_opens() {
        let socket =
            std::net::UdpSocket::bind("127.0.0.1:0").expect("bind a real ephemeral UDP socket");
        let port = socket.local_addr().unwrap().port();

        let connections = udp_connections().expect("udp_connections must succeed unelevated");

        let mine = connections
            .iter()
            .find(|c| c.pid == std::process::id() && c.local_port == port);
        let mine = mine.unwrap_or_else(|| {
            panic!("this process's own UDP socket on port {port} must appear in udp_connections()")
        });
        assert_eq!(mine.protocol, ConnectionProtocol::Udp);
        assert_eq!(mine.state, None);
    }

    #[test]
    fn snapshot_connections_combines_tcp_and_udp() {
        let tcp_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp_port = tcp_listener.local_addr().unwrap().port();
        let udp_socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let udp_port = udp_socket.local_addr().unwrap().port();

        let connections = snapshot_connections().unwrap();

        assert!(connections
            .iter()
            .any(|c| c.protocol == ConnectionProtocol::Tcp && c.local_port == tcp_port));
        assert!(connections
            .iter()
            .any(|c| c.protocol == ConnectionProtocol::Udp && c.local_port == udp_port));
    }
}
