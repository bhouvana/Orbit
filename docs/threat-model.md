# GEN 0 — Initial Threat Model

Status: **draft, pre-implementation.** This models the architecture described in the project directive and in [`windows-mechanisms.md`](windows-mechanisms.md), before any code exists. It exists so security constraints shape GEN 1's design instead of getting bolted on later. Revise it every generation that adds a new trust boundary (IPC in GEN 1, ETW consumption in GEN 5, any kernel component in GEN 6+) — GEN 17 ("Security Hardening") is where this gets tested against real code, not just reasoned about.

## Assets

1. **The developer's machine** — availability and integrity. Orbit runs continuously, close to the OS; a bug here has a bigger blast radius than a typical app crash.
2. **Observed data** — filesystem paths, process command lines, environment variables, network endpoints. This routinely includes secrets (API keys in env vars, tokens in URLs, paths that leak project/company names).
3. **Workspace snapshots** — if they capture environment variables or config, they capture whatever secrets those contain. **GEN 10 update:** this is now real — `orbit-snapshot` persists to `%LOCALAPPDATA%\Orbit\snapshots\`, this project's first on-disk data beyond `Config`. Environment variable *values*, file contents, and command lines are deliberately not captured (ADR-009) — what *is* captured (paths, process names, listening ports) is the same class already exposed unredacted at query time by `orbit ps`/`orbit net`/`orbit env`, now retained on disk under the same per-user ACLs as the rest of `%LOCALAPPDATA%\Orbit\` rather than transient.
4. **The developer's installed toolchains** — **GEN 11 update:** `orbit snapshot reproduce --apply` (ADR-010) is the first Orbit capability that can *mutate* the machine beyond `%LOCALAPPDATA%\Orbit\`, by running an already-installed toolchain manager's own install command (currently: `rustup install <version>`, only when `rustup` is confirmed present — never installed by Orbit itself). Gated behind an explicit flag, never a default; runs at the invoking user's own privilege (see the new Core ↔ Windows entry below for why execution deliberately never happens inside Core).
5. **The developer's WSL distro registrations** — **GEN 11 continuation:** `orbit snapshot image import --apply` (ADR-010) can register a brand-new WSL distro from a tar file, via `wsl --import` — a real, if additive (doesn't touch or require any existing distro), system-level change beyond `%LOCALAPPDATA%\Orbit\`. Same `--apply`-gated, CLI-side-only execution contract as toolchain reproduction. `orbit snapshot image export` only ever *reads* an existing distro's filesystem to a file the user names — no registration change.
4. **The privileged channel** (once a kernel component or elevated service exists) — anything that can read raw kernel-level telemetry or influence a kernel driver's behavior.

## Trust boundaries (current architecture)

```
[ Orbit CLI ]  --IPC-->  [ Orbit Core (user, possibly elevated for some queries) ]  --?-->  [ future kernel component ]
      |                          |
      |                          +--> ETW consumer (real-time session, requires
      |                               SeSystemProfilePrivilege / admin for kernel sessions)
      |
