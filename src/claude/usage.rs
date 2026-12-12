//! The plan's usage, as Claude Code's own `/usage` command prints it. `claude -p /usage` makes
//! no model call and costs nothing; it runs as the user, so their login never leaves Claude Code:
//! this module only reads the printed text, e.g.
//!
//!   Current session: 2% used · 3m of 5h · resets Dec 12, 1:59pm (Asia/Kolkata)
//!   Current week (all models): 43% used · day 3 of 7 · resets Dec 16, 1:29pm (Asia/Kolkata)
//!
//! The text is Claude Code's, not an API, so every part is optional: a line that doesn't parse
//! leaves its window empty (the screen shows "–") instead of guessing.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::state::{Usage, Window};
use crate::error::{Result, err};

const TIMEOUT: Duration = Duration::from_secs(45);
const MAX_OUT: u64 = 256 * 1024;
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// A reset time as printed: an optional date (month 0–11, day) and a time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct When {
    pub date: Option<(u32, u32)>,
    pub hour: u32,
    pub minute: u32,
}

/// Local calendar ↔ timestamps (the system time zone on the Pi; UTC in tests).
pub trait Calendar {
    /// (year, month 0–11, day) of a timestamp
    fn date(&self, ms: i64) -> (i32, u32, u32);
    /// the timestamp of a local date and time
    fn at(&self, year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<i64>;
}

/// The system's time zone (libc).
pub struct Local;

impl Calendar for Local {
    fn date(&self, ms: i64) -> (i32, u32, u32) {
        // SAFETY: localtime_r only writes into the struct we pass.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let t = (ms / 1000) as libc::time_t;
        unsafe {
            libc::localtime_r(&t, &mut tm);
        }
        (
            tm.tm_year + 1900,
            tm.tm_mon.max(0) as u32,
            tm.tm_mday.max(1) as u32,
        )
    }

