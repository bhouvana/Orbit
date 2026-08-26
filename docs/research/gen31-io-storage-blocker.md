# Post-Roadmap — Real Investigation: Why `io`/`storage` Telemetry Stays Unbuilt

Directive §22/§40. Every prior "post-roadmap continuation" section named `io`/`storage`
as a real, unbuilt telemetry gap without citing a specific blocker. This is that
investigation, run for real against this project's actual dependency, 2026-08-26.

## The question

`orbit-etw`'s file trace (GEN 6 / ADR-007) is deliberately keyword-scoped to
`KERNEL_FILE_KEYWORD_CREATE | KERNEL_FILE_KEYWORD_DELETE_PATH` (`0x80 | 0x400`) — not
`KERNEL_FILE_KEYWORD_READ`/`KERNEL_FILE_KEYWORD_WRITE`, the keywords `io`/`storage`
byte-level attribution would need. ADR-007 already measured what happens if that scope
widens: the classic `FileIo` provider's read/write-adjacent events produced 29,282
events for one file operation, 28,258 dropped — pure noise, at *system-wide* scope.
GEN 7's real fix for the network case (ADR-008) was to widen scope *and* narrow
observation window; the equivalent fix here would be workspace-scoped PID filtering:
only trace read/write for the pids `orbit build`/`orbit trace` is already tracking
(`BuildTracker`'s tracked-pid set, GEN 13), not the whole system.

## Method

Located `ferrisetw` 1.2.0's actual installed source
(`~/.cargo/registry/src/.../ferrisetw-1.2.0/src/provider/event_filter.rs`) rather than
assuming from its public docs, since this exact PID-scoping idea was already
referenced (but never tried) in `orbit-etw`'s GEN 6 module comment.

## Result — a real, cited upstream blocker, not a missing idea

`ferrisetw::EventFilter::ByPids(Vec<u16>)` exists and is exactly the mechanism needed.
Its own source carries this comment, unedited:

```rust
/// Filter by PID.
/// This is only effective on kernel mode logger session.
/// TODO: even for `KernelTrace`, this does not seem to work.
///       Maybe there's a distinction between "a trace run in kernel-mode" and a "System trace"?
///       See <https://github.com/n4r1b/ferrisetw/issues/51>
ByPids(Vec<u16>),
```

The crate's own author documents this filter as not reliably working, even for the
exact trace kind (`KernelTrace`) Orbit's file trace uses, with an open, unresolved
upstream issue. Two more real constraints in the same file: PIDs are stored as `u16`
(`EVENT_FILTER_TYPE_PID`'s wire format, per the Microsoft `EVENT_FILTER_DESCRIPTOR`
docs it cites) — real Windows PIDs routinely exceed 65,535 on a long-uptime machine,
a second, independent reason this specific API can't be trusted for correctness even
setting the first problem aside.

## Interpretation

This is a real, evidence-backed dead end, not an unexamined gap. Building `io`/
`storage` telemetry today has exactly two honest options, both rejected: (1) widen the
file trace keyword system-wide, which ADR-007 already measured as producing
overwhelming noise (the same category of finding this project already reversed course
on once); (2) scope it with `EventFilter::ByPids`, which the dependency's own source
says does not reliably work for this trace kind, against an open upstream issue this
project cannot fix from the outside. A third option — application-side PID filtering
(subscribe to everything, discard events whose PID isn't tracked, client-side) — was
considered and rejected: it doesn't reduce ETW-level volume at all, so it inherits
option (1)'s exact overhead and eviction problem while adding no benefit over widening
the keyword outright.

## Addendum — checked whether a raw `windows-rs` bypass would fix it. It wouldn't.

User asked to attempt bypassing `ferrisetw`'s broken `EventFilter::ByPids` with a
hand-written `EnableTraceEx2` call. Checked Microsoft's own
`EVENT_FILTER_DESCRIPTOR` reference (learn.microsoft.com, fetched directly, not
assumed) before writing any unsafe code, since the upstream issue itself flagged real
uncertainty about the root cause. It resolves the uncertainty, and closes this branch
too:

> "The PIDs based filter-blob is only valid for a kernel mode logger session because
> the private logger session runs inside a user-mode process... This is used with
> `EVENT_TRACE_PROPERTIES_V2` for system wide private loggers."

PID filtering is not a flag on the ordinary real-time ETW session `StartTraceW` +
`EnableTraceEx2` construct — the exact session type `ferrisetw`'s `UserTrace`/
`KernelTrace`, and therefore Orbit's whole process/file/network trace architecture,
already builds. It requires starting the session itself differently, via
`EVENT_TRACE_PROPERTIES_V2`'s system-wide private-logger mode — a distinct,
sparsely-documented ETW session-construction path with no equivalent anywhere in this
codebase today. `MAX_EVENT_FILTER_PID_COUNT` is also a real, hard **8**, not a
generous cap even if the session type were switched.

**Conclusion: this is not a library bug a bypass can route around — it's an OS
session-architecture mismatch.** A raw `windows-rs` implementation would need to
replace the session-construction layer itself, an undertaking closer in size to GEN
5/6/7's original ETW integration work than to a bugfix, against an API surface with
thin public documentation and no working example anywhere in this project's research
to build from. Not attempted — the honest call, given this evidence, is the same one
made before checking: `io`/`storage` byte-level telemetry stays unbuilt, now for a
more precisely located reason than before.

## What this still does not claim

Not a permanent verdict — if `n4r1b/ferrisetw#51` is fixed upstream, or the trace is
rebuilt on a different ETW binding, this reopens. Not evidence that `io`/`storage`
telemetry is impossible on Windows in general (`Microsoft-Windows-Kernel-File`'s
read/write keywords are real and documented) — only that the one binding this codebase
already depends on cannot deliver it correctly today without reintroducing the exact
system-wide-noise problem GEN 6 already walked back from once.
