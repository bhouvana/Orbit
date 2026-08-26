//! Workspace identity (directive §6/§13): the minimal notion of "this
//! directory is a workspace" that later generations build the graph on top
//! of. GEN 1 only needs identity to exist and be stable — discovery
//! (recognizing Git/Node/Rust/etc.) is GEN 2.

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
}

impl Workspace {
    /// Identify the workspace rooted at `path`.
    ///
    /// Identity is the canonicalized absolute path: two references to the
    /// same directory (relative, with `.`/`..` components, via a symlink)
    /// resolve to the same id. Fails if the path doesn't exist — an
    /// unidentifiable workspace is an error, not a made-up id.
    // ponytail: no content-based fingerprint (git remote, lockfile hash) —
    // path identity is enough until GEN 2 needs to tell a workspace apart
    // from a bare directory, or track a workspace across a rename/move.
    pub fn identify(path: &Path) -> io::Result<Workspace> {
        Ok(Workspace {
            root: path.canonicalize()?,
        })
    }

    pub fn id(&self) -> String {
        self.root.display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_is_stable_across_equivalent_path_spellings() {
        let dir = std::env::temp_dir();
        let a = Workspace::identify(&dir).unwrap();
        let dotted = dir.join(".");
        let b = Workspace::identify(&dotted).unwrap();
        assert_eq!(a.id(), b.id());
    }

    #[test]
    fn identify_fails_for_a_path_that_does_not_exist() {
        let missing = std::env::temp_dir().join("orbit-gen1-does-not-exist-8f3c1a");
        assert!(Workspace::identify(&missing).is_err());
    }
}
