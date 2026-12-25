//! The faint parts of a scoreboard row: the player's "#1234" and the club tag
//! in its box. Windows OCR garbles both, but the game always draws them in the
//! same type at the same size, on whole pixels, so they're matched against
//! its glyphs (`idents.txt`) instead.

use crate::ocr::Image;
use std::sync::OnceLock;

/// Rows of the piece of a row that's read, centred on it.
const ROWS: usize = 26;
/// How far into a player's row the tag and name begin, and how much is read.
const FROM: usize = 36;
const WIDTH: usize = 420;
const ID_ROWS: usize = 18;
const CLUB_ROWS: usize = 15;
/// A glyph must be at least this alike, and this much more than the next one.
const ALIKE: f32 = 0.8;
const CLEAR: f32 = 0.03;

struct Glyph {
    c: char,
    w: usize,
    ink: Vec<f32>,
}

struct Glyphs {
    id: Vec<Glyph>,
    club: Vec<Glyph>,
}

fn glyphs() -> &'static Glyphs {
    static G: OnceLock<Glyphs> = OnceLock::new();
    G.get_or_init(|| {
        let mut g = Glyphs { id: Vec::new(), club: Vec::new() };
        for l in include_str!("idents.txt").lines().filter(|l| !l.starts_with("# ")) {
            let mut p = l.split(' ');
            let (Some(kind), Some(c), Some(w), Some(hex)) = (p.next(), p.next().and_then(|c| c.chars().next()), p.next().and_then(|w| w.parse().ok()), p.next()) else { continue };
            let ink = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).map(|v| v as f32 / 255.0).collect();
            let to = if kind == "id" { &mut g.id } else { &mut g.club };
            to.push(Glyph { c, w, ink });
        }
        g
    })
}

/// Where the board's rows are, found from your own row: the white one, always
/// first. x is the rows' left edge, y your row's centre, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnRow {
    pub x: usize,
    pub y: f32,
}

fn dimmest(img: &Image, x: usize, y: usize) -> u8 {
    let i = (y * img.width as usize + x) * 4;
    img.bgra.get(i..i + 3).map_or(0, |p| p[0].min(p[1]).min(p[2]))
}

/// Your row on a 1080p frame, if a scoreboard is up.
pub fn own_row(img: &Image) -> Option<OwnRow> {
    if (img.width, img.height) != (1920, 1080) {
        return None;
    }
    let white = |y: usize| (1000..1250).filter(|&x| dimmest(img, x, y) > 200).count() > 137;
    let mut y = 150;
    while y < 300 {
        let top = y;
        while y < 300 && white(y) {
            y += 1;
        }
        if (34..=46).contains(&(y - top)) {
            // Along its top edge there's no text in the way.
            let mut x = 1000;
            while x > 200 && dimmest(img, x - 1, top + 3) > 180 {
                x -= 1;
            }
            return Some(OwnRow { x, y: (top + y - 1) as f32 / 2.0 });
        }
        y += 1;
    }
    None
}

/// How much ink each pixel of a row has: 0 the row's own colour, 1 full white
/// (black on your white row).
fn ink(img: &Image, row: OwnRow, y: f32) -> Option<Vec<f32>> {
    let top = ((y + 0.5).floor() as usize).checked_sub(ROWS / 2)?;
    let left = row.x + FROM;
    if top + ROWS > img.height as usize || left + WIDTH > img.width as usize {
        return None;
    }
    let px: Vec<f32> = (0..ROWS * WIDTH).map(|i| dimmest(img, left + i % WIDTH, top + i / WIDTH) as f32).collect();
    let mut edge: Vec<f32> = px[..3 * WIDTH].iter().chain(&px[(ROWS - 3) * WIDTH..]).copied().collect();
    edge.sort_by(f32::total_cmp);
    let bg = edge[edge.len() / 2];
    Some(px.into_iter().map(|p| if bg > 150.0 { (bg - p) / bg } else { (p - bg) / (255.0 - bg) }).collect())
}

