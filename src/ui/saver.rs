//! The Claude screensaver (shown only while a Claude Code session works) and its settings.
//!
//! ┌ 12 ─────────────────────────────────────────────────────────────┐
//! │ ● Claude is working                                  3 sessions │  y 12–34
//! │   [mascot]          [mascot]          [mascot]                  │  one per working session
//! │    pios              hub               notes                    │  y 42–174 (4 at most)
//! │ ┌ 5-hour   4 h 56 min left | 1:59 PM                       2% ┐ │  y 184–242
//! │ └ ▬▬───────────────────────────────────────────────────────────┘ │
//! │ ┌ This week   resets Wed 1:29 PM                           43% ┐ │  y 250–308
//! │ └ ▬▬▬▬▬▬▬▬▬▬▬▬──────────────────────────────────────────────────┘ │
//! └─────────────────────────────────────────────────────────────────┘

use super::canvas::{Face, Fonts, Style};
use super::layout::{Nav, Paint, Rect, Tree};
use super::prefs::{Change, Prefs};
use super::saver_prefs::{self, AFTER, KEEP, Kind, USAGE_EVERY};
use super::screens::{B, body, choice_row, row_y, settings_note, stepper_row};
use super::sprite::Frame;
use super::theme::{self, GAP, INK, INK2, INK3, PAD_TILE, size};
use crate::claude::state::{Usage, Window};

const M: f32 = theme::SCREEN_MARGIN;
const WIDTH: f32 = theme::W - 2.0 * theme::SCREEN_MARGIN;
/// Mascots shown at most (the header still counts every session).
pub const MAX_SHOWN: usize = 4;
const SLOTS_TOP: f32 = 42.0;
const SLOTS_H: f32 = 132.0;
const ROW_H: f32 = 58.0;

/// "4 h 56 min" / "56 min" / "under a minute" until `t`.
fn left(t: i64, now_ms: i64) -> String {
    let mins = (t - now_ms + 59_999).div_euclid(60_000);
    match mins {
        ..=0 => "under a minute".into(),
        1..=59 => format!("{mins} min"),
        _ => format!("{} h {} min", mins / 60, mins % 60),
    }
}

/// The two rows' grey text: when each window resets.
pub fn window_note(
    w: Option<&Window>,
    five_hour: bool,
    now_ms: i64,
    at: &dyn Fn(i64) -> (String, String),
) -> String {
    let Some(t) = w.and_then(|w| w.resets_at) else {
        return "–".into();
    };
    let (time, date) = at(t);
    if t <= now_ms {
        "resetting".into()
    } else if five_hour {
        format!("{} left | {time}", left(t, now_ms))
    } else {
        let day = date.split(' ').next().unwrap_or("");
        format!("resets {day} {time}")
    }
}

/// One usage row: name, reset note, share, bar.
fn usage_row(b: &mut B, y: f32, name: &str, w: Option<&Window>, note: &str) {
    let r = Rect::new(M, y, WIDTH, ROW_H);
    let row = b.t.add(
        None,
        name,
        r,
        Paint::Panel {
            fill: theme::SURFACE,
            radius: theme::RADIUS_TILE,
            border: None,
        },
    );
    b.t.pad(row, PAD_TILE);
    let inner = r.inset(PAD_TILE);
    let name_style = Style::new(Face::SemiBold, size::TITLE.0);
    let pct_style = Style::new(Face::SemiBold, 20.0);
    let pct = w.map_or("–".to_string(), |w| format!("{:.0}%", w.pct));
    let nw = b.f.width(&name_style, name);
    let pw = b.f.width(&pct_style, &pct);
    b.text(
        row,
        "name",
        Rect::new(inner.x, inner.y, nw, 22.0),
        name,
        name_style,
        INK,
    );
    b.text_right(
        row,
        "share",
        Rect::new(inner.right() - pw, inner.y, pw, 22.0),
        &pct,
        pct_style,
        INK,
    );
    let nx = inner.x + nw + GAP;
    b.text(
        row,
        "resets",
        Rect::new(nx, inner.y, inner.right() - pw - GAP - nx, 22.0),
        note,
        body(),
        INK3,
    );
    b.t.add(
        Some(row),
        "bar",
        Rect::new(inner.x, inner.bottom() - 6.0, inner.w, 6.0),
        Paint::Bar {
            pct: w.map_or(0.0, |w| w.pct / 100.0),
            track: theme::TRACK,
            fill: theme::CLAUDE,
        },
    );
}

