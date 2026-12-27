//! Frames from a video file (a stream VOD, a clip) for offline analysis:
//! Media Foundation decodes to NV12, and only the frames that will be read
//! are turned into BGRA, at the pace the live reader samples the game.

use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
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
    shape: Shape,
    pub duration_ms: Option<i64>,
    path: Option<PathBuf>,
}

/// How long a video is, without getting anything ready to decode it.
pub fn duration_ms(path: &Path) -> Result<Option<i64>> {
    crate::health::mf_start()?;
    let reader = unsafe { MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None) }.with_context(|| format!("open {}", path.display()))?;
    Ok(length_of(&reader))
}

fn length_of(reader: &IMFSourceReader) -> Option<i64> {
    let v = unsafe { reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION) }.ok()?;
    u64::try_from(&v).ok().map(|hns| (hns / 10_000) as i64)
}

/// `VideoReader::sample` for a file that isn't open yet. A decoder takes a lot
/// of memory, so only the one that's used is made.
pub fn sample(path: &Path, from_ms: i64, to_ms: i64, every_ms: i64, f: &mut dyn FnMut(i64, Image) -> Result<bool>) -> Result<()> {
    if let Some(mut skipping) = Skipping::open(path).ok().flatten() {
        return skipping.sample(from_ms, to_ms, every_ms, f);
    }
    VideoReader::open(path)?.sample_all(from_ms, to_ms, every_ms, f)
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
            let duration_ms = length_of(&reader);
            let mut r = Self { reader, shape: Shape::default(), duration_ms, path: Some(path.to_path_buf()) };
            r.read_size()?;
            Ok(r)
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.shape.width, self.shape.height)
    }

    fn read_size(&mut self) -> Result<()> {
        self.shape = unsafe { Shape::of(&self.reader.GetCurrentMediaType(VIDEO)?)? };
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
        if let Some(mut skipping) = self.path.as_deref().and_then(|p| Skipping::open(p).ok().flatten()) {
            return skipping.sample(from_ms, to_ms, every_ms, f);
        }
        self.sample_all(from_ms, to_ms, every_ms, f)
    }

    /// The same, decoding everything on the way.
    fn sample_all(&mut self, from_ms: i64, to_ms: i64, every_ms: i64, f: &mut dyn FnMut(i64, Image) -> Result<bool>) -> Result<()> {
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
            let img = self.shape.to_image(&s)?;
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
            f(i, now, self.shape.to_image(&s)?)?;
            i += 1;
        }
        Ok(())
    }
}

/// How decoded pictures are laid out.
#[derive(Clone, Copy, Default)]
struct Shape {
    width: u32,
    /// Rows in the decoded buffer (often padded to a multiple of 16).
    coded_height: u32,
    /// Rows that are picture.
    height: u32,
    full_range: bool,
}

impl Shape {
    unsafe fn of(t: &IMFMediaType) -> Result<Self> {
        unsafe {
            let fs = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let mut s = Shape { width: (fs >> 32) as u32, coded_height: fs as u32, height: fs as u32, full_range: false };
            s.full_range = t.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).is_ok_and(|v| v == MFNominalRange_0_255.0 as u32);
            let mut ap = MFVideoArea::default();
            let bytes = std::slice::from_raw_parts_mut(&mut ap as *mut _ as *mut u8, std::mem::size_of::<MFVideoArea>());
            if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() && ap.Area.cy > 0 {
                s.height = (ap.Area.cy as u32).min(s.coded_height);
            }
            Ok(s)
        }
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

/// Two full pictures at most this far apart: they are enough on their own.
const FULL_ENOUGH_MS: i64 = 600;

/// Reads an H.264 file without decoding what nobody looks at. Full pictures
/// often enough are the only ones decoded; else those no other picture is
/// made from are left out.
struct Skipping {
    /// Gives the pictures as they are in the file.
    reader: IMFSourceReader,
    decoder: IMFTransform,
    shape: Shape,
    /// Bytes a decoded picture takes.
    size: u32,
}

unsafe fn needed(s: &IMFSample) -> Result<bool> {
    unsafe {
        let buf = s.ConvertToContiguousBuffer()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        buf.Lock(&mut p, None, Some(&mut len))?;
        let yes = others_need_it(std::slice::from_raw_parts(p, len as usize));
        buf.Unlock()?;
        Ok(yes)
    }
}

/// Whether a compressed picture is one others are made from (when it can't be
/// told, it is).
fn others_need_it(data: &[u8]) -> bool {
    let start_codes = data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1]);
    let mut i = 0;
    while i + 4 < data.len() {
        let (nal, next) = if start_codes {
            match data[i..].windows(3).position(|w| w == [0, 0, 1]) {
                Some(k) => (i + k + 3, i + k + 3),
                None => break,
            }
        } else {
            let n = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
            (i + 4, i + 4 + n)
        };
        let Some(b) = data.get(nal) else { break };
        if matches!(b & 31, 1..=5) {
            return (b >> 5) & 3 != 0;
        }
        i = next;
    }
    true
}