/// How alike a glyph and the ink at (x, y) are, whatever the ink's strength.
fn alike(s: &[f32], g: &Glyph, rows: usize, x: usize, y: usize) -> f32 {
    if x + g.w > WIDTH || y + rows > ROWS {
        return 0.0;
    }
    let n = (g.w * rows) as f32;
    let at = |i: usize| s[(y + i / g.w) * WIDTH + x + i % g.w];
    let (mut a, mut b) = (0.0, 0.0);
    for i in 0..g.w * rows {
        a += at(i);
        b += g.ink[i];
    }
    let (ma, mb) = (a / n, b / n);
    let (mut ab, mut aa, mut bb) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..g.w * rows {
        let (p, q) = (at(i) - ma, g.ink[i] - mb);
        ab += p * q;
        aa += p * p;
        bb += q * q;
    }
    // Hardly any ink at all: noise.
    if aa / n < 0.0004 {
        return 0.0;
    }
    ab / (aa * bb).sqrt()
}

/// The "#1234" of a row, and the y its top is at.
fn read_id(s: &[f32]) -> Option<(String, usize)> {
    let g = &glyphs().id;
    let hash = g.iter().find(|g| g.c == '#')?;
    let mut at: Vec<(f32, usize, usize)> = (1..=5)
        .flat_map(|y| (0..WIDTH - 50).map(move |x| (x, y)))
        .map(|(x, y)| (alike(s, hash, ID_ROWS, x, y), x, y))
        .filter(|h| h.0 >= 0.7)
        .collect();
    at.sort_by(|a, b| b.0.total_cmp(&a.0));
    let read = |&(first, x, y): &(f32, usize, usize)| -> Option<(f32, String)> {
        let (mut x, mut sum, mut id) = (x + hash.w, first, String::new());
        for _ in 0..4 {
            let mut best: Vec<(f32, &Glyph)> = g.iter().filter(|g| g.c != '#').map(|g| (alike(s, g, ID_ROWS, x, y), g)).collect();
            best.sort_by(|a, b| b.0.total_cmp(&a.0));
            if best[0].0 < ALIKE || best[0].0 - best[1].0 < CLEAR {
                return None;
            }
            id.push(best[0].1.c);
            sum += best[0].0;
            x += best[0].1.w;
        }
        Some((sum, id))
    };
    at.iter().take(6).filter_map(|h| read(h).map(|(v, id)| (v, id, h.2))).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, id, y)| (id, y))
}

/// The club tag's box: a line across above the letters and one below, from
/// the same place. (left, right, how strong its ink is)
fn club_box(s: &[f32], id_y: usize) -> Option<(usize, usize, f32)> {
    let mut best: Option<(usize, usize, f32)> = None;
    for top in id_y.saturating_sub(2)..=id_y + 1 {
        for gap in [18, 19] {
            if top + gap >= ROWS {
                continue;
            }
            let line = |x: usize| s[top * WIDTH + x].min(s[(top + gap) * WIDTH + x]);
            let Some(l) = (1..12).find(|&x| line(x) > 0.12) else { continue };
            let r = (l..WIDTH).find(|&x| line(x) <= 0.12).unwrap_or(WIDTH);
            let ink = (l..r).map(line).sum::<f32>() / (r - l) as f32;
            if (14..90).contains(&(r - l)) && best.is_none_or(|b| ink > b.2) {
                best = Some((l, r, ink));
            }
        }
    }
    best
}

/// The letters that fill the box exactly, the most alike together.
/// They start a row lower than the "#1234".
fn read_club(s: &[f32], id_y: usize) -> Option<String> {
    let (l, r, _) = club_box(s, id_y)?;
    // The box's soft edge can hide or add a column.
    [4, 3, 5].into_iter().filter_map(|pad| fill(s, l + 4, r.checked_sub(pad)?, id_y + 1, pad != 4)).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, tag)| tag)
}

/// The letters that fill x `from` to `to`, and how alike they are.
fn fill(s: &[f32], from: usize, to: usize, y: usize, off: bool) -> Option<(f32, String)> {
    if to <= from {
        return None;
    }
    let g = &glyphs().club;
    // best[x]: the letters up to x, how alike they are (by width), the worst one.
    let mut best: Vec<Option<(f32, f32, String)>> = vec![None; to - from + 1];
    best[0] = Some((0.0, 1.0, String::new()));
    for x in 0..to - from {
        let Some((sum, worst, tag)) = best[x].clone() else { continue };
        for g in g.iter().filter(|g| x + g.w <= to - from) {
            let a = alike(s, g, CLUB_ROWS, from + x, y);
            let v = sum + a * g.w as f32;
            if best[x + g.w].as_ref().is_none_or(|b| v > b.0) {
                best[x + g.w] = Some((v, worst.min(a), format!("{tag}{}", g.c)));
            }
        }
    }
    let (sum, worst, tag) = best.pop()??;
    let mean = sum / (to - from) as f32 - if off { 0.02 } else { 0.0 };
    (worst >= 0.75 && (1..=5).contains(&tag.len())).then_some((mean, tag))
}

