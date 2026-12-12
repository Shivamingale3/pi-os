//! The screen's side of `pios claude-watch`: reads its state file every 2 s (a few hundred
//! bytes on tmpfs) and, while the screensaver shows, touches the request file that tells the
//! watcher to keep the plan's usage fresh. Nothing here talks to the network or to Claude Code.
//! Claude Code reports "idle" for a moment between the steps of one task: the sessions seen last
//! stay for Settings → Screensaver → Keep after work, so the screensaver doesn't flicker away.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::app::App;
use super::saver_prefs::Kind;
use crate::claude::state::Session;

const READ_EVERY: Duration = Duration::from_secs(2);
/// The watcher forgets a request after 90 s; renew it well before.
const WANT_EVERY: Duration = Duration::from_secs(30);

pub struct ClaudeLink {
    state: PathBuf,
    want: PathBuf,
    read_at: Option<Instant>,
    wanted_at: Option<Instant>,
    warned: bool,
    /// when a session was last seen working, and which ones
    held: Option<(Instant, Vec<Session>)>,
}

impl ClaudeLink {
    pub fn new(state: PathBuf, want: PathBuf) -> ClaudeLink {
        ClaudeLink {
            state,
            want,
            read_at: None,
            wanted_at: None,
            warned: false,
            held: None,
        }
    }

    /// Refreshes `app.claude` (at most every 2 s); within Keep after work of the last working
    /// moment, the sessions seen then still count as working.
    pub fn poll(&mut self, app: &mut App, now: Instant) {
        if self.read_at.is_some_and(|t| now - t < READ_EVERY) {
            return;
        }
        self.read_at = Some(now);
        let mut state = crate::claude::state::read(&self.state, crate::types::now_ms());
        if let Some(s) = state.as_mut() {
            if s.working() > 0 {
                self.held = Some((now, s.sessions.clone()));
            } else if let Some((at, sessions)) = &self.held
                && now - *at < app.prefs.saver.keep()
            {
                s.sessions = sessions.clone();
            }
        }
        app.claude = state;
    }

    /// While the screensaver shows: ask for usage every `every` (renewed every 30 s).
    pub fn want(&mut self, every: Duration, now: Instant) {
        if self.wanted_at.is_some_and(|t| now - t < WANT_EVERY) {
            return;
        }
        self.wanted_at = Some(now);
        if let Err(e) = std::fs::write(&self.want, format!("{}\n", every.as_secs()))
            && !self.warned
        {
            eprintln!(
                "pios ui: {}: {e} (usage stays as last read)",
                self.want.display()
            );
            self.warned = true;
        }
    }

    /// The next `want` writes at once (the screensaver just opened).
    pub fn renew(&mut self) {
        self.wanted_at = None;
    }
}

/// The Claude screensaver is chosen and a session is working.
pub fn claude_working(app: &App) -> bool {
    app.prefs.saver.kind == Kind::Claude && app.claude.as_ref().is_some_and(|s| s.working() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::state::{self, Session, State};

    #[test]
    fn reads_the_watcher_and_asks_for_usage() {
        let dir = std::env::temp_dir().join(format!("pios-saver-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (sp, wp) = (dir.join("state.json"), dir.join("want"));
        let mut link = ClaudeLink::new(sp.clone(), wp.clone());
        let mut app = App::live();
        let now = Instant::now();
        link.poll(&mut app, now);
        assert!(app.claude.is_none() && !claude_working(&app), "no watcher");

        let s = State {
            at: crate::types::now_ms(),
            sessions: vec![Session {
                project: "pios".into(),
            }],
            usage: None,
        };
        state::write(&sp, &s).unwrap();
        link.poll(&mut app, now + Duration::from_secs(1));
        assert!(app.claude.is_none(), "read at most every 2 s");
        link.poll(&mut app, now + READ_EVERY);
        assert!(claude_working(&app));
        // a pause between steps: still working for Keep after work (1 min), then not
        state::write(
            &sp,
            &State {
                sessions: vec![],
                ..s.clone()
            },
        )
        .unwrap();
        link.poll(&mut app, now + READ_EVERY * 2);
        assert!(claude_working(&app), "kept through a pause");
        link.poll(&mut app, now + READ_EVERY + Duration::from_secs(61));
        assert!(!claude_working(&app), "the work ended");
        state::write(&sp, &s).unwrap();
        link.poll(&mut app, now + Duration::from_secs(70));
        assert!(claude_working(&app));
        app.prefs.saver.kind = Kind::Off;
        assert!(!claude_working(&app), "turned off in Settings");

        link.want(Duration::from_secs(120), now);
        assert_eq!(std::fs::read_to_string(&wp).unwrap(), "120\n");
        std::fs::write(&wp, "x").unwrap();
        link.want(Duration::from_secs(120), now + Duration::from_secs(5));
        assert_eq!(
            std::fs::read_to_string(&wp).unwrap(),
            "x",
            "renewed every 30 s"
        );
        link.renew();
        link.want(Duration::from_secs(60), now + Duration::from_secs(6));
        assert_eq!(std::fs::read_to_string(&wp).unwrap(), "60\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
