//! The kill feed as the game drew it before its late 2025 redesign: every row
//! climbs to the right, the top one steepest, and the weapon icon sits a
//! little further from the ">". Such a feed is straightened before it is read.

use crate::ocr::Image;

/// How a video's kill feed is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feed {
    #[default]
    Level,
    Tilted,
}

/// Where the icon's box starts left of the ">" box, in 1080p pixels.
const ICON_LEFT_TILTED: i32 = 52;

/// The latest video seen with a tilted feed is of 25 August 2025; those of
/// December 2026 are level. Until 1 September 2025 it was surely tilted.
const TILTED_UNTIL: i64 = 1_756_684_800_000;
/// Before 1 August 2025 there is no doubt.
pub const SURELY_TILTED: i64 = 1_754_006_400_000;

impl Feed {
    /// The likely one for a video of this time, when its own icons don't say.
    pub fn likely(at_ms: i64) -> Self {
        if at_ms < TILTED_UNTIL { Feed::Tilted } else { Feed::Level }
    }

    pub fn icon_left(self) -> i32 {
        match self {
            Feed::Level => crate::weapon::ICON_LEFT,
            Feed::Tilted => ICON_LEFT_TILTED,
        }
    }
}

// Measured on 1080p frames of April and July 2025.
/// Where the rows end, from the right edge.
const RIGHT: f32 = 65.0;
/// How steep a row ending at height `ROW_AT` is, and how much less for every
/// pixel further down.
const STEEP: f32 = 0.112;
const ROW_AT: f32 = 54.0;
const EASES: f32 = 0.00025;
/// The part of the frame that is straightened: a little more than the feed.
const LEFT_OF_FEED: f32 = 0.60;
const BELOW_FEED: f32 = 0.19;

/// The frame with its kill feed straightened (the rest is left alone).
pub fn level(raw: &Image) -> Image {
    let (w, h) = (raw.width as usize, raw.height as usize);
    let u = h as f32 / 1080.0;
    let right = w as f32 - RIGHT * u;
    let mut out = raw.clone();
    let x0 = (w as f32 * LEFT_OF_FEED) as usize;
    for y in 0..(h as f32 * BELOW_FEED) as usize {
        let steep = STEEP - EASES * (y as f32 / u - ROW_AT);
        for x in x0..w {
            let from = (y as f32 + steep * (right - x as f32)).clamp(0.0, h as f32 - 1.0);
            let (a, part) = (from as usize, from.fract());
            let b = (a + 1).min(h - 1);
            for c in 0..3 {
                let (p, q) = (raw.bgra[(a * w + x) * 4 + c] as f32, raw.bgra[(b * w + x) * 4 + c] as f32);
                out.bgra[(y * w + x) * 4 + c] = (p + (q - p) * part).round() as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_climbing_row_comes_out_level() {
        for (w, h) in [(1920usize, 1080usize), (2560, 1440)] {
            let u = h as f32 / 1080.0;
            let mut img = Image { width: w as u32, height: h as u32, bgra: vec![0; w * h * 4] };
            // A line as the top row runs: up to height 54 at its right end.
            let right = w as f32 - RIGHT * u;
            for x in (1300.0 * u) as usize..right as usize {
                let y = (54.0 * u + STEEP * (right - x as f32)).round() as usize;
                for d in 0..3 {
                    img.bgra[((y + d) * w + x) * 4..][..3].fill(255);
                }
            }
            let flat = level(&img);
            let middle = |x: usize| {
                let lit: Vec<usize> = (0..200).filter(|&y| flat.bgra[(y * w + x) * 4] > 128).collect();
                lit.iter().sum::<usize>() as f32 / lit.len().max(1) as f32
            };
            let (a, b) = (middle((1320.0 * u) as usize), middle((1840.0 * u) as usize));
            assert!((a - b).abs() < 1.6 && (b / u - 54.0).abs() < 2.0, "{a} {b}");
        }
    }
}
