//! The weapon icon of a killfeed row: "[TAG] Killer <icon> > [TAG] Victim".
//!
//! The icon is white, always the same size, and sits at a fixed distance left
//! of the ">". Each read turns it into 240 numbers (how much edge runs in
//! which direction, on a 6 x 5 grid) and compares them with the averages in
//! `assets/weapons.json`. No picture of an icon comes with the app.
//!
//! One read can lie (a bright sky behind the icon, a compression smear), so a
//! row's reads are added up in `Votes`, and an icon that looks like none of
//! the known ones, or like two of them, stays unnamed. Such an icon is kept
//! with the match (`Cut`), so you can say what it was, and what you say is one
//! more known icon from then on (`taught`).

use std::sync::OnceLock;

use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};

use crate::detector::regroup_rows;
use crate::ocr::{Image, hud_anchor, hud_crop};
use crate::types::{OcrLine, OcrWord};

/// Size of the prepared frame's killfeed, in reference (1080p) pixels: the
/// icon's box, and where it starts left of the ">" box.
const W: usize = 36;
const H: usize = 30;
pub const ICON_LEFT: i32 = 42;
/// The ">" as drawn: its box, and the middle of its height.
const AW: usize = 14;
const AH: usize = 17;
const AMID: i32 = 8;
/// How well the ">" must match.
const ARROW_MIN: f32 = 0.55;
/// Half the height cut for a row: the icon's box, and how far the ">" and
/// then the box may be off.
const STRIP: i32 = H as i32 / 2 + 5;
/// How far around where OCR put the ">" it is looked for.
const ARROW_REACH: f32 = 14.0;
/// The grid the edges are added up on, and the directions told apart.
const CX: usize = 6;
const CY: usize = 5;
const DIRS: usize = 8;
const N: usize = CX * CY * DIRS;
/// Edges fainter than this (of the icon's own contrast) are background.
const EDGE_MIN: f32 = 0.12;
/// A box with less contrast than this holds no icon.
const FLAT: f32 = 2.0;
/// A row's best name needs this score, and this much more than the next.
/// Tuned on 15 matches (2026-12-20 to 12-25), checked on 10 others.
const SCORE_MIN: f32 = 0.80;
const MARGIN_MIN: f32 = 0.05;
/// How much of the icon's white counts as background, tried twice. In 18
/// pieces of video of 10 matches it named 28 icons no read could, 0 wrong, and
/// agreed on all 255 that had a name (2026-12-26).
const CLEAN: [f32; 2] = [0.4, 0.6];
/// An icon is drawn white; dimmer is text or something behind the feed.
const WHITE_MIN: f32 = 170.0;
/// Of `weapons.json`: the skull and the two crosses.
const NEVER: [usize; 2] = [3, 6];
/// Of a row's clear reads, this many must agree.
const AGREE_MIN: f32 = 0.67;

/// One kill feed row's icon, read once.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IconRead {
    /// Centre of the row, fraction of the frame height (same space as `OcrWord::cy`).
    pub y: f32,
    /// Best matches, best first (up to 3 different names): (name, score). An
    /// empty name is an icon that isn't a weapon (a revive, fire, a fall).
    pub best: Vec<(String, f32)>,
    /// Whether the headshot crosshair marker was detected beside the arrow.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub headshot: bool,
    /// The icon itself, for the ones nobody can name. Never in a log.
    #[serde(skip)]
    pub cut: Option<Cut>,
}

/// Optional descriptor tables for Phase 3B loadout-tax OCR (specializations &
/// gadgets). Gracefully empty until descriptor files are bundled.
pub fn specs_known() -> &'static [&'static str] {
    &[]
}

pub fn gadgets_known() -> &'static [&'static str] {
    &[]
}

