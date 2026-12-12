//! The screensaver's mascots: animated GIFs from a folder on the Pi (a "sprite pack", e.g.
//! PIOS_UI_MASCOTS=/etc/pios/mascot/*.gif), else PiOS's own small pixel robot.
//!
//! The repo ships no pack: characters belong to their owners, so a pack lives on the Pi only.
//! At start each GIF is decoded once: frames composited, resampled to FRAME_MS, cropped to what
//! is drawn in any frame, and scaled down (nearest, so pixel art stays crisp) to MAX_H. Limits
//! keep a bad file from costing memory: ≤ 8 files, ≤ 4 MiB, ≤ 1024 × 1024, ≤ 240 frames read,
//! ≤ 64 kept.

use std::path::Path;
use std::sync::Arc;
use tiny_skia::{IntSize, Pixmap};

/// One frame shown this long (about 8 fps: the panel's partial updates keep up with that).
pub const FRAME_MS: u64 = 125;
/// Frames are stored at most this tall (the largest slot on the screensaver).
pub const MAX_H: u32 = 120;
const MAX_FILES: usize = 8;
const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_SIDE: u16 = 1024;
const MAX_FRAMES: usize = 240;
/// At most this many frames are kept (8 s at FRAME_MS), each first shrunk to 2 × MAX_H tall.
const MAX_KEPT: usize = 64;

/// A frame for the tree: equal when it's the same frame (cheap to compare every turn).
#[derive(Clone)]
pub struct Frame(pub Arc<Pixmap>);

impl PartialEq for Frame {
    fn eq(&self, o: &Frame) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}×{})", self.0.width(), self.0.height())
    }
}

/// One animation: frames FRAME_MS apart, looping.
pub struct Anim {
    pub frames: Vec<Frame>,
}

pub struct Pack {
    pub anims: Vec<Anim>,
}

impl Pack {
    /// Animation `i` (wrapping) at `t_ms`.
    pub fn frame(&self, i: usize, t_ms: u64) -> Option<Frame> {
        let a = self.anims.get(i % self.anims.len().max(1))?;
        let n = a.frames.len().max(1) as u64;
        a.frames.get(((t_ms / FRAME_MS) % n) as usize).cloned()
    }

    /// Every `*.gif` in `dir` (sorted by name) that decodes; None if there are none.
    pub fn load_dir(dir: &Path) -> Option<Pack> {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")))
            .collect();
        files.sort();
        let anims: Vec<Anim> = files
            .iter()
            .take(MAX_FILES)
            .filter_map(|p| match load_gif(p) {
                Ok(a) => Some(a),
                Err(e) => {
                    eprintln!("pios ui: mascot {}: {e}", p.display());
                    None
                }
            })
            .collect();
        (!anims.is_empty()).then_some(Pack { anims })
    }

    /// PiOS's own mascot: a little robot with a screen face (walks, blinks).
    pub fn builtin() -> Pack {
        Pack {
            anims: vec![Anim {
                frames: BUILTIN
                    .iter()
                    .filter_map(|rows| pixels(rows, 6))
                    .map(|p| Frame(Arc::new(p)))
                    .collect(),
            }],
        }
    }
}

/// RGBA (straight alpha, 0 or 255) → a premultiplied pixmap.
fn pixmap(w: u32, h: u32, rgba: Vec<u8>) -> Option<Pixmap> {
    let mut px = rgba;
    for p in px.chunks_exact_mut(4) {
        if p[3] == 0 {
            p.copy_from_slice(&[0, 0, 0, 0]);
        }
    }
    Pixmap::from_vec(px, IntSize::from_wh(w, h)?)
}