/// What a row says besides the name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ident {
    pub club: Option<String>,
    pub id: Option<String>,
    /// The club's box, read or not: from and to which x of the frame.
    pub boxed: Option<(usize, usize)>,
}

/// Read the row whose centre is at `y` pixels.
pub fn read(img: &Image, own: OwnRow, y: f32) -> Ident {
    let Some(s) = ink(img, own, y) else { return Ident::default() };
    let Some((id, id_y)) = read_id(&s) else { return Ident::default() };
    Ident { club: read_club(&s, id_y), id: Some(id), boxed: club_box(&s, id_y).map(|(l, r, _)| (own.x + FROM + l, own.x + FROM + r)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(img: &mut Image, white: bool, x: usize, y: usize, ink: f32) {
        let c = if white { [255.0 * (1.0 - ink); 3] } else { [170.0, 125.0, 5.0].map(|b| b + (255.0 - b) * ink) };
        let i = (y * img.width as usize + x) * 4;
        img.bgra[i..i + 3].copy_from_slice(&c.map(|v| v as u8));
    }

    /// Writes `s` and returns where it ended.
    #[allow(clippy::too_many_arguments)]
    fn text(img: &mut Image, white: bool, glyphs: &[Glyph], rows: usize, s: &str, mut x: usize, y: usize) -> usize {
        for c in s.chars() {
            let g = glyphs.iter().find(|g| g.c == c).unwrap();
            for (i, v) in g.ink.iter().enumerate().take(rows * g.w) {
                put(img, white, x + i % g.w, y + i / g.w, v * 0.5);
            }
            x += g.w;
        }
        x
    }

    /// A frame with a scoreboard's rows: yours white, the next one blue. Text
    /// is drawn with the glyphs, half as strong as a name.
    fn frame(own_y: usize, rows: &[(&str, &str)]) -> Image {
        let (w, h) = (1920usize, 1080usize);
        let mut img = Image { width: w as u32, height: h as u32, bgra: vec![40; w * h * 4] };
        for (r, (club, id)) in rows.iter().enumerate() {
            let y0 = own_y + 44 * r;
            let white = r == 0;
            for y in y0 - 20..y0 + 20 {
                (264..1310).for_each(|x| put(&mut img, white, x, y, 0.0));
            }
            let mut x = 308;
            if !club.is_empty() {
                let end = text(&mut img, white, &glyphs().club, CLUB_ROWS, club, x, y0 - 8) + 4;
                for bx in 304..end {
                    put(&mut img, white, bx, y0 - 10, 0.5);
                    put(&mut img, white, bx, y0 + 8, 0.5);
                }
                x = end + 4;
            }
            text(&mut img, white, &glyphs().id, ID_ROWS, &format!("#{id}"), x + 60, y0 - 9);
        }
        img
    }

    #[test]
    fn ids_and_clubs_are_read_wherever_the_board_is() {
        for y in [192, 218, 246] {
            let rows = [("K9", "1470"), ("GAMMA", "9036"), ("", "2581"), ("X4I1", "0777")];
            let img = frame(y, &rows);
            let own = own_row(&img).unwrap();
            assert_eq!((own.x, own.y), (264, y as f32 - 0.5));
            for (r, (club, id)) in rows.iter().enumerate() {
                let got = read(&img, own, own.y + 44.0 * r as f32);
                assert_eq!((got.club.as_deref().unwrap_or(""), got.id.as_deref(), got.boxed.is_some()), (*club, Some(*id), !club.is_empty()), "row {r} at {y}");
            }
            // No row there: nothing.
            assert_eq!(read(&img, own, own.y + 44.0 * 6.0), Ident::default());
        }
    }

    #[test]
    fn no_board_no_row() {
        assert!(own_row(&Image { width: 1920, height: 1080, bgra: vec![40; 1920 * 1080 * 4] }).is_none());
        assert!(own_row(&Image { width: 1280, height: 720, bgra: vec![255; 1280 * 720 * 4] }).is_none());
    }
}
