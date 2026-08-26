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
                components.push(Component {
                    kind: *kind,
                    evidence: PathBuf::from(name.as_ref()),
                    detail: None,
                });
            }
        }
    }

    if has_sln || has_csproj {
        let evidence = if has_sln { "*.sln" } else { "*.csproj" };
        components.push(Component {
            kind: ComponentKind::DotNet,
            evidence: PathBuf::from(evidence),
            detail: None,
        });
    }
    if let Some(detail) = wsl_detail(root) {
        components.push(Component {
            kind: ComponentKind::Wsl,
            evidence: root.to_path_buf(),
            detail: Some(detail),
        });
    }

    Ok(WorkspaceGraph {
        root: root.to_path_buf(),
        components,
    })
}

/// `.git` is a directory in a normal checkout, or a file containing
/// `gitdir: <path>` in a worktree/submodule — both count as "this is a Git
/// workspace." The branch, when readable, comes straight from `.git/HEAD`
/// (`ref: refs/heads/<name>`); best-effort, never required for detection.
fn git_component(git_path: &Path, file_type: &fs::FileType) -> Component {
    let head_path = if file_type.is_dir() {
        git_path.join("HEAD")
    } else {
        git_path.to_path_buf()
    };
    let detail = fs::read_to_string(&head_path).ok().and_then(|s| {
        s.trim()
            .strip_prefix("ref: refs/heads/")
            .map(str::to_string)
    });
    Component {
        kind: ComponentKind::Git,
        evidence: PathBuf::from(".git"),
        detail,
    }
}

/// Resolve the current commit hash — directive §15's "source revision,"
/// the first thing a GEN 10 snapshot wants to capture. Same no-shellout
/// style as `git_component`'s branch reading. Handles the two common
/// cases: a normal branch (`.git/HEAD` → `ref: refs/heads/<branch>` →
/// `.git/refs/heads/<branch>`, with a `.git/packed-refs` fallback for a
/// branch that's been packed, e.g. after `git gc`) and a detached `HEAD`
/// (the 40-hex SHA sitting directly in `.git/HEAD`). Returns `None` for a
/// worktree/submodule `.git` *file* pointer — same known gap
/// `git_component`'s branch detail already has for that case (the file's
/// content is `gitdir: <path>`, not a ref), not a new limitation.
pub fn git_commit(root: &Path) -> Option<String> {
    let git_dir = root.join(".git");
    if !git_dir.is_dir() {
        return None;
    }
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();

    if let Some(branch) = head.strip_prefix("ref: refs/heads/") {
        if let Ok(sha) = fs::read_to_string(git_dir.join("refs").join("heads").join(branch)) {
            return Some(sha.trim().to_string());
        }
        let packed = fs::read_to_string(git_dir.join("packed-refs")).ok()?;
        let want = format!("refs/heads/{branch}");
        return packed.lines().find_map(|line| {
            let mut parts = line.split_whitespace();
            let sha = parts.next()?;
            (parts.next()? == want).then(|| sha.to_string())
        });
    }

    // Detached HEAD: the SHA sits directly in the file.
    (head.len() == 40 && head.chars().all(|c| c.is_ascii_hexdigit())).then(|| head.to_string())
}

/// A workspace living on a WSL-mounted path (`\\wsl$\<distro>\...` /
/// `\\wsl.localhost\<distro>\...` from the Windows side, or under a WSL host
/// when Orbit itself runs inside WSL) is worth flagging — directive §9/§32
/// GEN 2 explicitly lists WSL among what Orbit should recognize.
fn wsl_detail(root: &Path) -> Option<String> {
    if let Some(distro) = wsl_distro_of(root) {
        return Some(distro);
    }
    if Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists() {
        return Some("host".to_string());
    }
    None
}

