//! `pios ui`: draws the screens from the agent's API. For now Home only.
//!
//!   pios ui --fb /dev/fb0 [--touch DEV]  the real panel (pios-ui.service); see panel.rs
//!   pios ui --png FILE           one frame from the running agent
//!   pios ui --preview [--scale N] live window, mouse click = tap (laptop builds with `--features preview`)
//!   pios ui --sample NAME ...    draw a built-in example instead (good, attention, down, waiting, worst)
//!   pios ui --check ...          print any spacing-rule violation and exit 1 if there is one
//!
//! Panel settings (environment): PIOS_TOUCH_MATRIX (libinput calibration, 6 numbers),
//! PIOS_BACKLIGHT (sysfs brightness file). Screen-off and night times are in Settings → Display / Night.
//! Screensaver: PIOS_CLAUDE_STATE / PIOS_CLAUDE_WANT (`pios claude-watch`'s files),
//! PIOS_UI_MASCOTS (a folder of mascot GIFs on the Pi; none ship with PiOS).

pub mod app;
pub mod canvas;
pub mod fb;
pub mod home;
pub mod layout;
pub mod panel;
pub mod prefs;
pub mod ring;
pub mod samples;
pub mod saver;
pub mod saver_link;
pub mod saver_prefs;
pub mod screens;
pub mod sprite;
pub mod theme;
pub mod touch;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::error::{Result, err};
use crate::types::Snapshot;
use canvas::Fonts;
use home::{Data, OpenIncident};

const API_TIMEOUT: Duration = Duration::from_secs(2);

/// A path from the environment, else `default`.
fn env_or(name: &str, default: &str) -> PathBuf {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(default), PathBuf::from)
}

/// (time "12:04 PM", date "Wed 18 Nov") in local time.
pub fn local_now() -> (String, String) {
    // SAFETY: time() has no preconditions.
    local_at(unsafe { libc::time(std::ptr::null_mut()) } as i64 * 1000)
}

/// (time "12:04 PM", date "Wed 18 Nov") of a timestamp (ms), in local time.
pub fn local_at(ms: i64) -> (String, String) {
    // SAFETY: localtime_r only writes into the struct we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = (ms / 1000) as libc::time_t;
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    format_tm(tm.tm_hour, tm.tm_min, tm.tm_wday, tm.tm_mday, tm.tm_mon)
}

/// Minutes since local midnight (the night window).
pub fn local_minutes() -> u32 {
    // SAFETY: time() has no preconditions; localtime_r only writes into the struct we pass.
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    (tm.tm_hour * 60 + tm.tm_min).max(0) as u32
}

/// The same in UTC (tests: golden images must not depend on the machine's time zone).
pub fn utc_at(ms: i64) -> (String, String) {
    // SAFETY: gmtime_r only writes into the struct we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = (ms / 1000) as libc::time_t;
    unsafe {
        libc::gmtime_r(&t, &mut tm);
    }
    format_tm(tm.tm_hour, tm.tm_min, tm.tm_wday, tm.tm_mday, tm.tm_mon)
}

