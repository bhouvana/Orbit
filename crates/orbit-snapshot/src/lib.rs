//! Workspace Snapshots (directive §15, GEN 10): capture a point-in-time
//! picture of a workspace's declared and observed state, persist it,
//! compare two of them. An explicit "what does this workspace look like
//! right now," saved when asked, compared when asked — **not** automatic
//! historical tracking across the event corpus (the event bus, ADR-011, is
//! bounded, in-memory, and gone on Core restart; it was never meant to be
//! history).
//!
//! GEN 15 (directive §16, "Workspace Time Travel") builds `history()` on
//! top of exactly this corpus — the saved snapshots are the only real,
//! persisted historical record this project has, so "time travel" here
//! means a timeline over what was actually saved, not a new capture
//! mechanism. Same generation adds `Snapshot::lockfiles`/
//! `SnapshotDiff::dependencies_changed`, the "dependency diff" directive
//! §16 names — a content hash per well-known lockfile, saying *that*
//! dependencies changed, never *what*.
//!
//! This is this project's first on-disk persistence — every prior
//! generation's data has been query-fresh or in-memory-bounded (ADR-011:
//! "events live only in memory, only for the lifetime of the process").
//! ADR-011 itself anticipated this exact moment: "a snapshot's whole
//! purpose is to be retained, the opposite default from an event." One
//! JSON file per snapshot — human-inspectable without the CLI, serving the
//! "inspection" milestone directly, not just a convenient format choice.
//!
//! Deliberately **not** captured, per directive §31 (Privacy): environment
//! variable *values* (nothing opts in this generation), file contents,
//! full process command lines — same redaction stance ADR-006 already
//! established for ETW process events.
//!
//! GEN 11 (directive §15/§32, ADR-010) adds `reproduction_plan()`:
//! comparing a saved snapshot against the *current* live environment and,
//! only for an ecosystem with a real manager already confirmed on `PATH`,
//! producing the exact command to close the gap. This crate only ever
//! *computes* the plan as data — it never executes anything itself. That
//! split matters: Core may run elevated (ETW), and executing here would
//! let an elevated Core act on behalf of an unelevated CLI caller (the
//! confused-deputy problem `docs/threat-model.md` already names). The CLI,
//! running at whatever privilege actually invoked it, is what runs a
//! step's command, using nothing but `std::process::Command` — see
//! `orbit-cli`.