    fn at(&self, year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<i64> {
        // SAFETY: a zeroed tm is valid input; mktime only reads and normalises it.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = year - 1900;
        tm.tm_mon = month as i32;
        tm.tm_mday = day as i32;
        tm.tm_hour = hour as i32;
        tm.tm_min = minute as i32;
        tm.tm_isdst = -1;
        let t = unsafe { libc::mktime(&mut tm) };
        (t != -1).then_some(t as i64 * 1000)
    }
}

/// "43% used" → 43.0 (0–100).
fn pct(line: &str) -> Option<f32> {
    let head = &line[..line.find("% used")?];
    let start = head
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map_or(0, |i| i + 1);
    head[start..]
        .parse::<f32>()
        .ok()
        .filter(|p| p.is_finite())
        .map(|p| p.clamp(0.0, 100.0))
}

/// "1:59pm" / "1pm" / "13:59" → (hour, minute).
fn time_of_day(tok: &str) -> Option<(u32, u32)> {
    let t = tok.to_ascii_lowercase();
    let (body, half) = match (t.strip_suffix("am"), t.strip_suffix("pm")) {
        (Some(b), _) => (b, Some(false)),
        (_, Some(b)) => (b, Some(true)),
        _ => (t.as_str(), None),
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None if half.is_some() => (body.parse::<u32>().ok()?, 0),
        None => return None,
    };
    if m > 59 {
        return None;
    }
    let h = match half {
        Some(pm) if (1..=12).contains(&h) => h % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if h < 24 => h,
        None => return None,
    };
    Some((h, m))
}

/// The part after "resets ", up to " (" (the zone name): "Dec 12, 1:59pm" → When.
pub fn reset(line: &str) -> Option<When> {
    let rest = &line[line.find("resets ")? + "resets ".len()..];
    let rest = rest.split(" (").next().unwrap_or(rest);
    let toks: Vec<&str> = rest
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    let mut date = None;
    for w in toks.windows(2) {
        let m = w[0].get(..3).map(str::to_ascii_lowercase);
        if let (Some(mi), Ok(d)) = (
            m.and_then(|m| MONTHS.iter().position(|x| *x == m)),
            w[1].parse::<u32>(),
        ) && (1..=31).contains(&d)
        {
            date = Some((mi as u32, d));
        }
    }
    let (hour, minute) = toks.iter().find_map(|t| time_of_day(t))?;
    Some(When { date, hour, minute })
}

/// When → a timestamp after (or just before) `now`: a date without a year is this year or the
/// next; a time without a date is today or tomorrow.
pub fn resolve(w: When, now_ms: i64, cal: &dyn Calendar) -> Option<i64> {
    let (y, mo, d) = cal.date(now_ms);
    match w.date {
        Some((m, day)) => {
            let t = cal.at(y, m, day, w.hour, w.minute)?;
            if t < now_ms - 2 * 86_400_000 {
                cal.at(y + 1, m, day, w.hour, w.minute)
            } else {
                Some(t)
            }
        }
        None => {
            let t = cal.at(y, mo, d, w.hour, w.minute)?;
            Some(t + if t < now_ms - 60_000 { 86_400_000 } else { 0 })
        }
    }
}

fn window(line: &str, now_ms: i64, cal: &dyn Calendar) -> Option<Window> {
    Some(Window {
        pct: pct(line)?,
        resets_at: reset(line).and_then(|w| resolve(w, now_ms, cal)),
    })
}

/// The two windows from `/usage`'s text.
pub fn parse(text: &str, now_ms: i64, cal: &dyn Calendar) -> Usage {
    let line = |prefix: &str| text.lines().map(str::trim).find(|l| l.starts_with(prefix));
    Usage {
        at: now_ms,
        session: line("Current session").and_then(|l| window(l, now_ms, cal)),
        week: line("Current week (all models)")
            .or_else(|| line("Current week"))
            .and_then(|l| window(l, now_ms, cal)),
    }
}

#[derive(serde::Deserialize)]
struct Printed {
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    result: String,
}

/// Runs `claude -p /usage --output-format json` (killed after 45 s) and returns its text.
pub fn fetch(bin: &Path, workdir: &Path) -> Result<String> {
    let mut child = Command::new(bin)
        .args(["-p", "/usage", "--output-format", "json"])
        .current_dir(workdir)
        .env("DISABLE_AUTOUPDATER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| err(format!("{}: {e}", bin.display())))?;
    let out = child
        .stdout
        .take()
        .ok_or_else(|| err("claude: no output pipe"))?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.take(MAX_OUT).read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err("claude -p /usage: no answer in 45 s"));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let buf = reader
        .join()
        .map_err(|_| err("claude -p /usage: reader failed"))?;
    if !status.success() {
        return Err(err(format!("claude -p /usage: {status}")));
    }
    let p: Printed = serde_json::from_slice(&buf)?;
    if p.is_error {
        return Err(err("claude -p /usage: reported an error"));
    }
    Ok(p.result)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// UTC calendar (days from civil, Howard Hinnant's algorithm).
    pub struct Utc;
    impl Calendar for Utc {
        fn date(&self, ms: i64) -> (i32, u32, u32) {
            let z = ms.div_euclid(86_400_000) + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
            let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
            let y = (yoe + era * 400) as i32 + (m <= 2) as i32;
            (y, m - 1, d)
        }
        fn at(&self, year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<i64> {
            let m = month as i64 + 1;
            let y = year as i64 - (m <= 2) as i64;
            let era = y.div_euclid(400);
            let yoe = y - era * 400;
            let mp = if m > 2 { m - 3 } else { m + 9 };
            let doy = (153 * mp + 2) / 5 + day as i64 - 1;
            let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
            let days = era * 146_097 + doe - 719_468;
            Some(((days * 24 + hour as i64) * 60 + minute as i64) * 60_000)
        }
    }

    const TEXT: &str = "You are currently using your subscription to power your Claude Code usage\n\n\
        Current session: 2% used · 3m of 5h · resets Dec 12, 1:59pm (Asia/Kolkata)\n\
        Current week (all models): 43% used · day 3 of 7 · resets Dec 16, 1:29pm (Asia/Kolkata)\n\n\
        What's contributing to your usage?\n  67%  Start fresh when you switch tasks";

    #[test]
    fn utc_calendar_is_right() {
        let t = Utc.at(2026, 11, 12, 8, 30).unwrap();
        assert_eq!(Utc.date(t), (2026, 11, 12));
        assert_eq!(Utc.at(1970, 0, 1, 0, 0), Some(0));
    }

    #[test]
    fn parses_real_output() {
        let now = Utc.at(2026, 11, 12, 9, 3).unwrap();
        let u = parse(TEXT, now, &Utc);
        let s = u.session.unwrap();
        assert_eq!(s.pct, 2.0);
        assert_eq!(s.resets_at, Utc.at(2026, 11, 12, 13, 59));
        let w = u.week.unwrap();
        assert_eq!(w.pct, 43.0);
        assert_eq!(w.resets_at, Utc.at(2026, 11, 16, 13, 29));
        assert_eq!(u.at, now);
    }

    #[test]
    fn times_and_years() {
        assert_eq!(time_of_day("12:05am"), Some((0, 5)));
        assert_eq!(time_of_day("12pm"), Some((12, 0)));
        assert_eq!(time_of_day("1:59PM"), Some((13, 59)));
        assert_eq!(time_of_day("13:59"), Some((13, 59)));
        assert_eq!(time_of_day("13pm"), None);
        assert_eq!(time_of_day("Dec"), None);
        // a reset in early January, read in late December: next year
        let now = Utc.at(2026, 11, 30, 10, 0).unwrap();
        let w = reset("resets Jan 2, 9am (UTC)").unwrap();
        assert_eq!(resolve(w, now, &Utc), Utc.at(2027, 0, 2, 9, 0));
        // a time only: today, or tomorrow once it has passed
        let w = reset("resets 9am").unwrap();
        assert_eq!(resolve(w, now, &Utc), Utc.at(2026, 11, 31, 9, 0));
    }

    #[test]
    fn odd_text_leaves_windows_empty() {
        let u = parse("Current session: lots used\nnothing else", 0, &Utc);
        assert_eq!((u.session, u.week), (None, None));
        let u = parse("Current session: 150% used · resets soon", 0, &Utc);
        assert_eq!(
            u.session,
            Some(Window {
                pct: 100.0,
                resets_at: None
            })
        );
        assert_eq!(pct("Current week: 7.5% used"), Some(7.5));
    }
}