static CLOCK24: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The Display setting: 24-hour times everywhere (else 12-hour).
pub fn set_clock24(on: bool) {
    CLOCK24.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn format_tm(h: i32, m: i32, wday: i32, mday: i32, mon: i32) -> (String, String) {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let day = DAYS.get(wday as usize).unwrap_or(&"");
    let month = MONTHS.get(mon as usize).unwrap_or(&"");
    if CLOCK24.load(std::sync::atomic::Ordering::Relaxed) {
        return (format!("{h:02}:{m:02}"), format!("{day} {mday} {month}"));
    }
    // 12-hour: 0:05 → "12:05 AM", 13:40 → "1:40 PM"
    let (h12, half) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    (
        format!("{h12}:{m:02} {half}"),
        format!("{day} {mday} {month}"),
    )
}

#[derive(Deserialize)]
struct IncidentRow {
    kind: String,
    title: String,
    #[serde(default)]
    severity: String,
    #[serde(rename = "endedAt")]
    ended_at: Option<i64>,
}

#[derive(Deserialize)]
struct IncidentList {
    incidents: Vec<IncidentRow>,
}

#[derive(Deserialize)]
struct TrendResponse {
    points: Vec<(i64, f64)>,
}

pub fn get_json<T: for<'de> Deserialize<'de>>(socket: &Path, path: &str) -> Result<T> {
    let (status, body) = crate::http::get(socket, path, API_TIMEOUT)?;
    if status != 200 {
        return Err(err(format!("{path}: HTTP {status}")));
    }
    Ok(serde_json::from_str(&body)?)
}

#[derive(Deserialize)]
pub struct IncidentsOut {
    pub incidents: Vec<screens::Incident>,
}

/// Every point of the last 24 h for a trend metric, oldest first.
pub fn trend_24h(socket: &Path, metric: &str) -> Vec<f32> {
    get_json::<TrendResponse>(socket, &format!("/trend?metric={metric}"))
        .map(|t| t.points.iter().map(|p| p.1 as f32).collect())
        .unwrap_or_default()
}

fn last_10(socket: &Path, metric: &str) -> Vec<f32> {
    get_json::<TrendResponse>(socket, &format!("/trend?metric={metric}"))
        .map(|t| {
            t.points
                .iter()
                .rev()
                .take(10)
                .rev()
                .map(|p| p.1 as f32)
                .collect()
        })
        .unwrap_or_default()
}

/// Reads everything Home needs. Agent not answering → empty Data (the "waiting" screen).
pub fn fetch(socket: &Path) -> Data {
    let Ok(snapshot) = get_json::<Snapshot>(socket, "/now") else {
        return Data::default();
    };
    let open = get_json::<IncidentList>(socket, "/incidents")
        .map(|l| {
            l.incidents
                .into_iter()
                .filter(|i| i.ended_at.is_none())
                .map(|i| OpenIncident {
                    kind: i.kind,
                    title: i.title,
                    severity: i.severity,
                })
                .collect()
        })
        .unwrap_or_default();
    Data {
        snapshot: Some(snapshot),
        open,
        cpu_trend: last_10(socket, "cpu.percent"),
        temp_trend: last_10(socket, "cpu.tempC"),
    }
}

#[cfg(test)]
pub fn draw<'f>(home: &home::Home, fonts: &'f Fonts) -> canvas::Canvas<'f> {
    let tree = home.tree(fonts);
    let mut c = canvas::Canvas::new(fonts);
    layout::render(&tree, &mut c);
    c
}

// ---------- samples (also the golden-image fixtures) ----------

pub const SAMPLES: [&str; 5] = ["good", "attention", "down", "waiting", "worst"];

pub fn sample_snapshot(
    hostname: &str,
    cpu: f64,
    temp: Option<f64>,
    mem_used_gb: f64,
    disk: f64,
    docker: Option<(u32, u32)>,
) -> Snapshot {
    use crate::types::*;
    let total = 8u64 << 30;
    let used = (mem_used_gb * (1u64 << 30) as f64) as u64;
    Snapshot {
        ts: 0,
        host: Host {
            hostname: hostname.into(),
            uptime_sec: 4.0 * 3600.0 + 8.0 * 60.0,
            load: [0.08, 0.06, 0.01],
        },
        cpu: Cpu {
            percent: cpu,
            temp_c: temp,
        },
        memory: Memory {
            total_bytes: total,
            used_bytes: used,
            available_bytes: total.saturating_sub(used),
            used_percent: used as f64 * 100.0 / total as f64,
        },
        disk: Disk {
            used_percent: disk,
            used_bytes: 0,
            total_bytes: 0,
        },
        network: Network { interfaces: vec![] },
        docker: docker.map(|(running, total)| Docker {
            running,
            total,
            containers: (0..total)
                .map(|i| Container {
                    id: format!("{i:064x}"),
                    name: format!("app{i}"),
                    state: if i < running { "running" } else { "exited" }.into(),
                })
                .collect(),
        }),
        units: Some(sample_units(&[])),
        web: Some(sample_web(&[])),
        data_disk: None,
        tailscale: None,
        checks: vec![],
    }
}

/// The samples' host services (generic names); `stopped` aren't running.
pub const SAMPLE_UNITS: [&str; 8] = [
    "docker",
    "nginx",
    "cloudflared",
    "tailscaled",
    "ssh",
    "monitor",
    "redis-cache",
    "redis-queue",
];