/// Checks the narrow strip between a weapon icon and the `>` arrow for the
/// bright headshot marker glyph. Requires a tight cluster of bright pixels
/// vertically centered on the row (not a full-height background flash).
fn has_headshot_marker(m: &White, ax: i32, ay: i32, icon_left: i32) -> bool {
    let x_start = (ax - icon_left + W as i32 - 2).max(0);
    let x_end = (ax - 1).min(m.w as i32);
    let y_start = (ay - 8).max(0);
    let y_end = (ay + 9).min(m.h as i32);
    if x_end - x_start < 4 || y_end <= y_start {
        return false;
    }
    let mut bright = 0usize;
    let mut edge_bright = 0usize;
    for y in y_start..y_end {
        for x in x_start..x_end {
            if m.at(x, y) >= WHITE_MIN {
                bright += 1;
                if y == y_start || y == y_end - 1 {
                    edge_bright += 1;
                }
            }
        }
    }
    let area = ((x_end - x_start) * (y_end - y_start)) as usize;
    bright >= 10 && bright * 10 <= area * 6 && edge_bright <= 2
}

/// An icon as it was on screen: how white each pixel is, with one pixel to
/// spare on every side of its box.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut(Vec<u8>);

impl Cut {
    pub const W: usize = W + 2;
    pub const H: usize = H + 2;

    /// Left of a ">" whose box starts at `ax`, middle at `ay`.
    fn beside(m: &White, ax: i32, ay: i32, icon_left: i32) -> Self {
        let (x0, y0) = (ax - icon_left - 1, ay - H as i32 / 2 - 1);
        Self((0..Self::W * Self::H).map(|i| m.at(x0 + (i % Self::W) as i32, y0 + (i / Self::W) as i32) as u8).collect())
    }

    /// Several reads of one icon as one: the middle value of each pixel, so
    /// what passes behind the icon goes and the icon stays.
    pub fn middle(reads: &[Cut]) -> Option<Self> {
        (!reads.is_empty()).then(|| {
            Self((0..Self::W * Self::H).map(|i| {
                let mut v: Vec<u8> = reads.iter().map(|r| r.0[i]).collect();
                v.sort_unstable();
                v[(v.len() - 1) / 2]
            }).collect())
        })
    }

    pub fn to_text(&self) -> String {
        BASE64_STANDARD.encode(&self.0)
    }

    pub fn from_text(s: &str) -> Option<Self> {
        BASE64_STANDARD.decode(s).ok().filter(|v| v.len() == Self::W * Self::H).map(Self)
    }

    /// How white its white is: the darkest of its 15 brightest pixels.
    fn white(&self) -> f32 {
        let mut v = self.0.clone();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v[14] as f32
    }

    /// The icon without what shows behind it: everything under `share` of its
    /// white is black. Smears and stripes (you're down) are never that white.
    fn clean(&self, share: f32) -> Self {
        let hi = self.white().max(60.0);
        let lo = hi * share;
        Self(self.0.iter().map(|&p| ((p as f32 - lo) / (hi - lo) * 255.0).clamp(0.0, 255.0) as u8).collect())
    }

    fn boxed(&self, dx: usize, dy: usize) -> [f32; W * H] {
        std::array::from_fn(|i| self.0[(dy + i / W) * Self::W + dx + i % W] as f32)
    }

    /// Its descriptor, and those of the boxes a pixel off in every direction.
    fn describe(&self) -> Vec<[f32; N]> {
        (0..9).filter_map(|i| describe(&self.boxed(i % 3, i / 3))).collect()
    }

    /// What tells it apart: its own box less the average of all icons.
    pub fn features(&self) -> Option<Vec<f32>> {
        describe(&self.clean(CLEAN[0]).boxed(1, 1)).map(|d| Known::get().apart(&d))
    }

    /// The weapon it is, if that's clear enough: as it was read, or else
    /// without its background, cut out twice with the same answer.
    pub fn weapon(&self, taught: &[(String, Vec<f32>)]) -> Option<String> {
        let sure = |c: &Cut| {
            let mut v = Votes::default();
            v.add(&IconRead { y: 0.0, best: Known::get().rank(&c.describe(), taught), headshot: false, cut: None });
            v.weapon().map(String::from)
        };
        sure(self).or_else(|| {
            let [a, b] = CLEAN.map(|share| sure(&self.clean(share)));
            if a == b { a } else { None }
        })
    }

    /// The weapons it looks most like, best first.
    pub fn guesses(&self, taught: &[(String, Vec<f32>)]) -> Vec<(String, f32)> {
        Known::get().rank(&self.clean(CLEAN[1]).describe(), taught)
    }

    /// How alike two icons are, 1 for the same.
    pub fn likeness(&self, other: &[f32]) -> f32 {
        self.clean(CLEAN[0]).describe().iter().map(|d| dot(&Known::get().apart(d), other)).fold(0.0, f32::max)
    }