/// The screensaver: one mascot per working session (`frames[i]` for `sessions[i]`), then usage.
pub fn claude_saver(
    f: &Fonts,
    sessions: &[String],
    frames: &[Option<Frame>],
    usage: Option<&Usage>,
    now_ms: i64,
    at: &dyn Fn(i64) -> (String, String),
) -> Tree {
    let mut b = B::new(f);
    let head =
        b.t.add(None, "header", Rect::new(M, M, WIDTH, 22.0), Paint::None);
    b.t.add(
        Some(head),
        "dot",
        Rect::new(M, M + 7.0, 8.0, 8.0),
        Paint::Panel {
            fill: theme::CLAUDE,
            radius: 4.0,
            border: None,
        },
    );
    let count = match sessions.len() {
        1 => "1 session".to_string(),
        n => format!("{n} sessions"),
    };
    let cw = b.f.width(&body(), &count).min(WIDTH / 3.0);
    let title_x = M + 8.0 + GAP;
    b.text(
        head,
        "title",
        Rect::new(title_x, M, theme::W - M - cw - GAP - title_x, 22.0),
        "Claude is working",
        Style::new(Face::SemiBold, size::TITLE.0),
        INK,
    );
    b.text_right(
        head,
        "count",
        Rect::new(theme::W - M - cw, M, cw, 22.0),
        &count,
        body(),
        INK3,
    );

    let n = sessions.len().clamp(1, MAX_SHOWN);
    let slot_w = (WIDTH - GAP * (n - 1) as f32) / n as f32;
    let sprite_h = if n >= MAX_SHOWN { 96.0 } else { 110.0 };
    let label_h = size::BODY.1;
    for (i, name) in sessions.iter().take(n).enumerate() {
        let x = M + i as f32 * (slot_w + GAP);
        let slot = b.t.add(
            None,
            format!("session {i}"),
            Rect::new(x, SLOTS_TOP, slot_w, SLOTS_H),
            Paint::None,
        );
        let label_y = SLOTS_TOP + SLOTS_H - label_h;
        let sprite_r = Rect::new(x, label_y - 4.0 - sprite_h, slot_w, sprite_h);
        if let Some(fr) = frames.get(i).cloned().flatten() {
            b.t.add(Some(slot), "mascot", sprite_r, Paint::Sprite(fr));
        }
        let lw = b.f.width(&body(), name).min(slot_w);
        b.text(
            slot,
            "project",
            Rect::new(x + (slot_w - lw) / 2.0, label_y, lw, label_h),
            name,
            body(),
            INK2,
        );
    }

    let rows_top = SLOTS_TOP + SLOTS_H + 10.0;
    let checking = |w: Option<&Window>, five: bool| match usage {
        None => "checking…".to_string(),
        Some(_) => window_note(w, five, now_ms, at),
    };
    let s = usage.and_then(|u| u.session.as_ref());
    let wk = usage.and_then(|u| u.week.as_ref());
    usage_row(&mut b, rows_top, "5-hour", s, &checking(s, true));
    usage_row(
        &mut b,
        rows_top + ROW_H + GAP,
        "This week",
        wk,
        &checking(wk, false),
    );
    b.t
}