pub fn sample_units(stopped: &[&str]) -> crate::types::Units {
    let units: Vec<crate::types::Unit> = SAMPLE_UNITS
        .iter()
        .map(|n| crate::types::Unit {
            name: n.to_string(),
            running: !stopped.contains(n),
        })
        .collect();
    crate::types::Units {
        running: units.iter().filter(|u| u.running).count() as u32,
        total: units.len() as u32,
        units,
    }
}

/// The samples' public hostnames: (host, expected code, answered code, ms).
pub const SAMPLE_WEB: [(&str, u16, u16, u32); 10] = [
    ("status.example.com", 200, 200, 1080),
    ("drive.example.com/status.php", 200, 200, 1500),
    ("vault.example.com", 200, 200, 970),
    ("hub.example.com", 200, 200, 180),
    ("bot.example.com", 200, 200, 420),
    ("cron.example.com", 200, 200, 610),
    ("s3.example.com", 403, 403, 310),
    ("s3-panel.example.com", 200, 200, 520),
    ("hook.example.com", 404, 404, 260),
    ("logs.example.com", 200, 200, 330),
];

/// `failing`: (host, answered code or None = no answer), failed twice already.
pub fn sample_web(failing: &[(&str, Option<u16>)]) -> crate::types::Web {
    let checks: Vec<crate::types::WebCheck> = SAMPLE_WEB
        .iter()
        .map(|&(host, expect, code, ms)| {
            let f = failing.iter().find(|f| f.0 == host);
            let code = f.map_or(Some(code), |f| f.1);
            let ok = code == Some(expect);
            crate::types::WebCheck {
                host: host.into(),
                expect,
                code,
                ms: code.map(|_| ms),
                error: code
                    .is_none()
                    .then(|| "Operation timed out after 10001 milliseconds".into()),
                ok,
                fails: if ok { 0 } else { 2 },
            }
        })
        .collect();
    crate::types::Web {
        ok: checks.iter().filter(|c| c.ok).count() as u32,
        total: checks.len() as u32,
        checked_at: samples::NOW_MS - 20_000,
        every_sec: 60,
        checks,
    }
}

const CPU_TREND: [f32; 10] = [6.0, 7.5, 5.0, 9.0, 6.5, 12.0, 8.0, 6.0, 10.0, 7.0];
const TEMP_TREND: [f32; 10] = [37.0, 37.0, 37.5, 37.0, 37.5, 37.5, 38.0, 37.5, 37.5, 38.0];

pub fn sample(name: &str) -> Option<Data> {
    let incident = |kind: &str, title: &str| OpenIncident {
        kind: kind.into(),
        title: title.into(),
        severity: "critical".into(),
    };
    let trends = |d: Data| Data {
        cpu_trend: CPU_TREND.to_vec(),
        temp_trend: TEMP_TREND.to_vec(),
        ..d
    };
    Some(match name {
        "good" => trends(Data {
            snapshot: Some(sample_snapshot(
                "home",
                7.0,
                Some(37.0),
                1.3,
                12.0,
                Some((9, 9)),
            )),
            ..Data::default()
        }),
        "attention" => trends(Data {
            snapshot: Some(sample_snapshot(
                "home",
                86.0,
                Some(77.0),
                1.3,
                12.0,
                Some((9, 9)),
            )),
            open: vec![
                incident("metric", "CPU over 80%"),
                incident("metric", "CPU temperature over 75°C"),
            ],
            ..Data::default()
        }),
        "down" => trends(Data {
            snapshot: Some(sample_snapshot(
                "home",
                7.0,
                Some(37.0),
                1.3,
                12.0,
                Some((8, 9)),
            )),
            open: vec![incident("container", "cache stopped")],
            ..Data::default()
        }),
        "waiting" => Data::default(),
        // everything at its widest: long hostname, maxed values, many problems, big counts
        "worst" => trends(Data {
            snapshot: Some(sample_snapshot(
                "raspberry-pi-living-room-media-server-01",
                100.0,
                Some(105.0),
                1023.0,
                100.0,
                Some((118, 120)),
            )),
            open: vec![
                incident("container", "photo-library-db-replica-secondary stopped"),
                incident("metric", "CPU over 80%"),
                incident("metric", "RAM over 85%"),
                incident("metric", "Disk over 85%"),
                incident("metric", "CPU temperature over 75°C"),
            ],
            ..Data::default()
        }),
        _ => return None,
    })
}

// ---------- command ----------

