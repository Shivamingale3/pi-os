//! What `pios claude-watch` hands the screen: a small JSON file on tmpfs, rewritten every few
//! seconds. Only working sessions are listed, by project folder name; no prompts, no paths.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Where the watcher writes and the screen reads (the watcher's RuntimeDirectory).
pub const STATE_FILE: &str = "/run/pios-claude/state.json";
/// The screen touches this while the screensaver shows; it holds the usage refresh in seconds.
pub const WANT_FILE: &str = "/run/pios-ui/claude-want";
/// Older than this, the watcher isn't running: no screensaver.
pub const STALE_MS: i64 = 30_000;
/// The state file is a few hundred bytes; anything bigger isn't ours.
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// when the watcher wrote this (ms since the epoch)
    pub at: i64,
    /// sessions working right now (oldest first)
    pub sessions: Vec<Session>,
    /// the plan's usage windows, from the last `/usage` read (kept while idle)
    pub usage: Option<Usage>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// the session's folder name, e.g. "pios"
    pub project: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// when it was read
    pub at: i64,
    /// the 5-hour window
    pub session: Option<Window>,
    /// the 7-day window (all models)
    pub week: Option<Window>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// share used, 0–100
    pub pct: f32,
    /// when the window resets (ms since the epoch)
    pub resets_at: Option<i64>,
}

impl State {
    /// How many sessions are working (0 while the watcher is silent).
    pub fn working(&self) -> usize {
        self.sessions.len()
    }
}

/// Reads the watcher's file. None: missing, unreadable, too big, malformed, or stale.
pub fn read(path: &Path, now_ms: i64) -> Option<State> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let s: State = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    (now_ms - s.at < STALE_MS && s.at <= now_ms + STALE_MS).then_some(s)
}

/// Writes the file whole (temp file + rename), world-readable: the screen runs as another user.
pub fn write(path: &Path, s: &State) -> crate::error::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(s)?)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_staleness() {
        let dir = std::env::temp_dir().join(format!("pios-claude-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        let s = State {
            at: 1_000_000,
            sessions: vec![Session {
                project: "pios".into(),
            }],
            usage: Some(Usage {
                at: 999_000,
                session: Some(Window {
                    pct: 2.0,
                    resets_at: Some(2_000_000),
                }),
                week: None,
            }),
        };
        write(&path, &s).unwrap();
        assert_eq!(read(&path, 1_000_500), Some(s.clone()));
        assert_eq!(s.working(), 1);
        assert_eq!(read(&path, 1_000_000 + STALE_MS), None, "watcher gone");
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(read(&path, 1_000_500), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