/// Settings → Screensaver. `status` is one line on what the watcher sees right now.
pub fn settings_screen(f: &Fonts, p: &Prefs, status: &str) -> Tree {
    let mut b = B::new(f);
    b.header("Screensaver", "");
    let sp = p.saver;
    let labels: Vec<&str> = Kind::ALL.iter().map(|k| k.label()).collect();
    let on = Kind::ALL.iter().position(|k| *k == sp.kind).unwrap_or(0);
    choice_row(&mut b, row_y(0), "Screensaver", &labels, on, &|i| {
        Nav::Pref(Change::Saver(saver_prefs::Change::Kind(i as u8)))
    });
    let step = |i: usize, len: usize, d: i8, c: fn(i8) -> saver_prefs::Change| {
        let ok = if d < 0 { i > 0 } else { i + 1 < len };
        ok.then(|| Nav::Pref(Change::Saver(c(d))))
    };
    stepper_row(
        &mut b,
        row_y(1),
        "Start after",
        &sp.after_label(),
        step(sp.after, AFTER.len(), -1, saver_prefs::Change::After),
        step(sp.after, AFTER.len(), 1, saver_prefs::Change::After),
    );
    stepper_row(
        &mut b,
        row_y(2),
        "Usage refresh",
        &sp.usage_label(),
        step(
            sp.usage_every,
            USAGE_EVERY.len(),
            -1,
            saver_prefs::Change::UsageEvery,
        ),
        step(
            sp.usage_every,
            USAGE_EVERY.len(),
            1,
            saver_prefs::Change::UsageEvery,
        ),
    );
    stepper_row(
        &mut b,
        row_y(3),
        "Keep after work",
        &sp.keep_label(),
        step(sp.keep, KEEP.len(), -1, saver_prefs::Change::Keep),
        step(sp.keep, KEEP.len(), 1, saver_prefs::Change::Keep),
    );
    settings_note(&mut b, row_y(4) + 4.0, status);
    b.t
}

/// The status line on the settings screen.
pub fn status_line(state: Option<&crate::claude::state::State>) -> String {
    let Some(s) = state else {
        return "Claude watcher not running".into();
    };
    let pct = |w: Option<&Window>| w.map_or("–".to_string(), |w| format!("{:.0}%", w.pct));
    match s.working() {
        0 => "No Claude session working".into(),
        n => {
            let u = s.usage.as_ref();
            format!(
                "{n} working · 5 h {} · week {}",
                pct(u.and_then(|u| u.session.as_ref())),
                pct(u.and_then(|u| u.week.as_ref()))
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{layout, utc_at};

    fn usage(pct: f32) -> Usage {
        Usage {
            at: 0,
            session: Some(Window {
                pct,
                resets_at: Some(4 * 3_600_000 + 56 * 60_000),
            }),
            week: Some(Window {
                pct,
                resets_at: Some(3 * 86_400_000),
            }),
        }
    }

    #[test]
    fn notes_say_time_left_and_when() {
        // (the time's form follows the 12/24-hour setting, so only the start is fixed here)
        let u = usage(2.0);
        let five = window_note(u.session.as_ref(), true, 0, &utc_at);
        assert!(five.starts_with("4 h 56 min left | "), "{five}");
        let week = window_note(u.week.as_ref(), false, 0, &utc_at);
        assert!(week.starts_with("resets Sun "), "{week}");
        assert_eq!(left(90_000, 0), "2 min");
        assert_eq!(left(0, 0), "under a minute");
        assert_eq!(window_note(None, true, 0, &utc_at), "–");
        let late = i64::MAX / 2;
        assert_eq!(
            window_note(u.session.as_ref(), true, late, &utc_at),
            "resetting"
        );
    }

    #[test]
    fn any_number_of_sessions_fits() {
        let f = Fonts::load();
        let robot = super::super::sprite::Pack::builtin();
        let long = "a-very-long-project-folder-name-that-goes-on".to_string();
        for n in [1usize, 2, 3, 4, 5, 12] {
            let names: Vec<String> = (0..n)
                .map(|i| {
                    if i % 2 == 0 {
                        long.clone()
                    } else {
                        format!("p{i}")
                    }
                })
                .collect();
            let frames: Vec<Option<Frame>> = (0..n).map(|i| robot.frame(0, i as u64)).collect();
            for u in [None, Some(usage(0.0)), Some(usage(100.0))] {
                let t = claude_saver(&f, &names, &frames, u.as_ref(), 0, &utc_at);
                let v = layout::check(&t);
                assert!(v.is_empty(), "{n} sessions: {v:#?}");
                let shown = t.items.iter().filter(|i| i.name == "mascot").count();
                assert_eq!(shown, n.min(MAX_SHOWN));
            }
        }
    }

    #[test]
    fn settings_screen_is_clean() {
        let f = Fonts::load();
        let mut p = Prefs::default();
        for kind in [0, 1] {
            p.saver.apply(saver_prefs::Change::Kind(kind));
            for status in [status_line(None), "x".repeat(200)] {
                let v = layout::check(&settings_screen(&f, &p, &status));
                assert!(v.is_empty(), "{v:#?}");
            }
        }
    }
}