/// The box (x, y, w, h) that holds every non-transparent pixel of every frame.
pub fn bounds(frames: &[Vec<u8>], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for f in frames {
        for y in 0..h {
            for x in 0..w {
                if f[((y * w + x) * 4 + 3) as usize] != 0 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                }
            }
        }
    }
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// Crops `src` (w wide) to `b` and scales it (nearest) to fit `max_h` tall.
pub fn crop_scale(src: &[u8], w: u32, b: (u32, u32, u32, u32), max_h: u32) -> (u32, u32, Vec<u8>) {
    let (bx, by, bw, bh) = b;
    let s = (max_h as f32 / bh as f32).min(1.0);
    let (ow, oh) = (
        ((bw as f32 * s).round() as u32).max(1),
        ((bh as f32 * s).round() as u32).max(1),
    );
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    for y in 0..oh {
        let sy = by + (y * bh / oh).min(bh - 1);
        for x in 0..ow {
            let sx = bx + (x * bw / ow).min(bw - 1);
            let i = ((sy * w + sx) * 4) as usize;
            let o = ((y * ow + x) * 4) as usize;
            out[o..o + 4].copy_from_slice(&src[i..i + 4]);
        }
    }
    (ow, oh, out)
}

fn load_gif(path: &Path) -> crate::error::Result<Anim> {
    use crate::error::err;
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(err("not a file, or over 4 MiB"));
    }
    let file = std::fs::File::open(path)?;
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut d = opts
        .read_info(std::io::BufReader::new(file))
        .map_err(|e| err(e.to_string()))?;
    let (sw, sh) = (d.width(), d.height());
    if sw == 0 || sh == 0 || sw > MAX_SIDE || sh > MAX_SIDE {
        return Err(err(format!("{sw} × {sh}: too big")));
    }
    let (w, h) = (sw as u32, sh as u32);
    let mut canvas = vec![0u8; (w * h * 4) as usize];
    let mut kept: Vec<Vec<u8>> = vec![];
    // kept frames are shrunk first (cropping comes later, once every frame is known)
    let (kw, kh, _) = crop_scale(&canvas, w, (0, 0, w, h), 2 * MAX_H);
    let (mut clock, mut next_shot) = (0u64, 0u64);
    for _ in 0..MAX_FRAMES {
        let Some(f) = d.next_frame_info().map_err(|e| err(e.to_string()))? else {
            break;
        };
        let (fl, ft, fw, fh) = (f.left as u32, f.top as u32, f.width as u32, f.height as u32);
        let (delay, dispose) = (f.delay as u64 * 10, f.dispose);
        if fl + fw > w || ft + fh > h {
            return Err(err("a frame lies outside the picture"));
        }
        let mut buf = vec![0u8; d.buffer_size()];
        d.read_into_buffer(&mut buf)
            .map_err(|e| err(e.to_string()))?;
        let before = (dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        for y in 0..fh {
            for x in 0..fw {
                let s = ((y * fw + x) * 4) as usize;
                if buf.get(s + 3).is_some_and(|a| *a != 0) {
                    let o = (((ft + y) * w + fl + x) * 4) as usize;
                    canvas[o..o + 4].copy_from_slice(&buf[s..s + 4]);
                }
            }
        }
        // this frame shows from `clock` for `delay` (a 0 delay is shown as 100 ms, as browsers do)
        let delay = if delay == 0 { 100 } else { delay };
        while next_shot < clock + delay && kept.len() < MAX_KEPT {
            kept.push(crop_scale(&canvas, w, (0, 0, w, h), 2 * MAX_H).2);
            next_shot += FRAME_MS;
        }
        clock += delay;
        if kept.len() >= MAX_KEPT {
            break;
        }
        match dispose {
            gif::DisposalMethod::Background => {
                for y in ft..ft + fh {
                    let a = ((y * w + fl) * 4) as usize;
                    canvas[a..a + (fw * 4) as usize].fill(0);
                }
            }
            gif::DisposalMethod::Previous => {
                if let Some(b) = before {
                    canvas = b;
                }
            }
            _ => {}
        }
    }
    let b = bounds(&kept, kw, kh).ok_or_else(|| err("every frame is empty"))?;
    let frames: Vec<Frame> = kept
        .iter()
        .filter_map(|f| {
            let (ow, oh, px) = crop_scale(f, kw, b, MAX_H);
            pixmap(ow, oh, px).map(|p| Frame(Arc::new(p)))
        })
        .collect();
    if frames.is_empty() {
        return Err(err("no frames"));
    }
    Ok(Anim { frames })
}

