//! Frames from a video file (a stream VOD, a clip) for offline analysis:
//! Media Foundation decodes to NV12, and only the frames that will be read
//! are turned into BGRA, at the pace the live reader samples the game.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{HSTRING, Interface};

use crate::ocr::Image;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// Picks frames at a steady pace from a stream whose frame times are
/// uneven (variable frame rate, dropped frames): the first frame at or after
/// each tick, never two for the same tick.
pub struct Sampler {
    next: i64,
    every: i64,
}

impl Sampler {
    pub fn new(from_ms: i64, every_ms: i64) -> Self {
        Self { next: from_ms, every: every_ms.max(1) }
    }

    pub fn take(&mut self, t_ms: i64) -> bool {
        if t_ms < self.next {
            return false;
        }
        // After a gap (a seek, missing frames), the pace restarts from this
        // frame rather than catching up.
        self.next = if t_ms - self.next >= self.every { t_ms + self.every } else { self.next + self.every };
        true
    }
}

/// NV12 (a Y plane, then interleaved U/V at half size) to BGRA. `bt709` for
/// HD video, BT.601 otherwise. `full`: black is 0 and white 255 (Steam's
/// recordings), not 16 and 235.
pub fn nv12_to_bgra(y: &[u8], uv: &[u8], width: usize, height: usize, pitch: usize, bt709: bool, full: bool) -> Vec<u8> {
    // Fixed-point (x1024) YCbCr -> RGB coefficients.
    let (rv, gu, gv, bu) = match (bt709, full) {
        (true, false) => (1836, 218, 546, 2163),
        (false, false) => (1634, 401, 832, 2066),
        (true, true) => (1613, 192, 479, 1900),
        (false, true) => (1436, 352, 731, 1815),
    };
    let (black, gain) = if full { (0, 1024) } else { (16, 1192) };
    let mut out = vec![0u8; width * height * 4];
    let clamp = |v: i32| (v >> 10).clamp(0, 255) as u8;
    for row in 0..height {
        let yr = &y[row * pitch..row * pitch + width];
        let uvr = &uv[(row / 2) * pitch..(row / 2) * pitch + (width & !1)];
        let o = &mut out[row * width * 4..(row + 1) * width * 4];
        for x in 0..width {
            let c = gain * (yr[x] as i32 - black) + 512;
            let i = (x & !1).min(uvr.len().saturating_sub(2));
            let (u, v) = (uvr[i] as i32 - 128, uvr[i + 1] as i32 - 128);
            o[x * 4] = clamp(c + bu * u);
            o[x * 4 + 1] = clamp(c - gu * u - gv * v);
            o[x * 4 + 2] = clamp(c + rv * v);
            o[x * 4 + 3] = 255;
        }
    }
    out
}

pub struct VideoReader {
    reader: IMFSourceReader,
    width: u32,
    /// Rows in the decoded buffer (often padded to a multiple of 16).
    coded_height: u32,
    /// Rows that are picture.
    height: u32,
    full_range: bool,
    pub duration_ms: Option<i64>,
}

