//! Workspace discovery (directive §13, GEN 2): recognize what ecosystems a
//! workspace root contains from marker files, and assemble the initial
//! Workspace Graph the rest of Orbit builds on.
//!
//! ponytail: root-level marker scan only, not recursive. A monorepo with
//! `crates/*/Cargo.toml` nested two levels down reads as zero Rust
//! components today. Revisit when a real nested-project workspace needs
//! per-subdirectory attribution — likely GEN 9 (Environment Engine)
//! territory, not GEN 2.
//!
//! ponytail: markers only, no manifest parsing (package.json name/version,
//! Cargo.toml [package] fields). Detection answers "what is this," not
//! "what exactly does it declare" — GEN 9 again.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComponentKind {
    Git,
    Node,
    Rust,
    Python,
    Go,
    Java,
    DotNet,
    Cpp,
    Docker,
    Wsl,
}

impl ComponentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ComponentKind::Git => "git",
            ComponentKind::Node => "node",
            ComponentKind::Rust => "rust",
            ComponentKind::Python => "python",
            ComponentKind::Go => "go",
            ComponentKind::Java => "java",
            ComponentKind::DotNet => "dotnet",
            ComponentKind::Cpp => "cpp",
            ComponentKind::Docker => "docker",
            ComponentKind::Wsl => "wsl",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Component {
    pub kind: ComponentKind,
    /// Marker file/dir that triggered detection (relative to the root for
    /// filesystem markers; the root itself for the WSL host-level check).
    pub evidence: PathBuf,
    /// Extra evidence worth surfacing — currently only the Git branch (read
    /// straight from `.git/HEAD`, no shellout) and the WSL distro name.
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceGraph {
    pub root: PathBuf,
    pub components: Vec<Component>,
}

/// One (marker filename, resulting kind) rule, checked independently — a
/// workspace can and often will match several (e.g. a Rust project with a
/// Dockerfile).
const MARKERS: &[(&str, ComponentKind)] = &[
    ("package.json", ComponentKind::Node),
    ("Cargo.toml", ComponentKind::Rust),
    ("pyproject.toml", ComponentKind::Python),
    ("requirements.txt", ComponentKind::Python),
    ("go.mod", ComponentKind::Go),
    ("pom.xml", ComponentKind::Java),
    ("build.gradle", ComponentKind::Java),
    ("build.gradle.kts", ComponentKind::Java),
    ("CMakeLists.txt", ComponentKind::Cpp),
    ("Makefile", ComponentKind::Cpp),
    ("Dockerfile", ComponentKind::Docker),
    ("docker-compose.yml", ComponentKind::Docker),
    ("docker-compose.yaml", ComponentKind::Docker),
];

/// Discover the ecosystems present at `root`. Non-recursive: only looks at
/// direct children, mirroring the "does this directory look like a project"
/// check a developer does by eye. Fails only if `root` itself can't be read
/// (missing, no permission) — an empty or unrecognized directory is a valid
/// zero-component result, not an error.
pub fn discover(root: &Path) -> io::Result<WorkspaceGraph> {
    let mut components = Vec::new();
    let mut has_sln = false;
    let mut has_csproj = false;

    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let file_type = entry.file_type()?;

        if name == ".git" {
            components.push(git_component(&entry.path(), &file_type));
            continue;
        }
        if file_type.is_dir() {
            continue; // every other marker below is a top-level file
        }
        if name.ends_with(".sln") {
            has_sln = true;
        }
        if name.ends_with(".csproj") {
            has_csproj = true;
        }
        for (marker, kind) in MARKERS {
            if name.as_ref() == *marker {
                components.push(Component { kind: *kind, evidence: PathBuf::from(name.as_ref()), detail: None });
            }
        }
    }

    if has_sln || has_csproj {
        let evidence = if has_sln { "*.sln" } else { "*.csproj" };
        components.push(Component { kind: ComponentKind::DotNet, evidence: PathBuf::from(evidence), detail: None });
    }
    if let Some(detail) = wsl_detail(root) {
        components.push(Component { kind: ComponentKind::Wsl, evidence: root.to_path_buf(), detail: Some(detail) });
    }

    Ok(WorkspaceGraph { root: root.to_path_buf(), components })
}