use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentSnapshot {
    pub kind: String,
    pub declared_version: Option<String>,
    pub actual_version: Option<String>,
    pub package_manager: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessSnapshot {
    pub pid: u32,
    pub name: String,
    pub image_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceSnapshot {
    pub process_name: String,
    pub protocol: String,
    pub local_port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    /// Unix timestamp (seconds) the snapshot was taken, as a string — also
    /// the filename stem (`save`/`load`/`list_for_workspace` all key on
    /// this). A plain counter would need shared state across CLI
    /// invocations to avoid collisions; wall-clock-seconds collides only
    /// if two snapshots of the *same* workspace are taken within the same
    /// second, the same acceptable-rarity reasoning GEN 1's pipe-name
    /// uniqueness already used.
    pub id: String,
    pub taken_at_unix: u64,
    pub workspace_root: String,
    pub git_branch: Option<String>,
    pub git_commit: Option<String>,
    pub components: Vec<ComponentSnapshot>,
    pub processes: Vec<ProcessSnapshot>,
    pub services: Vec<ServiceSnapshot>,
    /// `(lockfile name, content hash)` for every well-known lockfile
    /// (`LOCKFILES`) found at the workspace root, GEN 15. This is the
    /// honest minimum for a "dependency diff": *whether* a lockfile's
    /// content changed, not *what* changed inside it — parsing every
    /// ecosystem's lockfile format is a real, separate, much bigger job
    /// this generation doesn't take on (directive: "do not reinvent
    /// package managers"). `#[serde(default)]` so snapshot files saved
    /// before GEN 15 (no `lockfiles` key at all) still load.
    #[serde(default)]
    pub lockfiles: Vec<(String, String)>,
}

/// Well-known lockfile names checked at the workspace root. Not exhaustive
/// of every ecosystem Orbit detects (GEN 2) — only ones with a real,
/// conventional lockfile; `requirements.txt` (pip, no true lock semantics)
/// is deliberately not included here, matching `orbit_workspace`'s own
/// restraint about not treating unpinned files as authoritative.
const LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "poetry.lock",
    "Pipfile.lock",
    "go.sum",
];

/// Hash (stdlib `DefaultHasher`, hex string — same non-cryptographic,
/// filesystem-safe-uniqueness use `default_storage_dir` already makes) the
/// content of every `LOCKFILES` entry actually present at `root`. A missing
/// lockfile is simply absent from the result, not an error or a zero-hash
/// placeholder — `diff` below treats presence-in-one-only as a real change.
fn lockfile_hashes(root: &Path) -> Vec<(String, String)> {
    LOCKFILES
        .iter()
        .filter_map(|name| {
            let content = fs::read(root.join(name)).ok()?;
            let mut hasher = DefaultHasher::new();
            content.hash(&mut hasher);
            Some((name.to_string(), format!("{:016x}", hasher.finish())))
        })
        .collect()
}

/// Gather a snapshot of `root` right now. Fails only if the workspace
/// itself can't be canonicalized/discovered — mirrors `WorkspaceDiscover`'s
/// own error contract. A failure to enrich any one piece (toolchain
/// detection, process listing, service listing) degrades that piece to an
/// empty list rather than failing the whole snapshot, the same best-effort
/// pattern every prior generation's enrichment code already uses.
pub fn create(root: &Path) -> io::Result<Snapshot> {
    let canonical = root.canonicalize()?;
    let graph = orbit_workspace::discover(&canonical)?;
    let git_branch = graph
        .components
        .iter()
        .find(|c| c.kind == orbit_workspace::ComponentKind::Git)
        .and_then(|c| c.detail.clone());
    let git_commit = orbit_workspace::git_commit(&canonical);
    let components = orbit_workspace::environment(&graph)
        .into_iter()
        .map(to_component_snapshot)
        .collect();

    let (processes, services) = match orbit_process::snapshot() {
        Ok(pgraph) => {
            let workspace_procs = pgraph.for_workspace(&canonical);
            let processes: Vec<ProcessSnapshot> = workspace_procs
                .iter()
                .map(|p| ProcessSnapshot {
                    pid: p.pid,
                    name: p.name.clone(),
                    image_path: p.image_path.as_ref().map(|ip| ip.display().to_string()),
                })
                .collect();
            let names: std::collections::HashMap<u32, &str> = workspace_procs
                .iter()
                .map(|p| (p.pid, p.name.as_str()))
                .collect();
            let services = orbit_process::snapshot_connections()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c.state == Some(orbit_process::TcpState::Listen))
                .filter_map(|c| {
                    names.get(&c.pid).map(|name| ServiceSnapshot {
                        process_name: name.to_string(),
                        protocol: c.protocol.as_str().to_string(),
                        local_port: c.local_port,
                    })
                })
                .collect();
            (processes, services)
        }
        Err(_) => (Vec::new(), Vec::new()),
    };

    let taken_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let lockfiles = lockfile_hashes(&canonical);
    Ok(Snapshot {
        id: taken_at_unix.to_string(),
        taken_at_unix,
        workspace_root: canonical.display().to_string(),
        git_branch,
        git_commit,
        components,
        processes,
        services,
        lockfiles,
    })
}

fn to_component_snapshot(s: orbit_workspace::ToolchainStatus) -> ComponentSnapshot {
    ComponentSnapshot {
        kind: s.kind.as_str().to_string(),
        declared_version: s.declared,
        actual_version: s.actual,
        package_manager: s.package_manager,
    }
}

/// `%LOCALAPPDATA%\Orbit\snapshots\<hashed-workspace-root>\` — mirrors
/// `orbit_core::config::Config::default_path()`'s `%LOCALAPPDATA%\Orbit\...`
/// convention, and its split from the functions that actually operate on a
/// path: `save`/`load`/`list_for_workspace` below all take an explicit
/// directory (like `Config::load_or_default(path)`), this function only
/// computes the default one. `workspace_root` (a full canonical path, e.g.
/// `C:\Python\Orbit`) isn't a valid single path segment, so a
/// `DefaultHasher` hash (stdlib, not cryptographic — filesystem-safe
/// uniqueness is the only requirement) becomes the directory name; the
/// real path is still recorded inside every snapshot's own JSON
/// (`Snapshot::workspace_root`) for human inspection.
pub fn default_storage_dir(workspace_root: &Path) -> PathBuf {
    let base = match std::env::var("LOCALAPPDATA") {
        Ok(dir) => PathBuf::from(dir).join("Orbit").join("snapshots"),
        Err(_) => PathBuf::from("orbit-snapshots"), // non-Windows dev/test runs of this crate
    };
    let mut hasher = DefaultHasher::new();
    workspace_root.to_string_lossy().hash(&mut hasher);
    base.join(format!("{:016x}", hasher.finish()))
}