/// The WSL distro name a workspace root lives under, when it does — the
/// path-prefix half of `wsl_detail` above, split out because GEN 11's
/// image export (`orbit-snapshot`) needs a real, `wsl --export`-able
/// distro name specifically, not `wsl_detail`'s "host" case (Orbit itself
/// running inside WSL, which has no distro name to export from the
/// Windows side).
pub fn wsl_distro_of(root: &Path) -> Option<String> {
    let s = root.to_string_lossy();
    s.strip_prefix(r"\\wsl$\")
        .or_else(|| s.strip_prefix(r"\\wsl.localhost\"))
        .map(|rest| {
            rest.split(['\\', '/'])
                .next()
                .unwrap_or("unknown")
                .to_string()
        })
}

// --- Environment Engine (GEN 9) ---
//
// Toolchain/package-manager detection, environment "validation" (directive
// §14/§32 GEN 9). Builds directly on the component detection above: for
// each already-detected ecosystem, resolve the actual installed toolchain
// version (a shellout, best-effort, stdlib `Command` — no new dependency
// for this half) and the version the workspace itself declares (parsed
// from the same manifest file `discover()` already found as evidence,
// using the standard field each ecosystem's own tooling reads — `toml`/
// `serde_json`, both already established dependencies elsewhere in this
// workspace, used here as loose `Value` parses since only one field is
// ever needed, not a full manifest schema).

use std::process::Command;

#[derive(Debug, Clone)]
pub struct ToolchainStatus {
    pub kind: ComponentKind,
    /// What the workspace's own manifest declares (e.g. `Cargo.toml`'s
    /// `rust-version`, `package.json`'s `engines.node`), verbatim as
    /// written — not normalized, since normalizing a real semver *range*
    /// (`>=18`, `^1.2.3`) correctly needs a real semver crate this
    /// generation deliberately doesn't pull in (see `matches` below).
    pub declared: Option<String>,
    /// What's actually installed and on `PATH` right now, from the
    /// toolchain's own `--version`-style output, first line, untrimmed of
    /// surrounding text (e.g. `"rustc 1.82.0 (f6e511eec 2024-10-15)"`).
    /// `None` if the binary isn't found — expected on a machine missing
    /// that toolchain, not an error.
    pub actual: Option<String>,
    /// Best-effort, deliberately crude: `Some(true)` only when the leading
    /// `major.minor` numeric token extracted from `declared` and `actual`
    /// is identical (`version_key`). `None` when either side is missing or
    /// nothing numeric could be extracted. **This is not a semver range
    /// solver** — `declared: ">=3.10"` and `actual: "Python 3.12.1"`
    /// extracts `"3.10"` vs `"3.12"` and reports `Some(false)`, even though
    /// a real `>=` check would say 3.12 satisfies the requirement.
    /// Documented as a heuristic on purpose (directive §41's honesty rule)
    /// rather than silently overclaiming precision it doesn't have.
    pub matches: Option<bool>,
    /// Node-specific: which package manager's lockfile is actually present
    /// (`"npm"`/`"pnpm"`/`"yarn"`/`"bun"`). `None` for every other
    /// ecosystem, or a Node workspace with no lockfile yet.
    pub package_manager: Option<String>,
}

/// One `(kind, binary, args)` rule per ecosystem this generation covers.
/// Git/C++/Docker/WSL aren't "toolchain versions" in the sense this table
/// means (no single canonical version command) — absent here on purpose,
/// not an oversight; `detect_toolchain_version` returns `None` for them.
const VERSION_COMMANDS: &[(ComponentKind, &str, &[&str])] = &[
    (ComponentKind::Rust, "rustc", &["--version"]),
    (ComponentKind::Node, "node", &["--version"]),
    (ComponentKind::Python, "python", &["--version"]),
    (ComponentKind::Go, "go", &["version"]),
    (ComponentKind::Java, "java", &["-version"]),
    (ComponentKind::DotNet, "dotnet", &["--version"]),
];

/// Best-effort actual-toolchain-version detection via the ecosystem's own
/// version command. `None` if the binary isn't on `PATH`, the process
/// can't be spawned, or `kind` has no entry in `VERSION_COMMANDS`.
pub fn detect_toolchain_version(kind: ComponentKind) -> Option<String> {
    let (_, bin, args) = VERSION_COMMANDS.iter().find(|(k, ..)| *k == kind)?;
    let output = Command::new(bin).args(*args).output().ok()?;
    // `java -version` writes to stderr, not stdout — documented Java
    // behavior, not a bug here. Checking both covers every ecosystem in
    // this table with one code path instead of a Java special case.
    let text = if !output.stdout.is_empty() {
        output.stdout
    } else {
        output.stderr
    };
    let text = String::from_utf8_lossy(&text);
    text.lines().next().map(str::trim).map(str::to_string)
}

/// Parse the workspace-declared toolchain-version requirement from the
/// same evidence file `discover()` already found for this component kind.
fn declared_version(kind: ComponentKind, root: &Path) -> Option<String> {
    match kind {
        ComponentKind::Rust => {
            let value: toml::Value = fs::read_to_string(root.join("Cargo.toml"))
                .ok()?
                .parse()
                .ok()?;
            value
                .get("package")?
                .get("rust-version")?
                .as_str()
                .map(str::to_string)
        }
        ComponentKind::Node => {
            let value: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(root.join("package.json")).ok()?).ok()?;
            value
                .get("engines")?
                .get("node")?
                .as_str()
                .map(str::to_string)
        }
        ComponentKind::Python => {
            // PEP 621's `project.requires-python` (the modern, tool-
            // agnostic standard). Older Poetry-style `tool.poetry.
            // dependencies.python` deliberately not read here — real
            // ecosystem, smaller slice first (see PLAN-GEN9.md).
            let value: toml::Value = fs::read_to_string(root.join("pyproject.toml"))
                .ok()?
                .parse()
                .ok()?;
            value
                .get("project")?
                .get("requires-python")?
                .as_str()
                .map(str::to_string)
        }
        ComponentKind::Go => {
            // Not TOML/JSON — `go.mod`'s own simple line-based format. A
            // line scan is the right-sized tool here, not a new
            // dependency for a format this small.
            let text = fs::read_to_string(root.join("go.mod")).ok()?;
            text.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("go ")
                    .map(|v| v.trim().to_string())
            })
        }
        _ => None,
    }
}