struct Args {
    fb: Option<PathBuf>,
    touch: Option<PathBuf>,
    png: Option<PathBuf>,
    preview: bool,
    sample: Option<String>,
    screen: app::Screen,
    tab: screens::Tab,
    hist_tab: screens::HistTab,
    disk_tab: screens::DiskTab,
    check: bool,
    scale: usize,
}

fn parse_args(args: &[String]) -> Result<Args> {
    let mut a = Args {
        fb: None,
        touch: None,
        png: None,
        preview: false,
        sample: None,
        screen: app::Screen::Home,
        tab: screens::Tab::Apps,
        hist_tab: screens::HistTab::Incidents,
        disk_tab: screens::DiskTab::Ssd,
        check: false,
        scale: 2,
    };
    let mut it = args.iter();
    let mut next = |what: &str| {
        it.next()
            .cloned()
            .ok_or_else(|| err(format!("{what} needs a value")))
    };
    while let Ok(arg) = next("") {
        match arg.as_str() {
            "--png" => a.png = Some(next("--png")?.into()),
            "--fb" => a.fb = Some(next("--fb")?.into()),
            "--touch" => a.touch = Some(next("--touch")?.into()),
            "--preview" => a.preview = true,
            "--sample" => a.sample = Some(next("--sample")?),
            "--screen" => {
                let s = next("--screen")?;
                a.screen = app::Screen::parse(&s).ok_or_else(|| {
                    err(format!(
                        "no screen {s:?}; try one of {}",
                        app::SCREENS.join(", ")
                    ))
                })?;
                a.tab = app::tab_for(&s);
                a.hist_tab = app::hist_tab_for(&s);
                a.disk_tab = app::disk_tab_for(&s);
            }
            "--check" => a.check = true,
            "--scale" => {
                a.scale = next("--scale")?
                    .parse()
                    .map_err(|_| err("--scale needs 1, 2 or 4"))?
            }
            other => return Err(err(format!("unknown option {other}"))),
        }
    }
    if a.png.is_none() && !a.preview && !a.check && a.fb.is_none() {
        return Err(err(
            "usage: pios ui --fb DEV [--touch DEV] | [--sample NAME] [--screen NAME] [--png FILE | --preview [--scale N] | --check]",
        ));
    }
    Ok(a)
}

/// The app for a sample, or a live one (fetched once) on the chosen screen.
fn make_app(sample_name: Option<&str>, screen: app::Screen, socket: &Path) -> Result<app::App> {
    match sample_name {
        Some(n) => samples::sample_app(n, screen).ok_or_else(|| {
            err(format!(
                "no sample {n:?}; try one of {}",
                SAMPLES.join(", ")
            ))
        }),
        None => {
            let mut a = app::App::live();
            a.screen = Some(screen);
            a.update(socket, std::time::Instant::now());
            // `--screen container`: the first one the Services screen lists
            if screen == app::Screen::Container(0)
                && let Some(s) = a
                    .services
                    .as_ref()
                    .and_then(|d| screens::sorted(&d.services).first().map(|s| s.id.clone()))
            {
                a.screen = Some(app::Screen::Container(crate::services::key(&s)));
            }
            Ok(a)
        }
    }
}

/// Samples use a fixed clock and UTC, so pictures don't change with time or time zone.
fn tree_for(a: &app::App, fonts: &Fonts) -> layout::Tree {
    if a.live {
        panel::current_tree(a, fonts)
    } else {
        let (time, date) = utc_at(samples::NOW_MS);
        a.tree(fonts, samples::NOW_MS, &time, &date, &utc_at)
    }
}

