//! Orbit Core configuration (directive §6/§14 "configuration"). GEN 1 only
//! needs a place for config to live and a load path that can't corrupt Core
//! on a missing file — the actual settings grow with later generations.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default = "default_log_level")]
    pub log_level: String,
    /// Max events the in-process event bus (GEN 4) holds before evicting the
    /// oldest — see `orbit_events::EventBus` and ADR-011.
    #[serde(default = "default_event_buffer_capacity")]
    pub event_buffer_capacity: usize,
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_event_buffer_capacity() -> usize {
    1024
}

impl Default for Config {
    fn default() -> Self {
        Config {
            log_level: default_log_level(),
            event_buffer_capacity: default_event_buffer_capacity(),
        }
    }
}

impl Config {
    /// `%LOCALAPPDATA%\Orbit\config.toml`. Falls back to `./orbit.toml` when
    /// `LOCALAPPDATA` isn't set (non-Windows dev/test runs of this crate).
    pub fn default_path() -> PathBuf {
        match std::env::var("LOCALAPPDATA") {
            Ok(dir) => PathBuf::from(dir).join("Orbit").join("config.toml"),
            Err(_) => PathBuf::from("orbit.toml"),
        }
    }

    /// Load config from `path`. A missing file is not an error — it means
    /// "use defaults." A file that exists but doesn't parse is an error:
    /// Core should refuse to guess at a corrupted config.
    pub fn load_or_default(path: &Path) -> io::Result<Config> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_yields_defaults() {
        let missing = std::env::temp_dir().join("orbit-gen1-no-such-config-8f3c1a.toml");
        let cfg = Config::load_or_default(&missing).unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn malformed_file_is_an_error_not_a_silent_default() {
        let path = std::env::temp_dir().join("orbit-gen1-bad-config-8f3c1a.toml");
        std::fs::write(&path, "this is not valid toml {{{").unwrap();
        let result = Config::load_or_default(&path);
        std::fs::remove_file(&path).ok();
        assert!(result.is_err());
    }

    #[test]
    fn valid_file_overrides_defaults() {
        let path = std::env::temp_dir().join("orbit-gen1-good-config-8f3c1a.toml");
        std::fs::write(&path, "log_level = \"debug\"\n").unwrap();
        let cfg = Config::load_or_default(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(cfg.log_level, "debug");
    }
}