/// Which Node package manager's lockfile is actually present. Checked in
/// this order because a workspace can accumulate more than one lockfile
/// over time (a migration in progress); the more specific/modern tools are
/// checked first so a leftover `package-lock.json` from before a `pnpm`
/// migration doesn't win.
fn node_package_manager(root: &Path) -> Option<String> {
    const LOCKFILES: &[(&str, &str)] = &[
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lockb", "bun"),
        ("package-lock.json", "npm"),
    ];
    LOCKFILES
        .iter()
        .find(|(file, _)| root.join(file).is_file())
        .map(|(_, pm)| pm.to_string())
}

/// Extract the first `major.minor`-shaped numeric token from a free-form
/// version string — e.g. `"rustc 1.82.0 (...)"` → `"1.82"`,
/// `"go1.23.4"` → `"1.23"`, `">=18.0.0"` → `"18.0"`. Deliberately coarse
/// (major.minor only, no patch, no range operators) — see
/// `ToolchainStatus::matches`'s doc comment for why.
fn version_key(raw: &str) -> Option<String> {
    let start = raw.find(|c: char| c.is_ascii_digit())?;
    let rest = &raw[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    let parts: Vec<&str> = rest[..end]
        .split('.')
        .filter(|s| !s.is_empty())
        .take(2)
        .collect();
    (!parts.is_empty()).then(|| parts.join("."))
}

fn compute_matches(declared: Option<&str>, actual: Option<&str>) -> Option<bool> {
    Some(version_key(declared?)? == version_key(actual?)?)
}

/// Assemble a `ToolchainStatus` for every component in `graph` that
/// `VERSION_COMMANDS` actually has something to say about — the actual
/// GEN 9 "environment engine" entry point. Git/C++/Docker/WSL are silently
/// excluded here, not reported with a misleading `actual: None` ("not
/// found on PATH" would be wrong — they were never looked for, there's no
/// single canonical version command for them). A workspace with two
/// markers for the same ecosystem (e.g. both `pyproject.toml` and
/// `requirements.txt`, both mapping to `ComponentKind::Python` in
/// `discover()`'s `MARKERS` table) yields two entries here, same as
/// `discover()` itself already does for `orbit discover` — not
/// deduplicated, matching existing GEN 2 behavior rather than adding new
/// scope to fix it.
pub fn environment(graph: &WorkspaceGraph) -> Vec<ToolchainStatus> {
    graph
        .components
        .iter()
        .filter(|c| VERSION_COMMANDS.iter().any(|(k, ..)| *k == c.kind))
        .map(|c| {
            let declared = declared_version(c.kind, &graph.root);
            let actual = detect_toolchain_version(c.kind);
            let matches = compute_matches(declared.as_deref(), actual.as_deref());
            let package_manager = (c.kind == ComponentKind::Node)
                .then(|| node_package_manager(&graph.root))
                .flatten();
            ToolchainStatus {
                kind: c.kind,
                declared,
                actual,
                matches,
                package_manager,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Fresh temp dir per test so parallel `cargo test` threads don't collide.
    fn temp_dir(test: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("orbit-gen2-{test}-{}-{n}", std::process::id()));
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
        let git = graph
            .components
            .iter()
            .find(|c| c.kind == ComponentKind::Git)
            .unwrap();

        assert_eq!(git.detail.as_deref(), Some("main"));
    }

    #[test]
    fn git_commit_resolves_a_loose_branch_ref() {
        let dir = temp_dir("commit-loose");
        let git_dir = dir.join(".git");
        fs::create_dir_all(git_dir.join("refs").join("heads")).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            git_dir.join("refs").join("heads").join("main"),
            "abc123def456abc123def456abc123def456abc\n",
        )
        .unwrap();

        assert_eq!(
            git_commit(&dir).as_deref(),
            Some("abc123def456abc123def456abc123def456abc")
        );
    }

    #[test]
    fn git_commit_falls_back_to_packed_refs() {
        let dir = temp_dir("commit-packed");
        let git_dir = dir.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        // No loose refs/heads/main file — only packed-refs, the state after `git gc`.
        fs::write(git_dir.join("packed-refs"), "# pack-refs with: peeled fully-peeled sorted\ndeadbeefdeadbeefdeadbeefdeadbeefdeadbeef refs/heads/main\n").unwrap();

        assert_eq!(
            git_commit(&dir).as_deref(),
            Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef")
        );
    }

    #[test]
    fn git_commit_resolves_a_detached_head() {
        let dir = temp_dir("commit-detached");
        let git_dir = dir.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(
            git_dir.join("HEAD"),
            "1234567812345678123456781234567812345678\n",
        )
        .unwrap();

        assert_eq!(
            git_commit(&dir).as_deref(),
            Some("1234567812345678123456781234567812345678")
        );
    }

    #[test]
    fn git_commit_is_none_without_a_git_directory() {
        let dir = temp_dir("commit-none");
        assert_eq!(git_commit(&dir), None);
    }

    #[test]
    fn git_worktree_file_pointer_is_still_detected() {
        let dir = temp_dir("git-worktree");
        fs::write(dir.join(".git"), "gitdir: /elsewhere/.git/worktrees/foo\n").unwrap();

        let graph = discover(&dir).unwrap();

        assert!(graph
            .components
            .iter()
            .any(|c| c.kind == ComponentKind::Git));
    }

    #[test]
    fn sln_file_is_detected_as_dotnet() {
        let dir = temp_dir("dotnet");
        fs::write(dir.join("App.sln"), "").unwrap();

        let graph = discover(&dir).unwrap();

        assert!(graph
            .components
            .iter()
            .any(|c| c.kind == ComponentKind::DotNet));
    }

    #[test]
    fn wsl_path_prefix_is_parsed_for_distro_name() {
        assert_eq!(
            wsl_detail(Path::new(r"\\wsl$\Ubuntu\home\dev\project")),
            Some("Ubuntu".to_string())
        );
        assert_eq!(
            wsl_detail(Path::new(r"\\wsl.localhost\Debian\home\dev")),
            Some("Debian".to_string())
        );
    }

    #[test]
    fn wsl_distro_of_matches_real_distro_names_on_this_dev_machine() {
        // Ubuntu is really registered on this dev machine (`wsl --list
        // --verbose`), so this is a real name, not an arbitrary fixture.
        assert_eq!(
            wsl_distro_of(Path::new(r"\\wsl$\Ubuntu\home\dev")),
            Some("Ubuntu".to_string())
        );
        assert_eq!(
            wsl_distro_of(Path::new(r"C:\Users\dev\project")),
            None,
            "an ordinary Windows path has no WSL distro"
        );
    }

    #[test]
    fn ordinary_windows_path_has_no_wsl_detail() {
        assert_eq!(wsl_detail(Path::new(r"C:\Users\dev\project")), None);
    }

    #[test]
    fn version_key_extracts_major_minor_from_real_looking_strings() {
        assert_eq!(
            version_key("rustc 1.82.0 (f6e511eec 2024-10-15)").as_deref(),
            Some("1.82")
        );
        assert_eq!(
            version_key("go version go1.23.4 windows/amd64").as_deref(),
            Some("1.23")
        );
        assert_eq!(version_key(">=18.0.0").as_deref(), Some("18.0"));
        assert_eq!(version_key("v20.11.0").as_deref(), Some("20.11"));
        assert_eq!(version_key("no digits here"), None);
    }

    #[test]
    fn compute_matches_is_true_only_on_identical_major_minor() {
        assert_eq!(
            compute_matches(Some(">=18.0.0"), Some("v18.0.9")),
            Some(true)
        );
        assert_eq!(
            compute_matches(Some(">=18.0.0"), Some("v20.11.0")),
            Some(false)
        );
        assert_eq!(compute_matches(None, Some("v20.11.0")), None);
        assert_eq!(compute_matches(Some(">=18.0.0"), None), None);
    }

    #[test]
    fn detect_toolchain_version_finds_the_real_rustc_on_this_dev_machine() {
        // Not mocked: this whole workspace only builds because rustc is
        // really on PATH, so this is a real, always-true precondition to
        // assert against, not a flaky external dependency.
        let version = detect_toolchain_version(ComponentKind::Rust)
            .expect("rustc must be found on a machine that can build this workspace");
        assert!(
            version.starts_with("rustc"),
            "unexpected rustc --version output: {version}"
        );
        assert!(
            version_key(&version).is_some(),
            "rustc's own version string must contain an extractable version number"
        );
    }

    #[test]
    fn detect_toolchain_version_for_an_ecosystem_with_no_version_command_is_none() {
        assert_eq!(detect_toolchain_version(ComponentKind::Git), None);
        assert_eq!(detect_toolchain_version(ComponentKind::Docker), None);
    }

    #[test]
    fn declared_version_reads_cargo_tomls_rust_version_field() {
        let dir = temp_dir("declared-rust");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"x\"\nrust-version = \"1.75\"\n",
        )
        .unwrap();

        assert_eq!(
            declared_version(ComponentKind::Rust, &dir).as_deref(),
            Some("1.75")
        );
    }

    #[test]
    fn declared_version_reads_package_jsons_engines_node_field() {
        let dir = temp_dir("declared-node");
        fs::write(
            dir.join("package.json"),
            r#"{"name":"x","engines":{"node":">=18"}}"#,
        )
        .unwrap();

        assert_eq!(
            declared_version(ComponentKind::Node, &dir).as_deref(),
            Some(">=18")
        );
    }

    #[test]
    fn declared_version_reads_pyprojects_requires_python_field() {
        let dir = temp_dir("declared-python");
        fs::write(
            dir.join("pyproject.toml"),
            "[project]\nname = \"x\"\nrequires-python = \">=3.10\"\n",
        )
        .unwrap();

        assert_eq!(
            declared_version(ComponentKind::Python, &dir).as_deref(),
            Some(">=3.10")
        );
    }

    #[test]
    fn declared_version_reads_go_mods_go_directive_line() {
        let dir = temp_dir("declared-go");
        fs::write(dir.join("go.mod"), "module example.com/x\n\ngo 1.23\n").unwrap();

        assert_eq!(
            declared_version(ComponentKind::Go, &dir).as_deref(),
            Some("1.23")
        );
    }

    #[test]
    fn declared_version_missing_manifest_is_none_not_an_error() {
        let dir = temp_dir("declared-missing");
        assert_eq!(declared_version(ComponentKind::Rust, &dir), None);
    }

    #[test]
    fn node_package_manager_prefers_pnpm_over_a_leftover_npm_lockfile() {
        let dir = temp_dir("pm-pnpm");
        fs::write(dir.join("pnpm-lock.yaml"), "").unwrap();
        fs::write(dir.join("package-lock.json"), "").unwrap();

        assert_eq!(node_package_manager(&dir).as_deref(), Some("pnpm"));
    }

    #[test]
    fn node_package_manager_falls_back_to_npm() {
        let dir = temp_dir("pm-npm");
        fs::write(dir.join("package-lock.json"), "").unwrap();

        assert_eq!(node_package_manager(&dir).as_deref(), Some("npm"));
    }

    #[test]
    fn node_package_manager_with_no_lockfile_is_none() {
        let dir = temp_dir("pm-none");
        assert_eq!(node_package_manager(&dir), None);
    }

    #[test]
    fn environment_assembles_a_real_toolchain_status_for_a_rust_component() {
        let dir = temp_dir("env-rust");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"x\"\nrust-version = \"1.0\"\n",
        )
        .unwrap();
        let graph = discover(&dir).unwrap();

        let statuses = environment(&graph);

        let rust = statuses
            .iter()
            .find(|s| s.kind == ComponentKind::Rust)
            .unwrap();
        assert_eq!(rust.declared.as_deref(), Some("1.0"));
        assert!(
            rust.actual.is_some(),
            "this dev machine really has rustc installed"
        );
        // "1.0" vs a modern rustc is a real, correctly-reported mismatch —
        // not a bug in the test.
        assert_eq!(rust.matches, Some(false));
    }

    #[test]
    fn environment_excludes_components_with_no_version_command() {
        // A real bug caught by running the actual binary against this
        // repo: Git has no canonical "--version" concept `orbit env` should
        // report on, and showing it as `actual: not found on PATH` would
        // be a lie (nothing ever looked for it). Git/Docker markers here
        // must simply not produce a ToolchainStatus row at all.
        let dir = temp_dir("env-excludes-git");
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join("Dockerfile"), "FROM scratch\n").unwrap();
        let graph = discover(&dir).unwrap();

        let statuses = environment(&graph);

        assert!(!statuses.iter().any(|s| s.kind == ComponentKind::Git));
        assert!(!statuses.iter().any(|s| s.kind == ComponentKind::Docker));
    }
}