    /// Nothing to ask about: too dim to be an icon, or one that never is a
    /// weapon (a skull, a revive's crosses, what you said is none).
    pub fn is_nothing(&self, taught: &[(String, Vec<f32>)]) -> bool {
        let never = NEVER.iter().map(|&i| &Known::get().icons[i].1).chain(taught.iter().filter(|(n, _)| n.is_empty()).map(|(_, v)| v));
        self.white() < WHITE_MIN || never.map(|v| self.likeness(v)).fold(0.0, f32::max) >= SCORE_MIN
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Every weapon the app knows by its icon.
pub fn known_weapons() -> Vec<String> {
    let mut v: Vec<String> = Known::get().icons.iter().map(|(n, _)| n.clone()).filter(|n| !n.is_empty()).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v.dedup();
    v
}

/// The known icons: averages of their descriptors, as whole numbers.
#[derive(Deserialize)]
struct RawData {
    /// What one unit is worth.
    unit: f32,
    mean: Vec<i32>,
    icons: Vec<(String, Vec<i32>)>,
}

struct Known {
    mean: Vec<f32>,
    icons: Vec<(String, Vec<f32>)>,
}

impl Known {
    fn from_json(s: &str) -> Result<Self, String> {
        let raw: RawData = serde_json::from_str(s).map_err(|e| e.to_string())?;
        if raw.mean.len() != N || raw.icons.iter().any(|(_, v)| v.len() != N) {
            return Err(format!("every icon needs {N} numbers"));
        }
        let f = |v: Vec<i32>| v.into_iter().map(|x| x as f32 * raw.unit).collect::<Vec<f32>>();
        Ok(Self { mean: f(raw.mean), icons: raw.icons.into_iter().map(|(n, v)| (n, f(v))).collect() })
    }

    fn get() -> &'static Known {
        static KNOWN: OnceLock<Known> = OnceLock::new();
        KNOWN.get_or_init(|| Known::from_json(include_str!("../assets/weapons.json")).expect("weapons.json"))
    }

    /// A descriptor less the average of all icons, at unit length.
    fn apart(&self, d: &[f32; N]) -> Vec<f32> {
        let mut v: Vec<f32> = d.iter().zip(&self.mean).map(|(a, m)| a - m).collect();
        unit(&mut v);
        v
    }

    /// The best score of every name, best first, for descriptors of the same
    /// icon cut a pixel apart. `taught`: the icons you named yourself.
    fn rank(&self, ds: &[[f32; N]], taught: &[(String, Vec<f32>)]) -> Vec<(String, f32)> {
        let mut out: Vec<(&str, f32)> = Vec::new();
        let mut yours = 0.0f32;
        for d in ds {
            let v = self.apart(d);
            for (i, (name, icon)) in self.icons.iter().chain(taught).enumerate() {
                let s = dot(&v, icon);
                if i >= self.icons.len() && !name.is_empty() {
                    yours = yours.max(s);
                }
                match out.iter_mut().find(|(n, _)| n == name) {
                    Some(o) => o.1 = o.1.max(s),
                    None => out.push((name, s)),
                }
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        // An icon the app takes for no weapon, that you gave a name: yours.
        if yours >= SCORE_MIN && out.iter().any(|(n, s)| n.is_empty() && *s <= yours) {
            out.retain(|(n, _)| !n.is_empty());
        }
        out.into_iter().map(|(n, s)| (n.to_string(), s)).collect()
    }
}

fn unit(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt() + 1e-6;
    v.iter_mut().for_each(|x| *x /= n);
}

/// How white each pixel is: its darkest channel. Team colours, skies and
/// fire have a dark one; the icons and the ">" don't.
struct White {
    w: i32,
    h: i32,
    v: Vec<f32>,
}

impl White {
    fn of(img: &Image) -> Self {
        let v = img.bgra.chunks_exact(4).map(|p| p[0].min(p[1]).min(p[2]) as f32).collect();
        Self { w: img.width as i32, h: img.height as i32, v }
    }
    fn at(&self, x: i32, y: i32) -> f32 {
        self.v[(y.clamp(0, self.h - 1) * self.w + x.clamp(0, self.w - 1)) as usize]
    }
}

/// The ">" as two drawn strokes, less its average, at unit length.
fn arrow_shape() -> &'static [f32; AW * AH] {
    static ARROW: OnceLock<[f32; AW * AH]> = OnceLock::new();
    ARROW.get_or_init(|| {
        let (a, tip, b) = ((4.5f32, 4.0f32), (9.0f32, 9.5f32), (4.5f32, 15.0f32));
        let to_stroke = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let u = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (p.0 - a.0 - u * dx).hypot(p.1 - a.1 - u * dy)
        };
        let mut t = [0.0f32; AW * AH];
        for (i, v) in t.iter_mut().enumerate() {
            let p = ((i % AW) as f32, (i / AW) as f32);
            *v = (1.5 - to_stroke(p, a, tip).min(to_stroke(p, tip, b))).clamp(0.0, 1.0);
        }
        let mean = t.iter().sum::<f32>() / t.len() as f32;
        t.iter_mut().for_each(|v| *v -= mean);
        unit(&mut t);
        t
    })
}

/// The ">" nearest in looks, its box starting between `x0` and `x1` and its
/// middle within 4 px of `cy`: (left edge, middle).
fn find_arrow(m: &White, x0: i32, x1: i32, cy: i32) -> Option<(i32, i32)> {
    let shape = arrow_shape();
    let mut best = (ARROW_MIN, None);
    for mid in cy - 4..=cy + 4 {
        for x in x0.max(0)..=x1.min(m.w - AW as i32) {
            let mut px = [0.0f32; AW * AH];
            for (i, p) in px.iter_mut().enumerate() {
                *p = m.at(x + (i % AW) as i32, mid - AMID + (i / AW) as i32);
            }
            let mean = px.iter().sum::<f32>() / px.len() as f32;
            let len = px.iter().map(|p| (p - mean) * (p - mean)).sum::<f32>().sqrt();
            let s = px.iter().zip(shape).map(|(p, t)| (p - mean) * t).sum::<f32>() / (len + 1e-3);
            if s > best.0 {
                best = (s, Some((x, mid)));
            }
        }
    }
    best.1
}

/// Mirror an index at the edge without repeating the edge pixel.
fn mirror(i: i32, n: usize) -> usize {
    let n = n as i32;
    let i = if i < 0 { -i } else { i };
    (if i >= n { 2 * n - 2 - i } else { i }) as usize
}

/// 240 numbers for one icon box: for each cell of the grid, how much edge
/// runs in each of 8 directions. None when there is nothing in the box.
fn describe(px: &[f32; W * H]) -> Option<[f32; N]> {
    let mean = px.iter().sum::<f32>() / px.len() as f32;
    if (px.iter().map(|p| (p - mean) * (p - mean)).sum::<f32>() / px.len() as f32).sqrt() < FLAT {
        return None;
    }
    // A light blur (sigma 0.7): the video's own blur differs between frames.
    let mut k = [0.0f32; 7];
    for (i, v) in k.iter_mut().enumerate() {
        let d = i as f32 - 3.0;
        *v = (-d * d / (2.0 * 0.7 * 0.7)).exp();
    }
    let sum: f32 = k.iter().sum();
    let mut a = [0.0f32; W * H];
    let mut b = [0.0f32; W * H];
    for y in 0..H {
        for x in 0..W {
            a[y * W + x] = (0..7).map(|i| k[i] / sum * px[y * W + mirror(x as i32 + i as i32 - 3, W)]).sum();
        }
    }
    for y in 0..H {
        for x in 0..W {
            b[y * W + x] = (0..7).map(|i| k[i] / sum * a[mirror(y as i32 + i as i32 - 3, H) * W + x]).sum();
        }
    }
    let (lo, hi) = b.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    b.iter_mut().for_each(|v| *v = (*v - lo) / (hi - lo + 1e-3));
    let at = |x: i32, y: i32| b[mirror(y, H) * W + mirror(x, W)];
    let mut out = [0.0f32; N];
    let cell = ((W / CX) * (H / CY)) as f32;
    for y in 0..H as i32 {
        for x in 0..W as i32 {
            let gx = at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1) - at(x - 1, y - 1) - 2.0 * at(x - 1, y) - at(x - 1, y + 1);
            let gy = at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1) - at(x - 1, y - 1) - 2.0 * at(x, y - 1) - at(x + 1, y - 1);
            let mag = gx.hypot(gy);
            if mag < EDGE_MIN {
                continue;
            }
            // Shared between the two nearest directions.
            let dir = gy.atan2(gx).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU * DIRS as f32;
            let (d0, part) = (dir.floor(), dir - dir.floor());
            let c = (y as usize / (H / CY)) * CX + x as usize / (W / CX);
            out[(d0 as usize % DIRS) * CX * CY + c] += mag * (1.0 - part) / cell;
            out[((d0 as usize + 1) % DIRS) * CX * CY + c] += mag * part / cell;
        }
    }
    out.iter_mut().for_each(|v| *v = v.sqrt());
    unit(&mut out);
    Some(out)
}