/// A pixel-art frame from rows of letters (see PALETTE), each cell `q` px.
fn pixels(rows: &[&str], q: u32) -> Option<Pixmap> {
    let h = rows.len() as u32;
    let w = rows.iter().map(|r| r.len()).max()? as u32;
    let mut px = vec![0u8; (w * q * h * q * 4) as usize];
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            let Some(&(_, c)) = PALETTE.iter().find(|(k, _)| *k == ch) else {
                continue;
            };
            let rgba = [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255];
            for dy in 0..q {
                for dx in 0..q {
                    let (px_x, px_y) = (x as u32 * q + dx, y as u32 * q + dy);
                    let o = ((px_y * w * q + px_x) * 4) as usize;
                    px[o..o + 4].copy_from_slice(&rgba);
                }
            }
        }
    }
    pixmap(w * q, h * q, px)
}

const PALETTE: [(u8, u32); 6] = [
    (b'G', 0x8A9298), // body
    (b'g', 0x5C6368), // shade
    (b'K', 0x101416), // screen
    (b'Y', 0x7FD1A0), // face
    (b'L', 0xFFD27A), // antenna light
    (b'O', 0xD97757), // chest
];

const ROBOT_TOP: [&str; 13] = [
    ".......LL.......",
    "........g.......",
    "..GGGGGGGGGGGG..",
    "..GKKKKKKKKKKGg.",
    "..GKKKKKKKKKKGg.",
    "..GKKYYKKYYKKGg.",
    "..GKKYYKKYYKKGg.",
    "..GKKKKKKKKKKGg.",
    "..GKKKYYYYKKKGg.",
    "..GKKKKKKKKKKGg.",
    "..GGGGGGGGGGGGg.",
    "......gggg......",
    "....OOOOOOOO....",
];

/// Four frames, 125 ms each: steps left, right, left, right with a blink.
const BUILTIN: [[&str; 16]; 4] = {
    const fn frame(legs: &'static str, blink: bool) -> [&'static str; 16] {
        let t = ROBOT_TOP;
        let eyes = if blink { "..GKKKKKKKKKKGg." } else { t[5] };
        [
            t[0],
            t[1],
            t[2],
            t[3],
            t[4],
            eyes,
            t[6],
            t[7],
            t[8],
            t[9],
            t[10],
            t[11],
            t[12],
            "...gOOOOOOOOg...",
            "....OOOOOOOO....",
            legs,
        ]
    }
    [
        frame(".....g....g.....", false),
        frame("......g..g......", false),
        frame(".....g....g.....", false),
        frame("......g..g......", true),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_robot_has_four_frames() {
        let p = Pack::builtin();
        assert_eq!(p.anims.len(), 1);
        assert_eq!(p.anims[0].frames.len(), 4);
        let f = p.frame(0, 0).unwrap();
        assert_eq!((f.0.width(), f.0.height()), (96, 96));
        // frames advance every FRAME_MS and loop
        assert_eq!(p.frame(0, FRAME_MS), Some(p.anims[0].frames[1].clone()));
        assert_eq!(p.frame(5, 4 * FRAME_MS), p.frame(0, 0));
        assert_ne!(p.frame(0, 0), p.frame(0, FRAME_MS));
    }

    #[test]
    fn crop_to_drawn_pixels_and_scale_down() {
        // 4 × 4, one frame with a 2 × 2 opaque block at (1, 1), another empty
        let mut a = vec![0u8; 64];
        for (x, y) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
            a[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
        let frames = vec![a.clone(), vec![0u8; 64]];
        let b = bounds(&frames, 4, 4).unwrap();
        assert_eq!(b, (1, 1, 2, 2));
        let (w, h, px) = crop_scale(&a, 4, b, 120);
        assert_eq!((w, h), (2, 2), "never scaled up");
        assert!(px.chunks(4).all(|p| p == [255, 0, 0, 255]));
        let (w, h, _) = crop_scale(&a, 4, b, 1);
        assert_eq!((w, h), (1, 1));
        assert_eq!(bounds(&[vec![0u8; 64]], 4, 4), None);
    }

    #[test]
    fn a_missing_or_empty_folder_is_no_pack() {
        assert!(Pack::load_dir(Path::new("/nonexistent/pios-mascots")).is_none());
        let dir = std::env::temp_dir().join(format!("pios-mascot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("broken.gif"), b"GIF89a nope").unwrap();
        assert!(Pack::load_dir(&dir).is_none(), "a broken file is skipped");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