/// Write `snapshot` into `dir` (typically `default_storage_dir`'s result),
/// creating it if needed, and return the file path.
pub fn save(snapshot: &Snapshot, dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.json", snapshot.id));
    let json = serde_json::to_string_pretty(snapshot)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&path, json)?;
    Ok(path)
}

/// Read a previously saved snapshot back from `dir`.
pub fn load(dir: &Path, id: &str) -> io::Result<Snapshot> {
    let text = fs::read_to_string(dir.join(format!("{id}.json")))?;
    serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Every snapshot id saved in `dir`, oldest first. A `dir` that doesn't
/// exist yet (no snapshots ever taken) is a valid empty result, not an
/// error — same "missing means defaults/nothing, not a failure" contract
/// `Config::load_or_default` already established.
pub fn list_for_workspace(dir: &Path) -> io::Result<Vec<String>> {
    let mut ids = match fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                e.path()
                    .file_stem()
                    .and_then(|s| s.to_str().map(str::to_string))
            })
            .collect::<Vec<_>>(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    ids.sort();
    Ok(ids)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SnapshotDiff {
    /// `Some((before, after))` only when the two snapshots actually
    /// differ — `None` (not a redundant `Some((x, x))`) when they agree.
    pub git_branch: Option<(Option<String>, Option<String>)>,
    pub git_commit: Option<(Option<String>, Option<String>)>,
    pub components_added: Vec<String>,
    pub components_removed: Vec<String>,
    pub processes_added: Vec<String>,
    pub processes_removed: Vec<String>,
    pub services_added: Vec<String>,
    pub services_removed: Vec<String>,
    /// GEN 15: lockfile names (`LOCKFILES`) whose content hash differs
    /// between the two snapshots, or whose presence differs (a lockfile
    /// that exists in one snapshot but not the other counts as changed).
    /// Says *that* dependencies changed, never *what* — see `Snapshot::lockfiles`.
    pub dependencies_changed: Vec<String>,
}

/// Compare two snapshots — directive §15/GEN 10's actual milestone,
/// "what changed between two workspace states." Every list-shaped field
/// goes through the same generic `diff_by_key` instead of bespoke
/// added/removed logic per field.
pub fn diff(a: &Snapshot, b: &Snapshot) -> SnapshotDiff {
    let git_branch =
        (a.git_branch != b.git_branch).then(|| (a.git_branch.clone(), b.git_branch.clone()));
    let git_commit =
        (a.git_commit != b.git_commit).then(|| (a.git_commit.clone(), b.git_commit.clone()));

    let (components_added, components_removed) =
        diff_by_key(&a.components, &b.components, |c| c.kind.clone());
    let (processes_added, processes_removed) =
        diff_by_key(&a.processes, &b.processes, |p| p.name.clone());
    let (services_added, services_removed) = diff_by_key(&a.services, &b.services, |s| {
        format!("{}:{}", s.protocol, s.local_port)
    });

    let a_locks: std::collections::HashMap<&str, &str> = a
        .lockfiles
        .iter()
        .map(|(n, h)| (n.as_str(), h.as_str()))
        .collect();
    let b_locks: std::collections::HashMap<&str, &str> = b
        .lockfiles
        .iter()
        .map(|(n, h)| (n.as_str(), h.as_str()))
        .collect();
    let mut dependencies_changed: Vec<String> = LOCKFILES
        .iter()
        .filter(|name| a_locks.get(*name) != b_locks.get(*name))
        .map(|s| s.to_string())
        .collect();
    dependencies_changed.sort();

    SnapshotDiff {
        git_branch,
        git_commit,
        components_added,
        components_removed,
        processes_added,
        processes_removed,
        services_added,
        services_removed,
        dependencies_changed,
    }
}

/// GEN 15 (directive §16, "Workspace Time Travel"): every saved snapshot
/// for `dir`, oldest first, paired with a real `diff()` against the one
/// before it — a timeline of *observed* changes, not an automatic capture
/// mechanism (see the module doc comment: the only history that exists is
/// what `snapshot create` was explicitly asked to save). No new comparison
/// logic — `diff()` itself is unchanged, just called once per consecutive
/// pair instead of once for an arbitrary pair the caller names. Zero or one
/// saved snapshot produces zero entries (nothing to compare yet), not an
/// error — the same "missing means nothing yet" contract `list_for_workspace`
/// already established.
pub fn history(dir: &Path) -> io::Result<Vec<SnapshotHistoryEntry>> {
    let ids = list_for_workspace(dir)?;
    let mut entries = Vec::new();
    for pair in ids.windows(2) {
        let a = load(dir, &pair[0])?;
        let b = load(dir, &pair[1])?;
        entries.push(SnapshotHistoryEntry {
            from_id: pair[0].clone(),
            to_id: pair[1].clone(),
            diff: diff(&a, &b),
        });
    }
    Ok(entries)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotHistoryEntry {
    pub from_id: String,
    pub to_id: String,
    pub diff: SnapshotDiff,
}

/// Generic added/removed-by-key diff, reused for every comparable list in
/// `Snapshot` instead of bespoke logic per field. "Added" = a key present
/// in `b` but not `a`; "removed" = the reverse. This is not a full
/// structural diff — a *changed* value on an otherwise-matching key (e.g.
/// a process whose pid changed but name didn't) shows as unrelated
/// add+remove, not an update — good enough for this generation's "what's
/// different" milestone, not a general-purpose diff engine. Sorted for
/// deterministic output (`HashSet` iteration order isn't).
fn diff_by_key<T, K: Eq + Hash + Clone + Ord>(
    a: &[T],
    b: &[T],
    key: impl Fn(&T) -> K,
) -> (Vec<K>, Vec<K>) {
    let a_keys: HashSet<K> = a.iter().map(&key).collect();
    let b_keys: HashSet<K> = b.iter().map(&key).collect();
    let mut added: Vec<K> = b_keys.difference(&a_keys).cloned().collect();
    let mut removed: Vec<K> = a_keys.difference(&b_keys).cloned().collect();
    added.sort();
    removed.sort();
    (added, removed)
}

// --- Environment reproduction (GEN 11) ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReproductionStep {
    pub kind: String,
    /// The toolchain version this snapshot recorded as actually installed
    /// when it was taken.
    pub snapshot_version: Option<String>,
    /// What's actually installed right now, read fresh — not the
    /// snapshot's `declared_version`, which is what the workspace *asks
    /// for*, not what changed.
    pub current_version: Option<String>,
    /// `Some((program, args))` only when a real, already-installed manager
    /// was confirmed on `PATH` for this ecosystem — never a guessed-at or
    /// auto-installed one. `program`/`args` are passed straight to
    /// `std::process::Command::new(program).args(args)` by the caller,
    /// never through a shell, so there is no injection surface even though
    /// a version string ends up in an argv slot.
    pub command: Option<(String, Vec<String>)>,
    /// **True only when `command` is both present *and* pinned to a full
    /// `major.minor.patch` version.** This is the actual bit-for-bit claim
    /// (directive §41 requires evidence, not assertion, before making it):
    /// `rustup install 1.75.0` always installs the exact same signed
    /// release artifact — verified for real on this dev machine (see
    /// `docs/adr/010-environment-reproduction.md`'s GEN 11 update). A
    /// version string with fewer than three numeric segments (e.g. a
    /// malformed `"1.96"` with no patch) would resolve to "latest patch
    /// of that minor," which drifts over time as new patches release —
    /// not a stable, permanent guarantee, so `exact` is `false` for that
    /// case even though a `command` still exists. Meaningless (always
    /// `false`) when `command` is `None`.
    pub exact: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReproductionPlan {
    /// Only components whose recorded and current versions actually
    /// differ — a component that already matches produces no step.
    pub steps: Vec<ReproductionStep>,
}

/// Compare `snapshot` against `root`'s current live environment
/// (`orbit_workspace::environment()`, read fresh — not the snapshot's own
/// recorded data) and produce the gap. **Computes only — never executes
/// anything itself**; see the module doc comment for why that split is
/// load-bearing, not stylistic.
pub fn reproduction_plan(snapshot: &Snapshot, root: &Path) -> io::Result<ReproductionPlan> {
    let canonical = root.canonicalize()?;
    let graph = orbit_workspace::discover(&canonical)?;
    let live = orbit_workspace::environment(&graph);

    let steps = snapshot
        .components
        .iter()
        .filter_map(|c| {
            let current_version = live
                .iter()
                .find(|l| l.kind.as_str() == c.kind)
                .and_then(|l| l.actual.clone());
            (c.actual_version != current_version).then(|| {
                let (command, exact) = reproduction_command(&c.kind, c.actual_version.as_deref())
                    .map_or((None, false), |(program, args, exact)| {
                        (Some((program, args)), exact)
                    });
                ReproductionStep {
                    kind: c.kind.clone(),
                    snapshot_version: c.actual_version.clone(),
                    current_version,
                    command,
                    exact,
                }
            })
        })
        .collect();

    Ok(ReproductionPlan { steps })
}

/// A known-safe command to reproduce `target_version` for `kind`, only if
/// a real manager for it is already confirmed present on this machine's
/// `PATH` right now. Orbit never installs a version manager itself —
/// directive's "do not reinvent package managers," applied to safety as
/// much as to avoiding duplicate code. Only Rust/`rustup` is wired this
/// generation: verified for real against this dev machine's actual
/// `rustup`, not assumed from documentation. Every other ecosystem
/// (Node/Python/Go/Java/.NET) has no manager this environment can confirm
/// (`nvm`/`fnm`/`pyenv-win`/...), so none is guessed at — `None` here, the
/// gap still shows in `ReproductionStep`, just without an executable
/// command (see `docs/adr/010-environment-reproduction.md`). The returned
/// `bool` is `ReproductionStep::exact` — see its doc comment.
fn reproduction_command(
    kind: &str,
    target_version: Option<&str>,
) -> Option<(String, Vec<String>, bool)> {
    if kind != "rust" {
        return None;
    }
    let version = full_version_key(target_version?)?;
    if !is_on_path("rustup") {
        return None;
    }
    let exact = is_exact_version(&version);
    Some((
        "rustup".to_string(),
        vec!["install".to_string(), version],
        exact,
    ))
}

/// `true` only for a well-formed `major.minor.patch` (all-digit segments,
/// exactly three of them) — the precision `rustup install` needs to pin to
/// one immutable, permanently-archived release rather than "whatever the
/// latest patch of this minor happens to be today."
fn is_exact_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()))
}