pub fn run(args: &[String], socket: &Path) -> Result<()> {
    let a = parse_args(args)?;
    let fonts = Fonts::load();

    if a.check {
        let names: Vec<String> = match &a.sample {
            Some(n) => vec![n.clone()],
            None => SAMPLES.iter().map(|s| s.to_string()).collect(),
        };
        let mut bad = 0;
        for n in &names {
            for s in app::SCREENS {
                let mut ap = make_app(
                    Some(n),
                    app::Screen::parse(s).expect("known screen"),
                    socket,
                )?;
                ap.tab = app::tab_for(s);
                ap.hist_tab = app::hist_tab_for(s);
                ap.disk_tab = app::disk_tab_for(s);
                let v = layout::check(&tree_for(&ap, &fonts));
                println!(
                    "{n} · {s}: {}",
                    if v.is_empty() {
                        "clean".to_string()
                    } else {
                        format!("{} problem(s)", v.len())
                    }
                );
                for line in &v {
                    println!("  {line}");
                }
                bad += v.len();
            }
        }
        if bad > 0 {
            return Err(err(format!("{bad} spacing problem(s)")));
        }
    }

    if let Some(path) = &a.png {
        let mut ap = make_app(a.sample.as_deref(), a.screen, socket)?;
        ap.tab = a.tab;
        ap.hist_tab = a.hist_tab;
        ap.disk_tab = a.disk_tab;
        let c = panel::frame(&tree_for(&ap, &fonts), &fonts, None);
        c.pm.save_png(path)
            .map_err(|e| err(format!("{}: {e}", path.display())))?;
        println!("wrote {}", path.display());
    }

    if a.preview {
        preview(&a, socket, &fonts)?;
    }

    if let Some(fb) = &a.fb {
        let calibration = match std::env::var("PIOS_TOUCH_MATRIX") {
            Ok(m) if !m.trim().is_empty() => touch::Calibration::parse(&m)?,
            _ => touch::Calibration::IDENTITY,
        };
        panel::run(
            panel::Options {
                fb: fb.clone(),
                touch: a.touch.clone(),
                calibration,
                backlight: std::env::var_os("PIOS_BACKLIGHT")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from),
                socket: socket.to_path_buf(),
                ring_device: std::env::var("PIOS_RING_DEVICE")
                    .ok()
                    .filter(|v| !v.is_empty()),
                ring_channel: std::env::var("PIOS_RING_CHANNEL")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1),
                state_dir: std::env::var_os("PIOS_UI_STATE")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from),
                claude_state: env_or("PIOS_CLAUDE_STATE", crate::claude::state::STATE_FILE),
                claude_want: env_or("PIOS_CLAUDE_WANT", crate::claude::state::WANT_FILE),
                mascots: std::env::var_os("PIOS_UI_MASCOTS")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from),
            },
            &fonts,
        )?;
    }
    Ok(())
}

#[cfg(feature = "preview")]
fn preview(a: &Args, socket: &Path, fonts: &Fonts) -> Result<()> {
    use minifb::{Key, Scale, Window, WindowOptions};
    use std::time::Instant;

    let scale = match a.scale {
        1 => Scale::X1,
        4 => Scale::X4,
        _ => Scale::X2,
    };
    let mut win = Window::new(
        "PiOS · 480 × 320",
        theme::W as usize,
        theme::H as usize,
        WindowOptions {
            scale,
            ..Default::default()
        },
    )
    .map_err(|e| err(format!("preview window: {e}")))?;
    win.set_target_fps(20);
    let mut ap = make_app(a.sample.as_deref(), a.screen, socket)?;
    let mut shown: Option<(layout::Tree, Option<usize>)> = None;
    let mut buf = vec![0u32; (theme::W * theme::H) as usize];
    let mut was_down = false;
    let mut pressed: Option<(usize, Instant, Option<layout::Nav>)> = None;
    let mut holding: Option<panel::Holding> = None;
    while win.is_open() && !win.is_key_down(Key::Escape) {
        let now = Instant::now();
        ap.update(socket, now);
        let tree = tree_for(&ap, fonts);
        let down = win.get_mouse_down(minifb::MouseButton::Left);
        let pos = win.get_mouse_pos(minifb::MouseMode::Discard);
        if down
            && !was_down
            && let Some((x, y)) = pos
        {
            holding = panel::Holding::start(&tree, x, y, now);
            if holding.is_none()
                && let Some(i) = panel::hit(&tree, x, y)
            {
                println!("tap {} at {x:.0},{y:.0}", tree.items[i].name);
                pressed = Some((i, now + panel::PRESS_SHOWN, tree.items[i].nav));
            }
        }
        if !down || pos.is_some_and(|(x, y)| holding.is_some_and(|h| h.moved_away(x, y))) {
            holding = None;
        }
        was_down = down;
        ap.holding = holding.map(|h| h.progress(now).min(1.0));
        if let Some(h) = holding
            && now.duration_since(h.at) >= panel::HOLD
        {
            holding = None;
            ap.act(h.nav, socket, now);
        }
        if let Some((_, until, nav)) = pressed
            && Instant::now() >= until
        {
            pressed = None;
            if let Some(nav) = nav {
                ap.go(nav);
                if !ap.live {
                    // samples have data for every screen; keep the sample's incident
                    if let (app::Screen::Incident(_), Some(i)) = (ap.screen(), &ap.incident) {
                        ap.screen = Some(app::Screen::Incident(i.incident.id));
                    }
                }
                continue;
            }
        }
        let p = pressed.map(|(i, _, _)| i);
        if shown.as_ref().is_none_or(|(t, sp)| *t != tree || *sp != p) {
            buf = panel::frame(&tree, fonts, p).xrgb();
            shown = Some((tree, p));
        }
        win.update_with_buffer(&buf, theme::W as usize, theme::H as usize)
            .map_err(|e| err(format!("preview window: {e}")))?;
    }
    Ok(())
}

