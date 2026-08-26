//! Workspace Snapshots (directive §15, GEN 10): capture a point-in-time
//! picture of a workspace's declared and observed state, persist it,
//! compare two of them. **Not** reproduction (GEN 11's job, explicitly
//! separate) and **not** automatic historical tracking across the event
//! corpus (GEN 15's separate, bigger job) — an explicit "what does this
//! workspace look like right now," saved when asked, compared when asked.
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
    let git_branch = graph.components.iter().find(|c| c.kind == orbit_workspace::ComponentKind::Git).and_then(|c| c.detail.clone());
    let git_commit = orbit_workspace::git_commit(&canonical);
    let components = orbit_workspace::environment(&graph).into_iter().map(to_component_snapshot).collect();

    let (processes, services) = match orbit_process::snapshot() {
        Ok(pgraph) => {
            let workspace_procs = pgraph.for_workspace(&canonical);
            let processes: Vec<ProcessSnapshot> = workspace_procs
                .iter()
                .map(|p| ProcessSnapshot { pid: p.pid, name: p.name.clone(), image_path: p.image_path.as_ref().map(|ip| ip.display().to_string()) })
                .collect();
            let names: std::collections::HashMap<u32, &str> = workspace_procs.iter().map(|p| (p.pid, p.name.as_str())).collect();
            let services = orbit_process::snapshot_connections()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c.state == Some(orbit_process::TcpState::Listen))
                .filter_map(|c| {
                    names.get(&c.pid).map(|name| ServiceSnapshot { process_name: name.to_string(), protocol: c.protocol.as_str().to_string(), local_port: c.local_port })
                })
                .collect();
            (processes, services)
        }
        Err(_) => (Vec::new(), Vec::new()),
    };

    let taken_at_unix = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Ok(Snapshot {
        id: taken_at_unix.to_string(),
        taken_at_unix,
        workspace_root: canonical.display().to_string(),
        git_branch,
        git_commit,
        components,
        processes,
        services,
    })
}

fn to_component_snapshot(s: orbit_workspace::ToolchainStatus) -> ComponentSnapshot {
    ComponentSnapshot { kind: s.kind.as_str().to_string(), declared_version: s.declared, actual_version: s.actual, package_manager: s.package_manager }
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
    let json = serde_json::to_string_pretty(snapshot).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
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
        Ok(entries) => entries.filter_map(|e| e.ok()).filter_map(|e| e.path().file_stem().and_then(|s| s.to_str().map(str::to_string))).collect::<Vec<_>>(),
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
}

/// Compare two snapshots — directive §15/GEN 10's actual milestone,
/// "what changed between two workspace states." Every list-shaped field
/// goes through the same generic `diff_by_key` instead of bespoke
/// added/removed logic per field.
pub fn diff(a: &Snapshot, b: &Snapshot) -> SnapshotDiff {
    let git_branch = (a.git_branch != b.git_branch).then(|| (a.git_branch.clone(), b.git_branch.clone()));
    let git_commit = (a.git_commit != b.git_commit).then(|| (a.git_commit.clone(), b.git_commit.clone()));

    let (components_added, components_removed) = diff_by_key(&a.components, &b.components, |c| c.kind.clone());
    let (processes_added, processes_removed) = diff_by_key(&a.processes, &b.processes, |p| p.name.clone());
    let (services_added, services_removed) = diff_by_key(&a.services, &b.services, |s| format!("{}:{}", s.protocol, s.local_port));

    SnapshotDiff { git_branch, git_commit, components_added, components_removed, processes_added, processes_removed, services_added, services_removed }
}

/// Generic added/removed-by-key diff, reused for every comparable list in
/// `Snapshot` instead of bespoke logic per field. "Added" = a key present
/// in `b` but not `a`; "removed" = the reverse. This is not a full
/// structural diff — a *changed* value on an otherwise-matching key (e.g.
/// a process whose pid changed but name didn't) shows as unrelated
/// add+remove, not an update — good enough for this generation's "what's
/// different" milestone, not a general-purpose diff engine. Sorted for
/// deterministic output (`HashSet` iteration order isn't).
fn diff_by_key<T, K: Eq + Hash + Clone + Ord>(a: &[T], b: &[T], key: impl Fn(&T) -> K) -> (Vec<K>, Vec<K>) {
    let a_keys: HashSet<K> = a.iter().map(&key).collect();
    let b_keys: HashSet<K> = b.iter().map(&key).collect();
    let mut added: Vec<K> = b_keys.difference(&a_keys).cloned().collect();
    let mut removed: Vec<K> = a_keys.difference(&b_keys).cloned().collect();
    added.sort();
    removed.sort();
    (added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(test: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("orbit-gen10-{test}-{}-{n}", std::process::id()));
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

        assert_eq!(default_storage_dir(&a), default_storage_dir(&a), "same root must hash to the same directory every time");
        assert_ne!(default_storage_dir(&a), default_storage_dir(&b), "different roots must not collide");
    }

    #[test]
    fn save_then_load_round_trips_a_real_snapshot() {
        let dir = temp_dir("roundtrip");
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\nrust-version = \"1.70\"\n").unwrap();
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
        let storage = std::env::temp_dir().join(format!("orbit-gen10-never-created-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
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

        assert_eq!(d.git_branch, Some((Some("main".to_string()), Some("feature/x".to_string()))));
    }
}