impl Skipping {
    /// None when the file isn't H.264.
    fn open(path: &Path) -> Result<Option<Self>> {
        crate::health::mf_start()?;
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let native = reader.GetNativeMediaType(VIDEO, 0)?;
            if native.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_H264 {
                return Ok(None);
            }
            reader.SetCurrentMediaType(VIDEO, None, &native)?;
            let decoder: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(a) = decoder.GetAttributes() {
                // The videos are read side by side already.
                let _ = a.SetUINT32(&CODECAPI_AVDecNumWorkerThreads, 1);
            }
            decoder.SetInputType(0, &native, 0)?;
            let mut s = Self { reader, decoder, shape: Shape::default(), size: 0 };
            s.pick_output()?;
            s.decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            s.decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Some(s))
        }
    }

    fn pick_output(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.decoder.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                    self.decoder.SetOutputType(0, &t, 0)?;
                    self.shape = Shape::of(&t)?;
                    self.size = self.decoder.GetOutputStreamInfo(0)?.cbSize;
                    return Ok(());
                }
            }
        }
        unreachable!()
    }

    /// Hands on what the decoder has ready. False: enough.
    fn drain(&mut self, f: &mut dyn FnMut(i64, &Shape, &IMFSample) -> Result<bool>) -> Result<bool> {
        loop {
            unsafe {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(self.size)?)?;
                let mut out = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(Some(sample)), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
                let mut status = 0;
                let res = self.decoder.ProcessOutput(0, &mut out, &mut status);
                let [mut o] = out;
                let (sample, _) = (ManuallyDrop::take(&mut o.pSample), ManuallyDrop::take(&mut o.pEvents));
                match res {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(true),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.pick_output()?;
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
                let Some(sample) = sample else { continue };
                if !f(sample.GetSampleTime()? / 10_000, &self.shape, &sample)? {
                    return Ok(false);
                }
            }
        }
    }

    fn feed(&mut self, s: &IMFSample, f: &mut dyn FnMut(i64, &Shape, &IMFSample) -> Result<bool>) -> Result<bool> {
        unsafe { self.decoder.ProcessInput(0, s, 0)? };
        self.drain(f)
    }

    fn sample(&mut self, from_ms: i64, to_ms: i64, every_ms: i64, f: &mut dyn FnMut(i64, Image) -> Result<bool>) -> Result<()> {
        if from_ms > 0 {
            let pos = PROPVARIANT::from(from_ms * 10_000);
            unsafe { self.reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &pos)? };
        }
        let mut pace = Sampler::new(from_ms, every_ms);
        let mut show = |t: i64, shape: &Shape, s: &IMFSample| -> Result<bool> {
            if t > to_ms || !pace.take(t) {
                return Ok(true);
            }
            f(t, shape.to_image(s)?)
        };
        // The pictures since the last full one, until it's known if they're needed.
        let mut held: Vec<IMFSample> = Vec::new();
        let mut full_at = i64::MIN / 2;
        loop {
            let (mut flags, mut ts) = (0u32, 0i64);
            let mut sample: Option<IMFSample> = None;
            unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))? };
            let end = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            let t = ts / 10_000;
            let full = sample.as_ref().is_some_and(|s| unsafe { s.GetUINT32(&MFSampleExtension_CleanPoint) }.unwrap_or(0) != 0);
            if !full {
                held.extend(sample.take());
            }
            // Without full pictures often enough the ones between are needed.
            if end || t - full_at > FULL_ENOUGH_MS {
                for s in held.drain(..) {
                    if unsafe { needed(&s)? } && !self.feed(&s, &mut show)? {
                        return Ok(());
                    }
                }
            }
            // Pictures are stored a little out of order.
            if end || t > to_ms.saturating_add(500) {
                break;
            }
            if let Some(s) = sample {
                held.clear();
                full_at = t;
                if !self.feed(&s, &mut show)? {
                    return Ok(());
                }
            }
        }
        unsafe { self.decoder.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)? };
        self.drain(&mut show)?;
        Ok(())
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
    fn tells_which_pictures_others_are_made_from() {
        // With start codes (settings first), and with lengths.
        assert!(others_need_it(&[0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x65, 9, 9, 9]));
        assert!(others_need_it(&[0, 0, 1, 0x41, 9, 9, 9]));
        assert!(!others_need_it(&[0, 0, 0, 1, 0x09, 0x10, 0, 0, 0, 1, 0x01, 9, 9, 9]));
        assert!(!others_need_it(&[0, 0, 0, 2, 0x06, 5, 0, 0, 0, 3, 0x01, 9, 9]));
        assert!(others_need_it(&[]));
    }

    #[test]
    fn a_whole_file_and_a_part_are_read_to_their_end() {
        let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests-media");
        for name in ["chunk1.mp4", "one-keyframe.mp4"] {
            let mut r = VideoReader::open(&media.join(name)).unwrap();
            let end = r.duration_ms.unwrap();
            let mut times = |from: i64, to: i64| {
                let mut got = Vec::new();
                r.sample(from, to, 340, &mut |t, _| {
                    got.push(t);
                    Ok(true)
                })
                .unwrap();
                got
            };
            let all = times(0, i64::MAX);
            assert!(all[0] < 100 && all[all.len() - 1] > end - 1_000, "{name} {end}: {all:?}");
            assert!(all.windows(2).all(|w| w[1] > w[0] && w[1] - w[0] <= 700), "{name}: {all:?}");
            let part = times(1_000, 2_000);
            assert!(part.iter().all(|t| (1_000..=2_000).contains(t)) && !part.is_empty(), "{name}: {part:?}");
        }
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