#[cfg(not(feature = "preview"))]
fn preview(_: &Args, _: &Path, _: &Fonts) -> Result<()> {
    Err(err(
        "this build has no preview window; run: cargo run --features preview -- ui --preview",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::home::Home;

    fn golden_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
    }

    /// Every sample: no spacing violation, and pixels identical to the checked-in PNG.
    /// `UPDATE_GOLDEN=1 cargo test` rewrites the PNGs after an intended change.
    #[test]
    fn samples_are_clean_and_match_golden() {
        let fonts = Fonts::load();
        let update = std::env::var_os("UPDATE_GOLDEN").is_some();
        let mut failures = Vec::new();
        for name in SAMPLES {
            let home = Home::build(&sample(name).unwrap(), "12:04 PM", "Wed 18 Nov");
            let v = layout::check(&home.tree(&fonts));
            assert!(v.is_empty(), "{name}: {v:#?}");

            let c = draw(&home, &fonts);
            let path = golden_dir().join(format!("home-{name}.png"));
            if update {
                std::fs::create_dir_all(golden_dir()).unwrap();
                c.pm.save_png(&path).unwrap();
                continue;
            }
            let want = tiny_skia::Pixmap::load_png(&path)
                .unwrap_or_else(|e| panic!("{}: {e} (run with UPDATE_GOLDEN=1)", path.display()));
            let diff = want
                .data()
                .chunks(4)
                .zip(c.pm.data().chunks(4))
                .filter(|(a, b)| a != b)
                .count();
            if diff > 0 {
                let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden-diff");
                std::fs::create_dir_all(&out).unwrap();
                c.pm.save_png(out.join(format!("home-{name}.png"))).unwrap();
                failures.push(format!(
                    "{name}: {diff} pixels differ (actual in target/golden-diff/)"
                ));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Many combinations of extreme data: nothing may ever collide or overflow.
    #[test]
    fn nothing_collides_with_any_data() {
        let fonts = Fonts::load();
        let hosts = [
            "h",
            "home",
            "raspberrypi",
            "a-very-long-hostname-for-the-living-room-pi-5",
        ];
        let values = [0.0, 7.0, 49.5, 86.0, 99.9, 100.0];
        let temps = [None, Some(37.0), Some(105.0)];
        let mems = [1.3, 9.96, 1023.0];
        let dockers = [
            None,
            Some((0, 0)),
            Some((9, 9)),
            Some((3, 9)),
            Some((120, 120)),
            Some((1, 999)),
        ];
        let problems: Vec<Vec<OpenIncident>> = vec![
            vec![],
            vec![OpenIncident {
                kind: "metric".into(),
                title: "CPU over 80%".into(),
                severity: "critical".into(),
            }],
            vec![
                OpenIncident {
                    kind: "container".into(),
                    title: "an-extremely-long-container-name-that-never-ends stopped".into(),
                    severity: "critical".into(),
                },
                OpenIncident {
                    kind: "metric".into(),
                    title: "Disk over 85%".into(),
                    severity: "critical".into(),
                },
            ],
            (0..12)
                .map(|i| OpenIncident {
                    kind: "metric".into(),
                    title: format!("problem {i}"),
                    severity: "critical".into(),
                })
                .collect(),
        ];
        let mut n = 0;
        for host in hosts {
            for &v in &values {
                for &temp in &temps {
                    for &mem in &mems {
                        for &dk in &dockers {
                            for open in &problems {
                                let d = Data {
                                    snapshot: Some(sample_snapshot(host, v, temp, mem, v, dk)),
                                    open: open.clone(),
                                    cpu_trend: CPU_TREND.to_vec(),
                                    temp_trend: vec![],
                                };
                                let home = Home::build(&d, "23:59", "Wed 30 Sep");
                                let viol = layout::check(&home.tree(&fonts));
                                assert!(
                                    viol.is_empty(),
                                    "{host} cpu={v} temp={temp:?} mem={mem} docker={dk:?} problems={}: {viol:#?}",
                                    open.len()
                                );
                                n += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(n > 2000, "{n}");
    }

    #[test]
    fn uptime_format() {
        assert_eq!(home::uptime(4.0 * 3600.0 + 8.0 * 60.0), "Up 4 h 08 m");
        assert_eq!(home::uptime(12.0 * 60.0), "Up 12 m");
        assert_eq!(home::uptime(3.0 * 86400.0 + 5.0 * 3600.0), "Up 3 d 5 h");
    }

    #[test]
    fn twelve_hour_clock() {
        assert_eq!(format_tm(0, 5, 0, 1, 0).0, "12:05 AM");
        assert_eq!(format_tm(9, 0, 0, 1, 0).0, "9:00 AM");
        assert_eq!(format_tm(12, 0, 0, 1, 0).0, "12:00 PM");
        assert_eq!(format_tm(13, 40, 0, 1, 0).0, "1:40 PM");
        assert_eq!(format_tm(23, 59, 0, 1, 0).0, "11:59 PM");
    }

    #[test]
    fn status_from_data() {
        let b = |n| Home::build(&sample(n).unwrap(), "12:04 PM", "Wed 18 Nov");
        assert_eq!(
            (b("good").status, b("good").headline.as_str()),
            (theme::Status::Good, "All good")
        );
        assert_eq!(b("attention").headline, "2 need attention");
        assert_eq!(b("attention").line3, "and CPU temperature over 75°C");
        assert_eq!(
            (b("down").status, b("down").headline.as_str()),
            (theme::Status::Down, "1 is down")
        );
        assert_eq!(b("waiting").status, theme::Status::Unknown);
        assert_eq!(b("good").line2, "27 of 27 checks passing");
        let g = b("good");
        assert_eq!(g.groups[1].value.as_deref(), Some("8/8"));
        assert_eq!(g.groups[2].value.as_deref(), Some("10/10"));

        // a host service stopped, no incident yet: amber, said in words
        let mut d = sample("good").unwrap();
        d.snapshot.as_mut().unwrap().units = Some(sample_units(&["nginx"]));
        let h = Home::build(&d, "12:04 PM", "Wed 18 Nov");
        assert_eq!(
            (h.status, h.line2.as_str()),
            (theme::Status::Attention, "1 host service not running")
        );
        assert_eq!(h.groups[1].value.as_deref(), Some("7/8"));
        // …once its incident is open: red
        d.open = vec![OpenIncident {
            kind: "unit".into(),
            title: "nginx stopped".into(),
            severity: "critical".into(),
        }];
        let h = Home::build(&d, "12:04 PM", "Wed 18 Nov");
        assert_eq!(
            (h.status, h.headline.as_str()),
            (theme::Status::Down, "1 is down")
        );
        assert_eq!(h.groups[1].status, theme::Status::Down);

        // a website answering an unexpected code: a warn incident → amber
        let mut d = sample("good").unwrap();
        d.snapshot.as_mut().unwrap().web =
            Some(sample_web(&[("drive.example.com/status.php", Some(302))]));
        d.open = vec![OpenIncident {
            kind: "web".into(),
            title: "drive.example.com/status.php answers 302".into(),
            severity: "warn".into(),
        }];
        let h = Home::build(&d, "12:04 PM", "Wed 18 Nov");
        assert_eq!(h.status, theme::Status::Attention);
        assert_eq!(h.groups[2].value.as_deref(), Some("9/10"));
        // nothing set up: "—"
        let mut d = sample("good").unwrap();
        let s = d.snapshot.as_mut().unwrap();
        (s.units, s.web) = (None, None);
        let h = Home::build(&d, "12:04 PM", "Wed 18 Nov");
        assert_eq!(h.groups[1].value, None);
        assert_eq!(h.line2, "9 of 9 checks passing");
    }
}