/// `.git` is a directory in a normal checkout, or a file containing
/// `gitdir: <path>` in a worktree/submodule — both count as "this is a Git
/// workspace." The branch, when readable, comes straight from `.git/HEAD`
/// (`ref: refs/heads/<name>`); best-effort, never required for detection.
fn git_component(git_path: &Path, file_type: &fs::FileType) -> Component {
    let head_path = if file_type.is_dir() { git_path.join("HEAD") } else { git_path.to_path_buf() };
    let detail =
        fs::read_to_string(&head_path).ok().and_then(|s| s.trim().strip_prefix("ref: refs/heads/").map(str::to_string));
    Component { kind: ComponentKind::Git, evidence: PathBuf::from(".git"), detail }
}

/// A workspace living on a WSL-mounted path (`\\wsl$\<distro>\...` /
/// `\\wsl.localhost\<distro>\...` from the Windows side, or under a WSL host
/// when Orbit itself runs inside WSL) is worth flagging — directive §9/§32
/// GEN 2 explicitly lists WSL among what Orbit should recognize.
fn wsl_detail(root: &Path) -> Option<String> {
    let s = root.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\wsl$\").or_else(|| s.strip_prefix(r"\\wsl.localhost\")) {
        return Some(rest.split(['\\', '/']).next().unwrap_or("unknown").to_string());
    }
    if Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists() {
        return Some("host".to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Fresh temp dir per test so parallel `cargo test` threads don't collide.
    fn temp_dir(test: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("orbit-gen2-{test}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn detects_a_single_marker() {
        let dir = temp_dir("single");
        fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();

        let graph = discover(&dir).unwrap();

        assert_eq!(graph.components.len(), 1);
        assert_eq!(graph.components[0].kind, ComponentKind::Rust);
    }

    #[test]
    fn detects_multiple_markers_in_one_workspace() {
        let dir = temp_dir("multi");
        fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
        fs::write(dir.join("Dockerfile"), "FROM scratch\n").unwrap();

        let graph = discover(&dir).unwrap();
        let kinds: Vec<_> = graph.components.iter().map(|c| c.kind).collect();

        assert!(kinds.contains(&ComponentKind::Rust));
        assert!(kinds.contains(&ComponentKind::Docker));
    }

    #[test]
    fn empty_directory_yields_no_components_and_no_error() {
        let dir = temp_dir("empty");

        let graph = discover(&dir).unwrap();

        assert!(graph.components.is_empty());
    }

    #[test]
    fn missing_directory_is_an_error() {
        let dir = std::env::temp_dir().join("orbit-gen2-does-not-exist-8f3c1a");

        assert!(discover(&dir).is_err());
    }

    #[test]
    fn git_directory_with_head_yields_branch_detail() {
        let dir = temp_dir("git");
        let git_dir = dir.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let graph = discover(&dir).unwrap();
        let git = graph.components.iter().find(|c| c.kind == ComponentKind::Git).unwrap();

        assert_eq!(git.detail.as_deref(), Some("main"));
    }

    #[test]
    fn git_worktree_file_pointer_is_still_detected() {
        let dir = temp_dir("git-worktree");
        fs::write(dir.join(".git"), "gitdir: /elsewhere/.git/worktrees/foo\n").unwrap();

        let graph = discover(&dir).unwrap();

        assert!(graph.components.iter().any(|c| c.kind == ComponentKind::Git));
    }

    #[test]
    fn sln_file_is_detected_as_dotnet() {
        let dir = temp_dir("dotnet");
        fs::write(dir.join("App.sln"), "").unwrap();

        let graph = discover(&dir).unwrap();

        assert!(graph.components.iter().any(|c| c.kind == ComponentKind::DotNet));
    }

    #[test]
    fn wsl_path_prefix_is_parsed_for_distro_name() {
        assert_eq!(wsl_detail(Path::new(r"\\wsl$\Ubuntu\home\dev\project")), Some("Ubuntu".to_string()));
        assert_eq!(wsl_detail(Path::new(r"\\wsl.localhost\Debian\home\dev")), Some("Debian".to_string()));
    }

    #[test]
    fn ordinary_windows_path_has_no_wsl_detail() {
        assert_eq!(wsl_detail(Path::new(r"C:\Users\dev\project")), None);
    }
}
