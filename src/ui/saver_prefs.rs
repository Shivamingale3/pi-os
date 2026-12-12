//! Settings → Screensaver: which screensaver (Off, Claude; more kinds can join the list),
//! how long without a touch before it starts, how long it stays after the work pauses, and how
//! often the Claude one reads usage.
//! Saved with the other screen settings (prefs.rs), as `saver*` lines.

/// "Start after" steps, minutes without a touch (0 = "Now": as soon as Claude works).
pub const AFTER: [u32; 6] = [0, 1, 2, 5, 10, 15];
/// With "Now", after a touch during the work: back after this long without one (a tap must
/// leave the panel usable, not bring the screensaver straight back).
pub const NOW_AFTER_TOUCH: std::time::Duration = std::time::Duration::from_secs(60);
/// "Usage refresh" steps, minutes (only while the Claude screensaver shows).
pub const USAGE_EVERY: [u32; 4] = [1, 2, 5, 10];
/// "Keep after work" steps, seconds: Claude Code goes idle for a moment between steps of one
/// task; the screensaver (and the ring's beat) stays that long after the last working moment.
pub const KEEP: [u32; 6] = [0, 30, 60, 120, 300, 600];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Off,
    /// Claude Code mascots + plan usage, only while a session is working
    Claude,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Off, Kind::Claude];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Off => "Off",
            Kind::Claude => "Claude",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Kind::Off => "off",
            Kind::Claude => "claude",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaverPrefs {
    pub kind: Kind,
    /// index into AFTER
    pub after: usize,
    /// index into USAGE_EVERY
    pub usage_every: usize,
    /// index into KEEP
    pub keep: usize,
}

impl Default for SaverPrefs {
    fn default() -> Self {
        SaverPrefs {
            kind: Kind::Claude,
            after: 2,       // 2 min
            usage_every: 1, // 2 min
            keep: 2,        // 1 min
        }
    }
}

/// One change from a tap on the Screensaver screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Kind(u8),
    After(i8),
    UsageEvery(i8),
    Keep(i8),
}

fn step(i: usize, d: i8, len: usize) -> usize {
    (i as i64 + d as i64).clamp(0, len as i64 - 1) as usize
}

impl SaverPrefs {
    pub fn apply(&mut self, c: Change) {
        match c {
            Change::Kind(i) => self.kind = Kind::ALL[(i as usize).min(Kind::ALL.len() - 1)],
            Change::After(d) => self.after = step(self.after, d, AFTER.len()),
            Change::UsageEvery(d) => {
                self.usage_every = step(self.usage_every, d, USAGE_EVERY.len())
            }
            Change::Keep(d) => self.keep = step(self.keep, d, KEEP.len()),
        }
    }

    pub fn after(&self) -> std::time::Duration {
        std::time::Duration::from_secs(AFTER[self.after.min(AFTER.len() - 1)] as u64 * 60)
    }

    pub fn usage_every(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            USAGE_EVERY[self.usage_every.min(USAGE_EVERY.len() - 1)] as u64 * 60,
        )
    }

    /// How long without a touch before the screensaver starts; `touched` = there was a touch
    /// since this stretch of work began.
    pub fn wait(&self, touched: bool) -> std::time::Duration {
        let after = self.after();
        if after.is_zero() && touched {
            NOW_AFTER_TOUCH
        } else {
            after
        }
    }

    pub fn keep(&self) -> std::time::Duration {
        std::time::Duration::from_secs(KEEP[self.keep.min(KEEP.len() - 1)] as u64)
    }

    pub fn keep_label(&self) -> String {
        match KEEP[self.keep.min(KEEP.len() - 1)] {
            0 => "Off".into(),
            s if s < 60 => format!("{s} s"),
            s => format!("{} min", s / 60),
        }
    }

    pub fn after_label(&self) -> String {
        match AFTER[self.after.min(AFTER.len() - 1)] {
            0 => "Now".into(),
            m => format!("{m} min"),
        }
    }

    pub fn usage_label(&self) -> String {
        format!(
            "{} min",
            USAGE_EVERY[self.usage_every.min(USAGE_EVERY.len() - 1)]
        )
    }

    pub fn to_text(self) -> String {
        format!(
            "saver={}\nsaver_after={}\nsaver_usage={}\nsaver_keep={}\n",
            self.kind.key(),
            self.after,
            self.usage_every,
            self.keep
        )
    }

    /// One `key=value` line; false if it isn't a screensaver line (or a bad value: kept default).
    pub fn parse_line(&mut self, k: &str, v: &str) -> bool {
        let n = v.parse::<usize>().ok();
        match k {
            "saver" => {
                if let Some(kind) = Kind::ALL.into_iter().find(|x| x.key() == v) {
                    self.kind = kind;
                }
            }
            "saver_after" => {
                if let Some(i) = n.filter(|i| *i < AFTER.len()) {
                    self.after = i;
                }
            }
            "saver_usage" => {
                if let Some(i) = n.filter(|i| *i < USAGE_EVERY.len()) {
                    self.usage_every = i;
                }
            }
            "saver_keep" => {
                if let Some(i) = n.filter(|i| *i < KEEP.len()) {
                    self.keep = i;
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_labels_and_lines() {
        let mut p = SaverPrefs::default();
        assert_eq!(
            (p.after_label(), p.usage_label()),
            ("2 min".into(), "2 min".into())
        );
        for _ in 0..9 {
            p.apply(Change::After(1));
            p.apply(Change::UsageEvery(-1));
        }
        assert_eq!(p.after(), std::time::Duration::from_secs(15 * 60));
        assert_eq!(p.usage_every(), std::time::Duration::from_secs(60));
        assert_eq!(p.keep_label(), "1 min");
        let mut now = SaverPrefs::default();
        now.apply(Change::After(-5));
        assert_eq!(now.after_label(), "Now");
        assert!(now.wait(false).is_zero(), "at once when the work starts");
        assert_eq!(
            now.wait(true),
            NOW_AFTER_TOUCH,
            "a tap keeps the panel usable"
        );
        assert_eq!(p.wait(true), p.after());
        let mut long = SaverPrefs::default();
        long.apply(Change::Keep(9));
        assert_eq!(
            (long.keep_label(), long.keep().as_secs()),
            ("10 min".into(), 600)
        );
        p.apply(Change::Keep(-1));
        assert_eq!((p.keep_label(), p.keep().as_secs()), ("30 s".into(), 30));
        p.apply(Change::Keep(-5));
        assert_eq!((p.keep_label(), p.keep().as_secs()), ("Off".into(), 0));
        p.apply(Change::Keep(1));
        p.apply(Change::Kind(0));
        assert_eq!(p.kind, Kind::Off);
        p.apply(Change::Kind(9));
        assert_eq!(p.kind, Kind::Claude);

        let mut q = SaverPrefs::default();
        for line in p.to_text().lines() {
            let (k, v) = line.split_once('=').unwrap();
            assert!(q.parse_line(k, v));
        }
        assert_eq!(q, p);
        let mut d = SaverPrefs::default();
        assert!(d.parse_line("saver_after", "99"));
        assert!(d.parse_line("saver", "disco"));
        assert!(!d.parse_line("clock", "24"));
        assert_eq!(d, SaverPrefs::default());
    }
}