/// Where in a row the ">" can be, as fractions of the frame width: at the
/// word that has it or, when OCR missed it, in the widest gap between words.
fn arrow_span(words: &[OcrWord]) -> Option<(f32, f32)> {
    if let Some(w) = words.iter().find(|w| w.text.contains('>')) {
        return Some((w.x, w.x + w.w));
    }
    let gap = |p: &[OcrWord]| p[1].x - (p[0].x + p[0].w);
    let p = words.windows(2).max_by(|a, b| gap(a).total_cmp(&gap(b)))?;
    // The same least gap as the detector's (`split_at_icon_gap`).
    (gap(p) >= 0.018).then(|| (p[0].x + p[0].w, p[1].x))
}

/// Icons of the rows OCR found in this killfeed read. `img` is the prepared
/// frame, `rect` the killfeed region's, `icon_left` how far left of the ">" the icon's
/// box starts. The icons are cut at the reference size.
pub fn read_icons(img: &Image, rect: [f32; 4], icon_left: i32, lines: &[OcrLine]) -> Vec<IconRead> {
    let rows: Vec<(f32, (f32, f32))> = regroup_rows(lines).iter().filter_map(|r| Some((row_y(&r.words), arrow_span(&r.words)?))).collect();
    if rows.is_empty() {
        return Vec::new();
    }
    // The region in whole reference pixels; only a strip per row is cut.
    let (fw, fh) = (img.width as f32, img.height as f32);
    let (left, top) = ((rect[0] * fw) as i32, (rect[1] * fh) as i32);
    let (right, bottom) = (((rect[0] + rect[2]) * fw).min(fw) as i32, ((rect[1] + rect[3]) * fh).min(fh) as i32);
    let taught = crate::taught::current();
    let mut out = Vec::new();
    for (y, (a, b)) in rows {
        let (a, b, cy) = ((a * fw - ARROW_REACH) as i32, (b * fw + ARROW_REACH) as i32, (y * fh).round() as i32);
        let (x0, x1) = ((a - icon_left - 1).max(left), b.min(right));
        let (y0, y1) = ((cy - STRIP).max(top), (cy + STRIP).min(bottom));
        if x1 - x0 < AW as i32 || y1 <= y0 {
            continue;
        }
        // Half a pixel in: the crop rounds down to whole pixels.
        let strip = [(x0 as f32 + 0.5) / fw, (y0 as f32 + 0.5) / fh, (x1 - x0) as f32 / fw, (y1 - y0) as f32 / fh];
        let m = White::of(&hud_crop(img, strip, 1.0, hud_anchor("killfeed")));
        let Some((ax, ay)) = find_arrow(&m, a - x0, b - x0 - AW as i32, cy - y0) else { continue };
        let cut = Cut::beside(&m, ax, ay, icon_left);
        let headshot = has_headshot_marker(&m, ax, ay, icon_left);
        let mut best = Known::get().rank(&cut.describe(), taught.icons());
        best.truncate(3);
        if !best.is_empty() {
            out.push(IconRead { y, best, headshot, cut: Some(cut) });
        }
    }
    out
}