[ other local processes on the same machine ]
```

Two boundaries exist today, conceptually, even before code:

- **CLI ↔ Core IPC.** Any local process can, in principle, attempt to speak to Core's IPC endpoint. This is the boundary directive §24 requires a typed, versioned, authenticated protocol for.
- **Core ↔ Windows.** Consuming kernel ETW providers (`Kernel-Process`, `Kernel-File`, `TCPIP`) requires elevated privilege (`SeSystemProfilePrivilege`, effectively admin) for a *kernel* logger session. This means **Orbit Core itself is a privileged process** the moment it starts consuming kernel ETW — GEN 5, not GEN 1. That elevation requirement needs to be designed for from GEN 1's IPC model onward, even though GEN 1 itself doesn't trigger it.

A third boundary is deferred, not eliminated: **kernel driver ↔ user space**, if GEN 6 concludes a minifilter is justified. Not modeled in detail yet because no design exists to model — flagged here so it isn't forgotten when GEN 6 starts.

## Threats (STRIDE-lite, per current boundary)

### CLI ↔ Core IPC

| Threat | Scenario | Mitigation (design requirement for GEN 1) |
|---|---|---|
| Spoofing | A non-Orbit process connects to Core's IPC endpoint pretending to be the CLI, or a malicious "CLI" impersonates a legitimate one to extract data Core holds | Named pipe / local socket with an ACL restricting connection to the invoking user's SID at minimum; consider a per-session token check |
| Tampering | A local process races to inject/modify messages on the channel | Use an IPC primitive with kernel-enforced message boundaries (named pipes, not a world-writable file); version and validate every message, reject malformed ones without crashing (directive §36, "IPC: malformed messages must never crash Orbit") |
| Information disclosure | Any process running as the same user (or, if the pipe ACL is wrong, any process at all) can read Orbit's workspace/environment data, including secrets in env vars | Default IPC endpoint scoped to the current user session only; never widen this without an explicit reason recorded in an ADR |
| Denial of service | A misbehaving or malicious local process opens many connections or sends oversized/garbage messages to exhaust Core | Bound message size, bound connection count, backpressure — same discipline as the event-loss handling required for ETW consumption |

**GEN 17 update:** the "wrong pipe ACL" scenario this table's own Information Disclosure row named as a possibility was real, not hypothetical — checked directly against `interprocess` 2.4.3's source (no public setter for the pipe's security descriptor on the cross-platform `local_socket` API Core used through GEN 16) and Microsoft's own `CreateNamedPipeW` documentation (a pipe created with no explicit security descriptor "grant[s]... read access to members of the Everyone group and the anonymous account"). Fixed: `server::run` now builds the listener via the Windows-native `named_pipe::PipeListenerOptions`, with an explicit DACL (`D:(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)`) granting full control only to the pipe's real owner, Local System, and Built-in Administrators — no Everyone, no anonymous. Verified: the full real IPC test suite (38 tests) and a real CLI session both still work correctly under the new restrictive ACL, proving legitimate same-user access wasn't broken; cross-user *denial* was not empirically tested (no second Windows account available in this dev environment — a real, named limitation, not assumed proven). The Denial-of-service row's "bound message size" mitigation is also now real: `orbit_ipc::read_message_bounded`/`MAX_MESSAGE_BYTES` (16 MiB) caps a single unterminated request line instead of letting `read_line` grow Core's memory without limit. "Bound connection count"/backpressure remain unaddressed — GEN 16's thread-per-connection fix bounds a *hung* connection's blast radius but not a *flood* of simultaneous connections; named as a real, still-open follow-up in ADR-020's Limitations, not silently closed.
| Elevation of privilege | A low-privilege process uses the IPC channel to make an elevated Core perform an action on its behalf that it couldn't do itself (e.g. read another user's process memory) | Core must not act as a confused deputy: every privileged action it takes on behalf of a client must be authorized against *that client's* privilege, not Core's own elevated privilege — this is directive §23's "never allow a low-privilege client to turn Orbit into a privilege-escalation primitive," made concrete |

### Core ↔ Windows (ETW / process / filesystem observation)

**GEN 5 update:** the process half of this boundary is now real code, not just anticipated (see [ADR-006](adr/006-etw-process-telemetry.md)). Both outcomes verified: unelevated, Core attempts the kernel process trace at startup, a denied attempt (`SeSystemProfilePrivilege` missing) degrades to a recorded `etw.unavailable` event, and Core neither crashes nor retries with broader rights; elevated (verified by the user in a real Administrator session), the trace runs and reports real process start/exit activity with correct pid/ppid attribution. The redaction mitigation below is applied directly: no `CommandLine` field is captured at all.

**GEN 11 update:** the confused-deputy scenario this section's own "Elevation of privilege" row already named ("Core must not act as a confused deputy... every privileged action it takes on behalf of a client must be authorized against *that client's* privilege, not Core's own elevated privilege") is now a concrete design decision, not just anticipated. `orbit snapshot reproduce --apply` (ADR-010) is the first Orbit capability that mutates the developer's machine — Core *computes* the reproduction plan (which command would close a version gap) but never *executes* it; the CLI, running at whatever privilege actually invoked it, is what calls the toolchain manager. If Core executed instead, an unelevated CLI's `--apply` could cause an elevated Core (the ETW case) to run an install command with more privilege than the caller has — exactly the scenario this section already flagged as a requirement to prevent, now prevented by construction rather than by a runtime check. **GEN 11 continuation:** `orbit snapshot image export`/`import` (WSL distro capture/restore) follow the identical contract — Core only resolves the distro name and checks `wsl.exe` presence, the CLI is what actually runs `wsl --export`/`--import` — the same construction applied a second time, not a new mitigation invented for it.

**GEN 7 update:** a third ETW consumer (live TCP connection lifecycle, [ADR-008](adr/008-network-attribution.md)) joins the same boundary under the same elevation requirement and the same verified degrade-not-crash contract. It also adds a new mechanism class to this boundary that isn't a kernel session at all: `orbit_process::{tcp_connections, udp_connections}` (IP Helper API), which needs **no elevation** — the same unprivileged information any local user can already read via `netstat -ano`. New data captured: IP addresses and ports (local + remote), directive §31's "network endpoints" asset, named in this document's Assets section since GEN 0. No packet contents, no hostnames — only the 4-tuple, PID, and connection lifecycle, consistent with directive §21's explicit "not packet inspection" scope.

| Threat | Scenario | Mitigation |
|---|---|---|
| Information disclosure | Orbit observes and stores command lines, file paths, or environment variables containing secrets, then a snapshot/export leaks them | Redaction pass before persistence (directive §31); default to *not* capturing full env var values, only names, unless a workspace explicitly opts in; never capture file contents |
| Tampering (of Orbit's own state, not the OS) | Corrupted local state (event buffer, workspace graph) causes Orbit to misattribute activity or crash | Validate persisted state on load; treat the workspace graph as reconstructible from source-of-truth (live OS queries), not as the only copy of truth — directive §36's snapshot invariant ("captured vs. inferred vs. unavailable") applies here too |
| Denial of service | High-volume workloads (a large build) overwhelm Orbit's event consumption, causing Orbit itself to consume excess CPU/memory and degrade the very system it's observing | This is the performance requirement in directive §25 restated as a security property: an observability tool that makes the machine worse is itself an availability threat. Bound buffers, drop with visibility (§12) rather than block or grow unbounded |

### Future kernel component (deferred, tracked not designed)

Not modeled in depth — no design exists. When GEN 6 produces one (if the ETW-vs-minifilter research in `windows-mechanisms.md` concludes a driver is justified), this document gets a new section covering: IOCTL input validation, malformed-structure fuzzing (directive §37), the requirement that "invalid user input must never result in unsafe kernel behavior" (§36), and the signing/trust model already noted in `gen0-lab-status.md`.

## What GEN 0 deliberately does not claim

Per directive §41 (Honesty Rule): this document does not claim Orbit is "secure," "hardened," or "kernel-safe." It records a starting threat model for a system that does not yet exist, so the first line of IPC code is written against known requirements instead of retrofitted later. GEN 17 is where these threats get tested against real implementation (fuzzing, ACL testing, privilege-boundary testing) and this document gets rewritten from evidence.

## What GEN 17 tested against real code (§64 update)

Per the paragraph above's own promise: `docs/adr/020-security-hardening.md` records what was actually tested and fixed. Real, closed: the pipe ACL gap (Information Disclosure row), message-size bounding (Denial of Service row, in part), a real IPC fuzz pass (malformed-message row). Real, still open, named rather than hidden: connection-count/backpressure bounding, cross-user ACL *denial* testing (no second account available), and kernel boundary testing (not applicable — no kernel component exists). This document is not "hardened" or "secure" as a blanket claim even after this update — it is a living record of what's been checked against real code and what hasn't, same as GEN 0's own stance.