/// A real, cheap, non-mutating presence probe — the program's own
/// `--version` (every manager this function will ever check supports it),
/// never a shell, never a guess based on a well-known install path (which
/// would be wrong the moment someone installs it somewhere else).
fn is_on_path(program: &str) -> bool {
    std::process::Command::new(program)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Extract the full dotted numeric version from a free-form string (e.g.
/// `"rustc 1.75.0 (...)"` → `"1.75.0"`) — unlike
/// `orbit_workspace`'s own `version_key` (deliberately capped at
/// major.minor for its display/comparison purpose), a reproduction command
/// wants the precise version a real installer expects.
fn full_version_key(raw: &str) -> Option<String> {
    let start = raw.find(|c: char| c.is_ascii_digit())?;
    let rest = &raw[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    let token = rest[..end].trim_end_matches('.');
    (!token.is_empty()).then(|| token.to_string())
}

// --- Full-filesystem image export/import via WSL (GEN 11) ---
//
// A genuinely stronger bit-for-bit guarantee than `ReproductionStep::exact`
// above: not just one toolchain binary, but the **entire filesystem** of
// the WSL distro a workspace lives in, captured as a tar via
// `wsl --export` and restored byte-for-byte via `wsl --import`. Real,
// documented Windows behavior (`wsl --help`, verified against this dev
// machine's actual `wsl.exe`, not assumed) — not invented syntax.
//
// Only applicable to a workspace whose root is actually WSL-hosted
// (`\\wsl$\...` / `\\wsl.localhost\...` —
// `orbit_workspace::wsl_distro_of`). A plain Windows-filesystem workspace
// has no such mechanism to reproduce it exactly.
//
// **Docker image capture is a real, deliberately deferred sibling to
// this, not built here**: unlike a WSL distro (whose name `discover()`
// already resolves from the workspace path), Orbit has no safe way to
// infer *which* Docker image corresponds to a workspace's Dockerfile — an
// image name/tag only exists once someone runs `docker build -t <name>`,
// information Orbit was never told. Guessing at one (e.g. from the
// directory name) would be exactly the kind of unverified assumption this
// project's whole ETW history (GEN 5-7) has repeatedly shown to be wrong
// in practice. Revisit if a real, safe way to learn the image name
// appears (e.g. reading it out of a `docker-compose.yml`'s own `image:`
// field). Separately, this dev machine's Docker Desktop daemon was
// confirmed *not running* during this generation's research (`docker
// info` — pipe not found), independent of the naming problem above.
//
// `wsl.exe`'s own text output (e.g. `wsl --list --verbose`) is UTF-16LE,
// not UTF-8 — a real, verified gotcha, confirmed against this dev
// machine's actual `wsl.exe` output. Nothing here parses that output
// (only exit codes, via `is_on_path`), so it doesn't bite this code —
// flagged in case a future generation ever needs to read `wsl.exe`'s
// stdout.

/// `Some(("wsl", ["--export", distro, out_file]))` only when `wsl.exe` is
/// confirmed present (`is_on_path` — the same non-mutating presence probe
/// `reproduction_command` already uses for `rustup`).
pub fn image_export_command(distro: &str, out_file: &Path) -> Option<(String, Vec<String>)> {
    is_on_path("wsl").then(|| {
        (
            "wsl".to_string(),
            vec![
                "--export".to_string(),
                distro.to_string(),
                out_file.display().to_string(),
            ],
        )
    })
}

/// `Some(("wsl", ["--import", new_distro_name, install_location, in_file]))`
/// — restores a tar `image_export_command` produced as a brand-new distro.
/// Doesn't touch or require the original distro; a real, standalone
/// operation, same reasoning `rustup install` being additive (not
/// replacing the active default) already established for the toolchain
/// case.
pub fn image_import_command(
    new_distro_name: &str,
    install_location: &Path,
    in_file: &Path,
) -> Option<(String, Vec<String>)> {
    is_on_path("wsl").then(|| {
        (
            "wsl".to_string(),
            vec![
                "--import".to_string(),
                new_distro_name.to_string(),
                install_location.display().to_string(),
                in_file.display().to_string(),
            ],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(test: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("orbit-gen10-{test}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_captures_a_real_rust_component_for_this_repo() {
        let dir = temp_dir("create");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();

        let snapshot = create(&dir).unwrap();

        assert!(snapshot.components.iter().any(|c| c.kind == "rust"));
        assert!(!snapshot.id.is_empty());
    }

    #[test]
    fn default_storage_dir_is_stable_and_workspace_specific() {
        let a = temp_dir("dsd-a");
        let b = temp_dir("dsd-b");

        assert_eq!(
            default_storage_dir(&a),
            default_storage_dir(&a),
            "same root must hash to the same directory every time"
        );
        assert_ne!(
            default_storage_dir(&a),
            default_storage_dir(&b),
            "different roots must not collide"
        );
    }

    #[test]
    fn save_then_load_round_trips_a_real_snapshot() {
        let dir = temp_dir("roundtrip");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"x\"\nrust-version = \"1.70\"\n",
        )
        .unwrap();
        let snapshot = create(&dir).unwrap();
        let storage = temp_dir("roundtrip-storage");

        save(&snapshot, &storage).unwrap();
        let loaded = load(&storage, &snapshot.id).unwrap();

        assert_eq!(loaded.id, snapshot.id);
        assert_eq!(loaded.workspace_root, snapshot.workspace_root);
        assert_eq!(loaded.components.len(), snapshot.components.len());
    }

    #[test]
    fn list_for_workspace_with_no_snapshots_yet_is_an_empty_list_not_an_error() {
        let storage = std::env::temp_dir().join(format!(
            "orbit-gen10-never-created-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        assert_eq!(list_for_workspace(&storage).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn list_for_workspace_finds_saved_snapshots() {
        let dir = temp_dir("list-source");
        let snapshot = create(&dir).unwrap();
        let storage = temp_dir("list-storage");
        save(&snapshot, &storage).unwrap();

        let ids = list_for_workspace(&storage).unwrap();

        assert_eq!(ids, vec![snapshot.id]);
    }

    #[test]
    fn diff_of_a_snapshot_against_itself_is_empty() {
        let dir = temp_dir("diff-self");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let snapshot = create(&dir).unwrap();

        let d = diff(&snapshot, &snapshot);

        assert!(d.git_branch.is_none());
        assert!(d.git_commit.is_none());
        assert!(d.components_added.is_empty());
        assert!(d.components_removed.is_empty());
    }

    #[test]
    fn diff_detects_a_real_component_change() {
        let dir = temp_dir("diff-change");
        let before = create(&dir).unwrap(); // no components yet
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let after = create(&dir).unwrap(); // rust component now present

        let d = diff(&before, &after);

        assert_eq!(d.components_added, vec!["rust".to_string()]);
        assert!(d.components_removed.is_empty());
    }

    #[test]
    fn diff_reports_a_git_branch_change() {
        let mut a = create(&temp_dir("diff-branch-a")).unwrap();
        let mut b = a.clone();
        a.git_branch = Some("main".to_string());
        b.git_branch = Some("feature/x".to_string());

        let d = diff(&a, &b);

        assert_eq!(
            d.git_branch,
            Some((Some("main".to_string()), Some("feature/x".to_string())))
        );
    }

    #[test]
    fn full_version_key_extracts_the_precise_version() {
        assert_eq!(
            full_version_key("rustc 1.75.0 (...)").as_deref(),
            Some("1.75.0")
        );
        assert_eq!(full_version_key("no digits here"), None);
    }

    #[test]
    fn is_on_path_finds_the_real_rustup_on_this_dev_machine() {
        // Not mocked: this dev machine really has rustup, confirmed
        // separately (`rustup --version` → `rustup 1.29.0`) before this
        // generation's design committed to it as the one verified manager.
        assert!(
            is_on_path("rustup"),
            "rustup must be found on a machine known to have it"
        );
        assert!(!is_on_path(
            "orbit-gen11-definitely-not-a-real-binary-8f3c1a"
        ));
    }

    #[test]
    fn is_on_path_finds_the_real_wsl_on_this_dev_machine() {
        // Not mocked: confirmed separately (`wsl --version` -> exit 0,
        // `wsl --list --verbose` -> real Ubuntu/docker-desktop distros)
        // before this generation's image export/import design committed
        // to it.
        assert!(
            is_on_path("wsl"),
            "wsl.exe must be found on a machine known to have WSL installed"
        );
    }

    #[test]
    fn image_export_command_is_real_for_this_dev_machines_wsl() {
        let (program, args) = image_export_command("Ubuntu", Path::new(r"C:\temp\ubuntu.tar"))
            .expect("wsl.exe is really on this machine's PATH");
        assert_eq!(program, "wsl");
        assert_eq!(
            args,
            vec![
                "--export".to_string(),
                "Ubuntu".to_string(),
                r"C:\temp\ubuntu.tar".to_string()
            ]
        );
    }

    #[test]
    fn image_import_command_is_real_for_this_dev_machines_wsl() {
        let (program, args) = image_import_command(
            "UbuntuCopy",
            Path::new(r"C:\wsl\ubuntu-copy"),
            Path::new(r"C:\temp\ubuntu.tar"),
        )
        .expect("wsl.exe is really on this machine's PATH");
        assert_eq!(program, "wsl");
        assert_eq!(
            args,
            vec![
                "--import".to_string(),
                "UbuntuCopy".to_string(),
                r"C:\wsl\ubuntu-copy".to_string(),
                r"C:\temp\ubuntu.tar".to_string()
            ]
        );
    }

    #[test]
    fn reproduction_command_offers_rustup_install_for_a_real_version_mismatch() {
        let (program, args, exact) =
            reproduction_command("rust", Some("rustc 1.75.0 (f6e511eec 2024-10-15)"))
                .expect("rustup is really on this machine's PATH");
        assert_eq!(program, "rustup");
        assert_eq!(args, vec!["install".to_string(), "1.75.0".to_string()]);
        assert!(
            exact,
            "a full major.minor.patch version pinned via rustup is a real bit-for-bit guarantee"
        );
    }

    #[test]
    fn is_exact_version_requires_all_three_segments() {
        assert!(is_exact_version("1.75.0"));
        assert!(!is_exact_version("1.75"), "no patch segment means rustup would resolve to whatever the latest patch is today, not a pinned release");
        assert!(!is_exact_version("1.75.0-beta"));
        assert!(!is_exact_version(""));
    }

    #[test]
    fn reproduction_command_is_none_for_an_ecosystem_with_no_verified_manager() {
        assert_eq!(reproduction_command("node", Some("v20.11.0")), None);
    }

    #[test]
    fn reproduction_plan_is_empty_when_the_snapshot_already_matches_the_live_environment() {
        let dir = temp_dir("repro-match");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let snapshot = create(&dir).unwrap(); // records this machine's real, current rustc version

        let plan = reproduction_plan(&snapshot, &dir).unwrap();

        assert!(
            plan.steps.is_empty(),
            "a snapshot taken against the current live environment must show no drift"
        );
    }

    #[test]
    fn reproduction_plan_offers_a_real_rustup_command_for_a_deliberate_version_mismatch() {
        let dir = temp_dir("repro-mismatch");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let mut snapshot = create(&dir).unwrap();
        // Deliberately record a version this machine does NOT actually
        // have, to force a real, verifiable gap.
        for c in &mut snapshot.components {
            if c.kind == "rust" {
                c.actual_version = Some("rustc 1.0.0 (definitely-not-installed)".to_string());
            }
        }

        let plan = reproduction_plan(&snapshot, &dir).unwrap();

        let step = plan
            .steps
            .iter()
            .find(|s| s.kind == "rust")
            .expect("a real version mismatch must produce a step");
        let (program, args) = step
            .command
            .as_ref()
            .expect("rustup is really on this machine's PATH");
        assert_eq!(program, "rustup");
        assert_eq!(args, &vec!["install".to_string(), "1.0.0".to_string()]);
        assert!(
            step.exact,
            "a full x.y.z version via rustup is a real bit-for-bit guarantee"
        );
    }

    // --- GEN 15: lockfile hashing, dependency diff, history ---

    #[test]
    fn create_records_a_real_lockfile_hash_when_one_exists() {
        let dir = temp_dir("lockfile-present");
        fs::write(dir.join("Cargo.lock"), "# real lock content v1\n").unwrap();

        let snapshot = create(&dir).unwrap();

        assert!(snapshot
            .lockfiles
            .iter()
            .any(|(name, _)| name == "Cargo.lock"));
    }

    #[test]
    fn create_has_no_lockfile_entry_when_none_exist() {
        let dir = temp_dir("lockfile-absent");
        let snapshot = create(&dir).unwrap();
        assert!(snapshot.lockfiles.is_empty());
    }

    #[test]
    fn old_snapshot_json_without_a_lockfiles_field_still_loads() {
        // Real GEN-10/11-era file shape: no "lockfiles" key at all.
        let storage = temp_dir("backcompat-storage");
        let old_json = r#"{
            "id": "1700000000",
            "taken_at_unix": 1700000000,
            "workspace_root": "C:\\some\\project",
            "git_branch": null,
            "git_commit": null,
            "components": [],
            "processes": [],
            "services": []
        }"#;
        fs::write(storage.join("1700000000.json"), old_json).unwrap();

        let loaded = load(&storage, "1700000000").unwrap();

        assert!(
            loaded.lockfiles.is_empty(),
            "#[serde(default)] must fill in an empty Vec for a pre-GEN-15 file"
        );
    }

    #[test]
    fn diff_detects_a_real_lockfile_content_change() {
        let dir = temp_dir("lockfile-diff");
        fs::write(dir.join("Cargo.lock"), "version 1\n").unwrap();
        let before = create(&dir).unwrap();
        fs::write(
            dir.join("Cargo.lock"),
            "version 2, real different content\n",
        )
        .unwrap();
        let after = create(&dir).unwrap();

        let d = diff(&before, &after);

        assert_eq!(d.dependencies_changed, vec!["Cargo.lock".to_string()]);
    }

    #[test]
    fn diff_of_identical_lockfile_content_reports_no_dependency_change() {
        let dir = temp_dir("lockfile-same");
        fs::write(dir.join("Cargo.lock"), "unchanged content\n").unwrap();
        let a = create(&dir).unwrap();
        let b = create(&dir).unwrap();

        let d = diff(&a, &b);

        assert!(d.dependencies_changed.is_empty());
    }

    #[test]
    fn history_of_zero_or_one_snapshot_is_empty_not_an_error() {
        let never_created = std::env::temp_dir().join(format!(
            "orbit-gen15-never-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        assert!(history(&never_created).unwrap().is_empty());

        let dir = temp_dir("history-source-one");
        let storage = temp_dir("history-storage-one");
        let snapshot = create(&dir).unwrap();
        save(&snapshot, &storage).unwrap();

        assert!(
            history(&storage).unwrap().is_empty(),
            "one snapshot has nothing to compare against yet"
        );
    }

    #[test]
    fn history_walks_real_consecutive_snapshots_in_order() {
        let dir = temp_dir("history-source");
        let storage = temp_dir("history-storage");

        let mut s1 = create(&dir).unwrap();
        s1.id = "1000".to_string();
        s1.git_branch = Some("main".to_string());
        save(&s1, &storage).unwrap();

        let mut s2 = create(&dir).unwrap();
        s2.id = "2000".to_string();
        s2.git_branch = Some("feature/x".to_string());
        save(&s2, &storage).unwrap();

        let mut s3 = create(&dir).unwrap();
        s3.id = "3000".to_string();
        s3.git_branch = Some("feature/x".to_string()); // unchanged from s2
        save(&s3, &storage).unwrap();

        let entries = history(&storage).unwrap();

        assert_eq!(
            entries.len(),
            2,
            "three snapshots produce two consecutive transitions"
        );
        assert_eq!(entries[0].from_id, "1000");
        assert_eq!(entries[0].to_id, "2000");
        assert_eq!(
            entries[0].diff.git_branch,
            Some((Some("main".to_string()), Some("feature/x".to_string())))
        );
        assert_eq!(entries[1].from_id, "2000");
        assert_eq!(entries[1].to_id, "3000");
        assert!(
            entries[1].diff.git_branch.is_none(),
            "branch didn't change between s2 and s3"
        );
    }
}
