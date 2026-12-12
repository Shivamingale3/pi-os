//! `pios claude-watch`: tells the screen when Claude Code is working on this machine, and the
//! plan's usage while the screensaver shows it. Runs as the user who runs Claude Code
//! (`pios-claude@USER.service`), because both come from that user's Claude Code:
//!
//!   every 5 s       which sessions are working (sessions.rs: Claude Code's own per-session files)
//!   while wanted    `claude -p /usage` every N minutes (usage.rs), only while sessions work and
//!                   the screen says the screensaver is showing (it touches WANT_FILE with N)
//!   always          /run/pios-claude/state.json for the screen (state.rs)
//!
//! Environment (all optional; defaults suit the unit):
//!   PIOS_CLAUDE_SESSIONS  Claude Code's sessions folder   (default $HOME/.claude/sessions)
//!   PIOS_CLAUDE_BIN       the claude command               (default $HOME/.local/bin/claude)
//!   PIOS_CLAUDE_STATE     the file the screen reads        (default /run/pios-claude/state.json)
//!   PIOS_CLAUDE_WANT      the screen's request             (default /run/pios-ui/claude-want)
//!   PIOS_CLAUDE_WORKDIR   where `claude -p` runs           (default $STATE_DIRECTORY, else /tmp)

pub mod sessions;
pub mod state;
pub mod usage;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::error::{Result, err};
use crate::signals;
use crate::types::now_ms;
use state::State;

const EVERY: Duration = Duration::from_secs(5);
/// Never ask `/usage` more often than this, whatever the screen wants.
const MIN_USAGE_GAP: Duration = Duration::from_secs(60);
/// A request older than this is forgotten (the screensaver closed, or the screen stopped).
const WANT_FRESH: Duration = Duration::from_secs(90);

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The screen's request: the usage refresh it wants, if it asked recently (60 s – 1 h).
pub fn wanted(path: &Path, now: SystemTime) -> Option<Duration> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 32 {
        return None;
    }
    let age = now
        .duration_since(meta.modified().ok()?)
        .unwrap_or_default();
    if age > WANT_FRESH {
        return None;
    }
    let secs: u64 = std::fs::read_to_string(path).ok()?.trim().parse().ok()?;
    (60..=3600)
        .contains(&secs)
        .then_some(Duration::from_secs(secs))
}

pub fn run() -> Result<()> {
    signals::install();
    let home = env_path("HOME").ok_or_else(|| err("HOME is not set"))?;
    let sessions_dir =
        env_path("PIOS_CLAUDE_SESSIONS").unwrap_or_else(|| home.join(".claude/sessions"));
    let bin = env_path("PIOS_CLAUDE_BIN").unwrap_or_else(|| home.join(".local/bin/claude"));
    let out = env_path("PIOS_CLAUDE_STATE").unwrap_or_else(|| PathBuf::from(state::STATE_FILE));
    let want = env_path("PIOS_CLAUDE_WANT").unwrap_or_else(|| PathBuf::from(state::WANT_FILE));
    let workdir = env_path("PIOS_CLAUDE_WORKDIR")
        .or_else(|| env_path("STATE_DIRECTORY"))
        .unwrap_or_else(std::env::temp_dir);
    eprintln!(
        "pios claude-watch: sessions in {}, state to {}",
        sessions_dir.display(),
        out.display()
    );

    let mut usage: Option<state::Usage> = None;
    let mut asked: Option<Instant> = None;
    let mut last_error: Option<String> = None;
    while !signals::stopping() {
        let started = Instant::now();
        let sessions = sessions::scan(&sessions_dir);
        if let Some(every) = wanted(&want, SystemTime::now())
            && !sessions.is_empty()
            && asked.is_none_or(|t| t.elapsed() >= every.max(MIN_USAGE_GAP))
        {
            asked = Some(Instant::now());
            match usage::fetch(&bin, &workdir) {
                Ok(text) => {
                    usage = Some(usage::parse(&text, now_ms(), &usage::Local));
                    last_error = None;
                }
                Err(e) => {
                    // said once, not every minute
                    if last_error.as_deref() != Some(e.0.as_str()) {
                        eprintln!("pios claude-watch: {e}");
                    }
                    last_error = Some(e.0);
                }
            }
        }
        let s = State {
            at: now_ms(),
            sessions,
            usage: usage.clone(),
        };
        if let Err(e) = state::write(&out, &s) {
            eprintln!("pios claude-watch: {}: {e}", out.display());
        }
        signals::sleep_until(started + EVERY);
    }
    let _ = std::fs::remove_file(&out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_fresh_and_in_range() {
        let dir = std::env::temp_dir().join(format!("pios-claude-want-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("want");
        let now = SystemTime::now();
        assert_eq!(wanted(&p, now), None, "no file");
        std::fs::write(&p, "120\n").unwrap();
        assert_eq!(wanted(&p, now), Some(Duration::from_secs(120)));
        assert_eq!(wanted(&p, now + Duration::from_secs(200)), None, "old");
        std::fs::write(&p, "5").unwrap();
        assert_eq!(wanted(&p, now), None, "too often");
        std::fs::write(&p, "soon").unwrap();
        assert_eq!(wanted(&p, now), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