impl VideoReader {
    pub fn open(path: &Path) -> Result<Self> {
        crate::health::mf_start()?;
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
            // Converts to NV12 when the decoder outputs something else.
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs).with_context(|| format!("open {}", path.display()))?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(VIDEO, None, &t).context("the video can't be decoded")?;
            let duration_ms = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .and_then(|v| u64::try_from(&v).ok())
                .map(|hns| (hns / 10_000) as i64);
            let mut r = Self { reader, width: 0, coded_height: 0, height: 0, full_range: false, duration_ms };
            r.read_size()?;
            Ok(r)
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn read_size(&mut self) -> Result<()> {
        unsafe {
            let t = self.reader.GetCurrentMediaType(VIDEO)?;
            let fs = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            self.width = (fs >> 32) as u32;
            self.coded_height = fs as u32;
            self.height = self.coded_height;
            self.full_range = t.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).is_ok_and(|v| v == MFNominalRange_0_255.0 as u32);
            let mut ap = MFVideoArea::default();
            let bytes = std::slice::from_raw_parts_mut(&mut ap as *mut _ as *mut u8, std::mem::size_of::<MFVideoArea>());
            if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() && ap.Area.cy > 0 {
                self.height = (ap.Area.cy as u32).min(self.coded_height);
            }
        }
        Ok(())
    }

    pub fn seek(&mut self, ms: i64) -> Result<()> {
        let pos = PROPVARIANT::from(ms * 10_000);
        unsafe { self.reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &pos)? };
        Ok(())
    }

    /// Calls `f` with each sampled frame (time in ms from the start of the
    /// video) until the video ends, `to_ms` passes or `f` returns false.
    pub fn sample(&mut self, from_ms: i64, to_ms: i64, every_ms: i64, f: &mut dyn FnMut(i64, Image) -> Result<bool>) -> Result<()> {
        if from_ms > 0 {
            self.seek(from_ms)?;
        }
        let mut pace = Sampler::new(from_ms, every_ms);
        loop {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))? };
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(());
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.read_size()?;
            }
            let Some(s) = sample else { continue };
            let t = ts / 10_000;
            if t > to_ms {
                return Ok(());
            }
            if !pace.take(t) {
                continue;
            }
            let img = self.to_image(&s)?;
            if !f(t, img)? {
                return Ok(());
            }
        }
    }

    /// Calls `f` with the first frame at or after each of `at` (ms from the
    /// start, in order): its place in `at`, its own time and the frame. Skips
    /// ahead between moments far apart. An error when `stop` says so.
    pub fn frames_at(&mut self, at: &[i64], stop: &dyn Fn() -> bool, f: &mut dyn FnMut(usize, i64, Image) -> Result<()>) -> Result<()> {
        /// Further than this, seeking is less work than decoding up to it
        /// (files have a full picture every two seconds or so).
        const SEEK_OVER_MS: i64 = 3_000;
        let mut now = i64::MIN / 2;
        let mut i = 0;
        // Seeking lands on the full picture before a moment. In files with few
        // of them that can still be far off: from there on it's decoded.
        let mut sought = None;
        while i < at.len() {
            if at[i] - now > SEEK_OVER_MS && sought != Some(i) {
                self.seek(at[i].max(0))?;
                sought = Some(i);
            }
            if stop() {
                return Err(anyhow!("stopped"));
            }
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))? };
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(());
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.read_size()?;
            }
            let Some(s) = sample else { continue };
            now = ts / 10_000;
            // A little early is the frame asked for, by rounding.
            if now + 5 < at[i] {
                continue;
            }
            f(i, now, self.to_image(&s)?)?;
            i += 1;
        }
        Ok(())
    }

    fn to_image(&self, s: &IMFSample) -> Result<Image> {
        let (w, h, ch) = (self.width as usize, self.height as usize, self.coded_height as usize);
        let bt709 = h >= 720;
        unsafe {
            let buf = s.GetBufferByIndex(0)?;
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
                let mut p = std::ptr::null_mut();
                let mut pitch = 0i32;
                b2.Lock2D(&mut p, &mut pitch)?;
                let pitch = pitch.unsigned_abs() as usize;
                let y = std::slice::from_raw_parts(p, pitch * ch);
                let uv = std::slice::from_raw_parts(p.add(pitch * ch), pitch * ch.div_ceil(2));
                let bgra = nv12_to_bgra(y, uv, w, h, pitch, bt709, self.full_range);
                b2.Unlock2D()?;
                return Ok(Image { width: w as u32, height: h as u32, bgra });
            }
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            buf.Lock(&mut p, None, Some(&mut len))?;
            let all = std::slice::from_raw_parts(p, len as usize);
            let pitch = w;
            let need = pitch * ch + pitch * ch.div_ceil(2);
            let res = if all.len() >= need {
                Ok(nv12_to_bgra(&all[..pitch * ch], &all[pitch * ch..need], w, h, pitch, bt709, self.full_range))
            } else {
                Err(anyhow!("short video frame ({} of {need} bytes)", all.len()))
            };
            buf.Unlock()?;
            Ok(Image { width: w as u32, height: h as u32, bgra: res? })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_at_a_steady_pace() {
        let mut s = Sampler::new(0, 340);
        // 60 fps frames: one per 340 ms tick.
        let taken: Vec<i64> = (0..120).map(|i| i * 1000 / 60).filter(|&t| s.take(t)).collect();
        assert_eq!(taken, vec![0, 350, 683, 1033, 1366, 1700]);
        // A gap: the next frame is taken, then the pace resumes from there.
        assert!(s.take(5000));
        assert!(!s.take(5100));
        assert!(s.take(5100 + 340));
        // From a seek point.
        let mut s = Sampler::new(60_000, 340);
        assert!(!s.take(59_990));
        assert!(s.take(60_004));
    }

    #[test]
    fn finds_moments_far_from_the_last_full_picture() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests-media/one-keyframe.mp4");
        let mut r = VideoReader::open(&file).unwrap();
        // It used to seek to the only full picture over and over.
        let started = std::time::Instant::now();
        let mut got = Vec::new();
        r.frames_at(&[1_000, 6_000, 11_000], &|| started.elapsed().as_secs() > 20, &mut |i, t, _| {
            got.push((i, t));
            Ok(())
        })
        .unwrap();
        assert_eq!(got, [(0, 1_000), (1, 6_000), (2, 11_000)]);
    }

    #[test]
    fn converts_nv12_colours() {
        // 2x2 frames of one colour each, pitch wider than the picture.
        let of = |yv: u8, u: u8, v: u8, bt709: bool, full: bool| {
            let y = [yv, yv, 0, 0, yv, yv, 0, 0];
            let uv = [u, v, 0, 0];
            nv12_to_bgra(&y, &uv, 2, 2, 4, bt709, full)[..4].to_vec()
        };
        let px = |y, u, v, bt709| of(y, u, v, bt709, false);
        assert_eq!(px(16, 128, 128, true), vec![0, 0, 0, 255]);
        assert_eq!(px(235, 128, 128, true), vec![255, 255, 255, 255]);
        // BT.709 pure red is Y 63, Cb 102, Cr 240.
        let red = px(63, 102, 240, true);
        assert!(red[2] > 245 && red[1] < 10 && red[0] < 10, "{red:?}");
        // Full range: pure red is Y 54, Cb 99, Cr 255.
        assert_eq!((of(0, 128, 128, true, true), of(255, 128, 128, true, true)), (vec![0, 0, 0, 255], vec![255, 255, 255, 255]));
        let red = of(54, 99, 255, true, true);
        assert!(red[2] > 245 && red[1] < 10 && red[0] < 10, "{red:?}");
        // BT.601 pure red is Y 81, Cb 90, Cr 240.
        let red = px(81, 90, 240, false);
        assert!(red[2] > 245 && red[1] < 10 && red[0] < 10, "{red:?}");
    }
}