/// Centre of a row: the middle one of its words, so one bad box doesn't move it.
fn row_y(words: &[OcrWord]) -> f32 {
    let mut ys: Vec<f32> = words.iter().map(|w| w.cy()).collect();
    ys.sort_by(f32::total_cmp);
    let n = ys.len();
    if n == 0 { 0.0 } else { (ys[(n - 1) / 2] + ys[n / 2]) / 2.0 }
}

/// Reads of one row added up.
#[derive(Debug, Clone, Default)]
pub struct Votes {
    reads: Vec<Vec<(String, f32)>>,
}

impl Votes {
    /// Plenty for a row's time on screen (about 25 reads).
    const MAX: usize = 60;

    pub fn add(&mut self, r: &IconRead) {
        if !r.best.is_empty() && self.reads.len() < Self::MAX {
            self.reads.push(r.best.clone());
        }
    }

    /// The weapon, once the reads agree clearly enough; None = can't tell.
    pub fn weapon(&self) -> Option<&str> {
        // A name's score: the average of its best half of the reads, as a
        // busy background spoils some. A read that doesn't list the name
        // counts as much as the last one it does list (it can't be more).
        let mut names: Vec<&str> = self.reads.iter().flatten().map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        let keep = self.reads.len().div_ceil(2);
        let mut ranked: Vec<(&str, f32)> = names
            .into_iter()
            .map(|n| {
                let mut s: Vec<f32> = self.reads.iter().filter_map(|r| r.iter().find(|(m, _)| m == n).or(r.last()).map(|(_, s)| *s)).collect();
                s.sort_by(|a, b| b.total_cmp(a));
                (n, s[..keep].iter().sum::<f32>() / keep as f32)
            })
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let (name, score) = *ranked.first()?;
        let next = ranked.get(1).map_or(0.0, |r| r.1);
        if name.is_empty() || score < SCORE_MIN || score - next < MARGIN_MIN {
            return None;
        }
        // Clear reads of something else (a neighbouring row's icon) mean the
        // row was mixed up: a clear majority must say the same.
        let clear: Vec<&str> = self.reads.iter().filter(|r| r[0].1 >= SCORE_MIN).map(|r| r[0].0.as_str()).collect();
        let same = clear.iter().filter(|n| **n == name).count();
        (same as f32 >= clear.len() as f32 * AGREE_MIN).then_some(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white shape on a dark box, from a test of each pixel.
    fn draw(f: impl Fn(f32, f32) -> bool) -> [f32; W * H] {
        let mut p = [20.0; W * H];
        for (i, v) in p.iter_mut().enumerate() {
            if f((i % W) as f32, (i / W) as f32) {
                *v = 255.0;
            }
        }
        p
    }
    fn ring(x: f32, y: f32) -> bool {
        let d = (x - 18.0).hypot(y - 15.0);
        (7.0..11.0).contains(&d)
    }
    fn slash(x: f32, y: f32) -> bool {
        (x - y - 3.0).abs() < 2.0
    }
    fn tee(x: f32, y: f32) -> bool {
        (4.0..9.0).contains(&y) || (y >= 9.0 && (16.0..21.0).contains(&x))
    }
    fn bars(x: f32, _: f32) -> bool {
        (x as i32) % 12 < 5
    }
    fn known(shapes: &[(&str, [f32; W * H])]) -> Known {
        let ds: Vec<_> = shapes.iter().map(|(n, p)| (n.to_string(), describe(p).unwrap())).collect();
        let mean: Vec<f32> = (0..N).map(|i| ds.iter().map(|d| d.1[i]).sum::<f32>() / ds.len() as f32).collect();
        let icons = ds
            .into_iter()
            .map(|(n, d)| {
                let mut v: Vec<f32> = d.iter().zip(&mean).map(|(a, m)| a - m).collect();
                unit(&mut v);
                (n, v)
            })
            .collect();
        Known { mean, icons }
    }
    fn read(best: &[(&str, f32)]) -> IconRead {
        IconRead { y: 0.05, best: best.iter().map(|(n, s)| (n.to_string(), *s)).collect(), headshot: false, cut: None }
    }
    fn votes(reads: &[&[(&str, f32)]]) -> Votes {
        let mut v = Votes::default();
        reads.iter().for_each(|r| v.add(&read(r)));
        v
    }

    #[test]
    fn a_descriptor_ignores_brightness_and_tells_shapes_apart() {
        let a = describe(&draw(ring)).unwrap();
        let mut faded = draw(ring);
        faded.iter_mut().for_each(|p| *p = *p * 0.5 + 60.0);
        assert!(dot(&a, &describe(&faded).unwrap()) > 0.99);
        assert!(dot(&a, &describe(&draw(slash)).unwrap()) < 0.8);
        assert!((dot(&a, &a) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn an_empty_box_has_no_descriptor() {
        assert!(describe(&[90.0; W * H]).is_none());
    }

    #[test]
    fn a_known_shape_is_named_and_an_unknown_one_is_not() {
        let k = known(&[("Ring", draw(ring)), ("Slash", draw(slash)), ("Tee", draw(tee))]);
        let named = |p: [f32; W * H]| {
            let mut v = Votes::default();
            for _ in 0..5 {
                v.add(&IconRead { y: 0.0, best: k.rank(&[describe(&p).unwrap()], &[]), headshot: false, cut: None });
            }
            v.weapon().map(str::to_string)
        };
        assert_eq!(named(draw(ring)).as_deref(), Some("Ring"));
        assert_eq!(named(draw(tee)).as_deref(), Some("Tee"));
        assert_eq!(named(draw(bars)), None);
    }

    #[test]
    fn the_arrow_leads_to_the_icon() {
        // A frame with one row: a shape, then ">" drawn as two strokes.
        let (w, h) = (1920usize, 1080usize);
        let mut img = Image { width: w as u32, height: h as u32, bgra: vec![20; w * h * 4] };
        let (ax, ay) = (1700i32, 60i32);
        let mut put = |x: i32, y: i32| {
            let o = (y as usize * w + x as usize) * 4;
            img.bgra[o..o + 3].fill(255);
        };
        for y in 0..H as i32 {
            for x in 0..W as i32 {
                if ring(x as f32, y as f32) {
                    put(ax - ICON_LEFT + x, ay - 15 + y);
                }
            }
        }
        for y in 4..=15 {
            let x = 4 + ((5.5 - (y as f32 - 9.5).abs()) * 0.82).round() as i32;
            put(ax + x, ay - AMID + y);
            put(ax + x + 1, ay - AMID + y);
        }
        let rect = [0.62, 0.014, 0.38, 0.156];
        let m = White::of(&hud_crop(&img, rect, 1.0, hud_anchor("killfeed")));
        let (ox, oy) = (1190, 15);
        let (x, y) = find_arrow(&m, ax - ox - 14, ax - ox + 14, ay - oy + 2).expect("arrow");
        assert!((x - (ax - ox)).abs() <= 1 && (y - (ay - oy)).abs() <= 1, "{x},{y}");
        let k = known(&[("Ring", draw(ring)), ("Slash", draw(slash)), ("Tee", draw(tee))]);
        let best = k.rank(&Cut::beside(&m, x, y, ICON_LEFT).describe(), &[]);
        assert_eq!(best[0].0, "Ring");
        assert!(best[0].1 > 0.95);
        // And through the words OCR gives for the row.
        let word = |t: &str, x: f32, w: f32| OcrWord { text: t.into(), x: x / 1920.0, y: 50.0 / 1080.0, w: w / 1920.0, h: 20.0 / 1080.0, rgb: None };
        let row = |ws: Vec<OcrWord>| vec![OcrLine::from_words(ws)];
        let r = read_icons(&img, rect, ICON_LEFT, &row(vec![word("Ann", 1600.0, 50.0), word(">", 1704.0, 6.0), word("Bob", 1722.0, 60.0)]));
        assert_eq!(r.len(), 1);
        assert!((r[0].y - 60.0 / 1080.0).abs() < 1e-4 && r[0].best.len() == 3);
        // Without the ">": found in the gap.
        assert_eq!(read_icons(&img, rect, ICON_LEFT, &row(vec![word("Ann", 1600.0, 50.0), word("Bob", 1722.0, 60.0)])), r);
        // No row, no read.
        assert!(read_icons(&img, rect, ICON_LEFT, &row(vec![word("Ann", 1600.0, 50.0)])).is_empty());
    }

    #[test]
    fn reads_that_agree_name_the_weapon() {
        assert_eq!(votes(&[]).weapon(), None);
        assert_eq!(votes(&[&[("A", 0.93), ("B", 0.5)], &[("A", 0.9), ("C", 0.4)]]).weapon(), Some("A"));
        // Spoiled reads don't take it away.
        assert_eq!(votes(&[&[("A", 0.93), ("B", 0.5)], &[("A", 0.9), ("B", 0.4)], &[("B", 0.3), ("C", 0.2)], &[("C", 0.4), ("B", 0.3)]]).weapon(), Some("A"));
    }

    #[test]
    fn unclear_reads_name_nothing() {
        // Two reads that disagree, however sure each is.
        assert_eq!(votes(&[&[("A", 0.97), ("B", 0.3)], &[("B", 0.88), ("A", 0.3)]]).weapon(), None);
        // Too low, and too close to the next.
        assert_eq!(votes(&[&[("A", 0.7), ("B", 0.3)], &[("A", 0.72), ("B", 0.3)]]).weapon(), None);
        assert_eq!(votes(&[&[("A", 0.9), ("B", 0.88)], &[("A", 0.9), ("B", 0.87)]]).weapon(), None);
        // Not a weapon.
        assert_eq!(votes(&[&[("", 0.95), ("B", 0.3)], &[("", 0.96), ("B", 0.3)]]).weapon(), None);
    }

    /// A shape as cut from the screen, `off` pixels to the right.
    fn cut(f: impl Fn(f32, f32) -> bool, off: f32) -> Cut {
        Cut((0..Cut::W * Cut::H).map(|i| if f((i % Cut::W) as f32 - 1.0 - off, (i / Cut::W) as f32 - 1.0) { 255 } else { 20 }).collect())
    }

    #[test]
    fn an_icon_you_named_is_known_from_then_on() {
        let c = cut(bars, 0.0);
        assert_eq!(c.weapon(&[]), None);
        let taught = vec![("Stripes".to_string(), c.features().unwrap())];
        assert_eq!(cut(bars, 1.0).weapon(&taught).as_deref(), Some("Stripes"), "a pixel off too");
        assert_eq!(cut(tee, 0.0).weapon(&taught), None);
        // Named as no weapon: not asked about, and not a weapon either.
        assert_eq!(c.weapon(&[(String::new(), c.features().unwrap())]), None);
        assert_eq!(Cut::from_text(&c.to_text()), Some(c));
        assert_eq!(Cut::from_text("AAAA"), None);
    }

    #[test]
    fn your_name_wins_over_the_apps_no_weapon() {
        let k = known(&[("", draw(bars)), ("Ring", draw(ring)), ("Tee", draw(tee))]);
        let d = [describe(&draw(bars)).unwrap()];
        assert_eq!(k.rank(&d, &[])[0].0, "");
        let yours = vec![("Stripes".to_string(), k.apart(&d[0]))];
        let r = k.rank(&d, &yours);
        assert!(r[0].0 == "Stripes" && r.iter().all(|x| !x.0.is_empty()));
    }

    #[test]
    fn what_passes_behind_an_icon_goes() {
        let bright = |on: bool| cut(move |x, y| ring(x, y) || on && y < 12.0, 0.0);
        assert_eq!(Cut::middle(&[bright(false), bright(true), bright(false)]), Some(bright(false)));
        assert_eq!(Cut::middle(&[]), None);
    }

    #[test]
    fn the_data_file_loads() {
        let k = Known::get();
        assert!(k.icons.len() > 40);
        assert!(k.icons.iter().any(|(n, _)| n.is_empty()));
        for (n, v) in &k.icons {
            assert!((dot(v, v).sqrt() - 1.0).abs() < 0.01, "{n}");
        }
    }

    #[test]
    fn an_icon_over_stripes_is_known_without_them() {
        // A white cross; then the same with bright stripes behind it.
        let cross = |x: usize, y: usize| (14..22).contains(&x) || (12..18).contains(&y);
        let cut = |back: &dyn Fn(usize) -> u8| Cut((0..Cut::W * Cut::H).map(|i| if cross(i % Cut::W, i / Cut::W) { 250 } else { back(i % Cut::W) }).collect());
        let taught = vec![("Cross".to_string(), cut(&|_| 10).features().unwrap())];
        let striped = cut(&|x| if x % 6 < 3 { 95 } else { 5 });
        assert!(Known::get().rank(&striped.describe(), &taught)[0].1 < SCORE_MIN);
        assert_eq!(striped.weapon(&taught).as_deref(), Some("Cross"));
        assert!(!striped.is_nothing(&taught) && Cut(vec![90; Cut::W * Cut::H]).is_nothing(&[]));
    }
}
