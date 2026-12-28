//! What an edited clip looks like: the output's size, and the layers drawn on
//! it from back to front. Nothing here is about one game or about Windows;
//! `render` does the drawing. Titles, logos and banners all arrive as
//! pictures, so the preview and the video show the same thing.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// A place in the output or in the recording, as fractions of its size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const FULL: Rect = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };

    pub fn valid(&self) -> bool {
        [self.x, self.y, self.w, self.h].iter().all(|v| v.is_finite()) && self.w > 0.0 && self.h > 0.0
    }

    fn inside_frame(&self) -> bool {
        const E: f32 = 1e-3;
        self.x >= -E && self.y >= -E && self.x + self.w <= 1.0 + E && self.y + self.h <= 1.0 + E
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Layer {
    /// A piece of the recording (all of it, or the kill feed...).
    Video { crop: Rect, place: Rect },
    /// One of the pictures given along with the scene. It may hang over the
    /// edge of the output.
    Picture { index: usize, place: Rect, #[serde(default = "opaque")] opacity: f32 },
}

fn opaque() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub width: u32,
    pub height: u32,
    /// Red, green and blue behind every layer.
    #[serde(default)]
    pub background: [u8; 3],
    pub layers: Vec<Layer>,
}

/// H.264 needs even sizes, and encoders stop at 4096.
const MIN_SIDE: u32 = 64;
const MAX_SIDE: u32 = 4096;

impl Scene {
    /// The recording as it is, filling the output.
    pub fn plain(width: u32, height: u32) -> Self {
        Self { width, height, background: [0; 3], layers: vec![Layer::Video { crop: Rect::FULL, place: Rect::FULL }] }
    }

    /// Can this be drawn, given `pictures` pictures?
    pub fn check(&self, pictures: usize) -> Result<()> {
        for side in [self.width, self.height] {
            if side % 2 != 0 || !(MIN_SIDE..=MAX_SIDE).contains(&side) {
                bail!("a video can't be {}x{}", self.width, self.height);
            }
        }
        for l in &self.layers {
            match l {
                Layer::Video { crop, place } if crop.valid() && crop.inside_frame() && place.valid() => {}
                Layer::Picture { index, place, opacity } if *index < pictures && place.valid() && (0.0..=1.0).contains(opacity) => {}
                _ => bail!("a layer of the clip is out of place: {l:?}"),
            }
        }
        Ok(())
    }

    /// Bits per second: 1080p at 60 fps gets 16 Mbit, other sizes in
    /// proportion.
    pub fn bitrate(&self, fps: f64) -> u32 {
        let pixels = self.width as f64 * self.height as f64 * fps.clamp(24.0, 120.0);
        (pixels / (1920.0 * 1080.0 * 60.0) * 16e6).clamp(1.5e6, 60e6) as u32
    }
}

/// Which frames of a file make up the stretch [from, to), and when each one
/// shows, counted from the start of the stretch. All times share one unit.
#[derive(Debug, Clone, Copy)]
pub struct Stretch {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Before,
    At(i64),
    After,
}

impl Stretch {
    /// A frame belongs to the stretch if most of it lies inside.
    pub fn place(&self, ts: i64, dur: i64) -> Frame {
        let mid = ts + dur / 2;
        if mid < self.from {
            Frame::Before
        } else if mid >= self.to {
            Frame::After
        } else {
            Frame::At((ts - self.from).max(0))
        }
    }
}

/// Decoded sound of one file, handed out as an unbroken run from a chosen
/// moment: silence where the file has none. Counted in frames (one sample per
/// channel), 16-bit stereo.
#[derive(Debug)]
pub struct SoundRun {
    /// The next frame to hand out.
    next: i64,
    /// Where `held` starts.
    held_at: i64,
    held: Vec<u8>,
    /// Where the sound put in last ended.
    put_end: Option<i64>,
}

/// Bytes per frame.
pub const SOUND_BLOCK: usize = 4;
/// Times off by less than this (10 ms) are rounding, not a gap.
const SOUND_JITTER: i64 = 480;

impl SoundRun {
    pub fn new(from: i64) -> Self {
        Self { next: from, held_at: from, held: Vec::new(), put_end: None }
    }

    fn held_end(&self) -> i64 {
        self.held_at + (self.held.len() / SOUND_BLOCK) as i64
    }

    /// Does handing out `n` more need more input first?
    pub fn wants(&self, n: i64) -> bool {
        self.held_end() < self.next + n
    }

    /// Takes in sound that starts at frame `at`.
    pub fn put(&mut self, at: i64, pcm: &[u8]) {
        let at = self.put_end.filter(|e| (at - e).abs() <= SOUND_JITTER).unwrap_or(at);
        self.put_end = Some(at + (pcm.len() / SOUND_BLOCK) as i64);
        if self.held.is_empty() {
            self.held_at = at;
        } else if at > self.held_end() {
            let gap = (at - self.held_end()) as usize;
            self.held.resize(self.held.len() + gap * SOUND_BLOCK, 0);
        }
        self.held.extend_from_slice(pcm);
        // Before the start: not needed.
        let early = (self.next - self.held_at).clamp(0, (self.held.len() / SOUND_BLOCK) as i64);
        self.held.drain(..early as usize * SOUND_BLOCK);
        self.held_at += early;
    }

    /// The next `n` frames.
    pub fn take(&mut self, n: i64) -> Vec<u8> {
        let n = n.max(0);
        let mut out = vec![0u8; n as usize * SOUND_BLOCK];
        let lead = (self.held_at - self.next).clamp(0, n);
        let have = (n - lead).min((self.held.len() / SOUND_BLOCK) as i64);
        if have > 0 {
            let (a, len) = (lead as usize * SOUND_BLOCK, have as usize * SOUND_BLOCK);
            out[a..a + len].copy_from_slice(&self.held[..len]);
            self.held.drain(..len);
            self.held_at += have;
        }
        self.next += n;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_that_cannot_be_drawn_are_refused() {
        let mut s = Scene::plain(1080, 1920);
        assert!(s.check(0).is_ok());
        s.layers.push(Layer::Picture { index: 0, place: Rect { x: -0.1, y: 0.9, w: 1.2, h: 0.2 }, opacity: 0.5 });
        assert!(s.check(0).is_err(), "no such picture");
        assert!(s.check(1).is_ok(), "a picture may hang over the edge");
        s.layers.push(Layer::Video { crop: Rect { x: 0.8, y: 0.0, w: 0.4, h: 0.2 }, place: Rect::FULL });
        assert!(s.check(1).is_err(), "crop outside the recording");
        assert!(Scene::plain(1081, 1920).check(0).is_err());
        assert!(Scene::plain(0, 0).check(0).is_err());
        assert!(Scene::plain(7680, 4320).check(0).is_err());
    }

    #[test]
    fn scenes_come_from_the_interface() {
        let s: Scene = serde_json::from_str(
            r#"{"width":1080,"height":1920,"layers":[{"kind":"video","crop":{"x":0,"y":0,"w":1,"h":1},"place":{"x":0,"y":0.2,"w":1,"h":0.4}},{"kind":"picture","index":0,"place":{"x":0,"y":0,"w":1,"h":0.1}}]}"#,
        )
        .unwrap();
        assert!(s.check(1).is_ok());
        assert_eq!(s.background, [0, 0, 0]);
        assert!(matches!(s.layers[1], Layer::Picture { opacity: 1.0, .. }));
    }

    #[test]
    fn bitrate_follows_the_size() {
        assert_eq!(Scene::plain(1920, 1080).bitrate(60.0), 16_000_000);
        assert_eq!(Scene::plain(1080, 1920).bitrate(30.0), 8_000_000);
        assert_eq!(Scene::plain(320, 180).bitrate(30.0), 1_500_000);
    }

    #[test]
    fn frames_are_cut_to_the_nearest_one() {
        // 30 fps, from 3.0 to 5.0 s, in ms: 60 frames, the first at 0.
        let s = Stretch { from: 3_000, to: 5_000 };
        let at: Vec<i64> = (0..180).filter_map(|i| match s.place(i * 1000 / 30, 33) { Frame::At(t) => Some(t), _ => None }).collect();
        assert_eq!((at.len(), at[0], at[59]), (60, 0, 1_966));
        assert_eq!(s.place(2_990, 33), Frame::At(0));
        assert_eq!(s.place(2_966, 33), Frame::Before);
        assert_eq!(s.place(4_990, 33), Frame::After);
    }

    fn pcm(v: u8, n: usize) -> Vec<u8> {
        vec![v; n * SOUND_BLOCK]
    }

    #[test]
    fn sound_is_one_unbroken_run() {
        // From frame 1,000; the decoder starts earlier, as after a seek.
        let mut s = SoundRun::new(1_000);
        s.put(500, &pcm(1, 1_000));
        assert!(!s.wants(500) && s.wants(501));
        assert_eq!(s.take(200), pcm(1, 200));
        // Times a little off are the same sound; a real gap is silence.
        s.put(1_505, &pcm(2, 100));
        s.put(3_000, &pcm(3, 100));
        assert_eq!(s.take(300), pcm(1, 300));
        assert_eq!(s.take(100), pcm(2, 100));
        let rest = s.take(1_500);
        assert_eq!(&rest[..1_400 * SOUND_BLOCK], pcm(0, 1_400));
        assert_eq!(&rest[1_400 * SOUND_BLOCK..], pcm(3, 100));
        // Past the end: silence.
        assert_eq!(s.take(50), pcm(0, 50));
        // Rounding doesn't click when everything so far was handed out.
        let mut s = SoundRun::new(0);
        s.put(0, &pcm(1, 100));
        assert_eq!(s.take(100), pcm(1, 100));
        s.put(101, &pcm(2, 100));
        assert_eq!(s.take(100), pcm(2, 100));
    }

    #[test]
    fn sound_that_starts_late_opens_silent() {
        let mut s = SoundRun::new(0);
        s.put(100, &pcm(7, 100));
        let v = s.take(150);
        assert_eq!((&v[..100 * SOUND_BLOCK], &v[100 * SOUND_BLOCK..]), (&pcm(0, 100)[..], &pcm(7, 50)[..]));
        assert_eq!(s.take(50), pcm(7, 50));
        // A file with no sound at all.
        assert_eq!(SoundRun::new(5).take(10), pcm(0, 10));
    }
}
