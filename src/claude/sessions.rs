//! Which Claude Code sessions are working: Claude Code keeps one small JSON file per running
//! session (`<pid>.json`) whose `status` is "busy" while it works and "idle" while it waits,
//! so an open but quiet Remote Control session doesn't count.
//!
//! Only files named `<digits>.json` are opened (the same folder holds other per-session files
//! that are never read), each at most 64 KiB, never through a link. A file whose process is gone
//! (or whose pid now belongs to another process) is stale and ignored.

use serde::Deserialize;
use std::path::Path;

use super::state::Session;

const MAX_BYTES: u64 = 64 * 1024;
/// A project name longer than this is cut (the screen cuts it again to fit).
const MAX_NAME: usize = 40;

#[derive(Debug, Deserialize)]
struct Raw {
    pid: i64,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default, rename = "procStart")]
    proc_start: Option<String>,
    #[serde(default, rename = "startedAt")]
    started_at: Option<i64>,
}

/// The pid in a file name `<digits>.json`, else None (anything else is never opened).
pub fn pid_of(name: &str) -> Option<i64> {
    let digits = name.strip_suffix(".json")?;
    if digits.is_empty() || digits.len() > 10 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|p| *p > 0)
}

/// Field 22 of /proc/PID/stat (start time in clock ticks), read after the command's ")".
pub fn start_ticks(stat: &str) -> Option<&str> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)
}

/// A folder name safe to show: the last path part, printable, at most MAX_NAME characters.
pub fn project_name(cwd: &str) -> String {
    let last = cwd.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let clean: String = last
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    if clean.trim().is_empty() {
        "session".into()
    } else {
        clean
    }
}

/// One file's verdict. `stat` is /proc/PID/stat of its pid (None: no such process).
/// Some((started, name)) when the session is working.
fn working(text: &str, file_pid: i64, stat: Option<&str>) -> Option<(i64, String)> {
    let raw: Raw = serde_json::from_str(text).ok()?;
    if raw.pid != file_pid || raw.status.as_deref() != Some("busy") {
        return None;
    }
    let stat = stat?;
    if let Some(want) = raw.proc_start.as_deref()
        && start_ticks(stat) != Some(want)
    {
        return None; // the pid was reused by another process
    }
    Some((
        raw.started_at.unwrap_or(0),
        project_name(raw.cwd.as_deref().unwrap_or("")),
    ))
}

/// The working sessions in `dir`, oldest first. A missing folder is simply none.
pub fn scan(dir: &Path) -> Vec<Session> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut found: Vec<(i64, i64, String)> = vec![];
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(pid_of) else {
            continue;
        };
        let path = e.path();
        // symlink_metadata: a link is never followed
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_BYTES {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok();
        if let Some((started, name)) = working(&text, pid, stat.as_deref()) {
            found.push((started, pid, name));
        }
    }
    found.sort();
    found
        .into_iter()
        .map(|(_, _, project)| Session { project })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // /proc/PID/stat of a process whose name has spaces and a ")" in it; start time 5676903
    const STAT: &str = "150876 (claude (x) y) S 1 150876 150876 0 -1 4194560 1 0 0 0 5 3 0 0 \
                        20 0 11 0 5676903 1000 100 18446744073709551615";

    #[test]
    fn only_numbered_json_files() {
        assert_eq!(pid_of("150876.json"), Some(150876));
        assert_eq!(pid_of("0.json"), None);
        assert_eq!(pid_of("150876.abc.json"), None);
        assert_eq!(pid_of("150876.json.tmp"), None);
        assert_eq!(pid_of(".json"), None);
        assert_eq!(pid_of("150876"), None);
        assert_eq!(pid_of("99999999999.json"), None);
    }

    #[test]
    fn start_time_from_stat() {
        assert_eq!(start_ticks(STAT), Some("5676903"));
        assert_eq!(start_ticks("garbage"), None);
    }

    #[test]
    fn busy_alive_sessions_only() {
        let busy = r#"{"pid":150876,"status":"busy","cwd":"/home/u/projects/pios","procStart":"5676903","startedAt":5}"#;
        assert_eq!(working(busy, 150876, Some(STAT)), Some((5, "pios".into())));
        // idle (an open Remote Control session waiting for a prompt)
        let idle = busy.replace("busy", "idle");
        assert_eq!(working(&idle, 150876, Some(STAT)), None);
        // the process is gone, or the pid now belongs to something else
        assert_eq!(working(busy, 150876, None), None);
        let reused = STAT.replace("5676903", "9999999");
        assert_eq!(working(busy, 150876, Some(&reused)), None);
        // a file whose pid doesn't match its name
        assert_eq!(working(busy, 42, Some(STAT)), None);
        assert_eq!(working("{", 150876, Some(STAT)), None);
    }

    #[test]
    fn project_names_are_tame() {
        assert_eq!(project_name("/home/u/projects/pios/"), "pios");
        assert_eq!(project_name("/"), "session");
        assert_eq!(project_name("/tmp/a\u{1b}[31mb"), "a[31mb");
        assert_eq!(project_name(&"x".repeat(100)).len(), MAX_NAME);
    }
}
