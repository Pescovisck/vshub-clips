//! Export a game, or a clip of it, as one video file (`save`). Normally the chunks' compressed
//! H.264 and AAC samples are copied into a single MP4 (no re-encoding, so
//! it's fast and lossless); footage in anything but H.264 is converted, so the
//! video plays anywhere. Gaps between chunks (recording paused in menus)
//! are closed up. `clip` decides which samples go in and where.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING};

use crate::clip::{Cutter, Put, TICKS_PER_MS};
use crate::session::Session;

/// The parts that aren't empty and a time, joined into an MP4 file name, with
/// anything Windows won't take in a file name replaced.
fn file_name(parts: &[Option<&str>], t_ms: i64, time_format: &str) -> String {
    let when = chrono::DateTime::from_timestamp_millis(t_ms).map(|t| t.with_timezone(&chrono::Local).format(time_format).to_string()).unwrap_or_default();
    join_name(&[parts, &[Some(when.as_str())]].concat())
}

fn join_name(parts: &[Option<&str>]) -> String {
    let parts: Vec<&str> = parts.iter().copied().flatten().map(str::trim).filter(|p| !p.is_empty()).collect();
    format!("{}.mp4", file_safe(&parts.join(" - ")))
}

/// `name` without what Windows doesn't take in the name of a file.
pub fn file_safe(name: &str) -> String {
    let name: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    name.trim().trim_end_matches('.').into()
}

/// File name for an exported game: mode, map and start time.
pub fn export_name(s: &Session) -> String {
    file_name(&[s.mode.as_deref(), s.map.as_deref()], s.started_ms, "%Y-%m-%d %H-%M")
}

/// The longest title kept in a clip's file name.
const MAX_TITLE: usize = 60;

/// File name for a clip: its title, the map and the moment it starts.
pub fn clip_name(s: &Session, title: &str, from_ms: i64) -> String {
    file_name(&[Some(&clip_title(title)), s.map.as_deref()], from_ms, crate::clips::TIME_FORMAT)
}

/// The same for a clip that already has a map and a time in its name.
pub fn titled(title: &str, map: Option<&str>, time: Option<&str>) -> String {
    join_name(&[Some(&clip_title(title)), map, time])
}

fn clip_title(title: &str) -> String {
    let title: String = title.trim().chars().take(MAX_TITLE).collect();
    if title.is_empty() { "Clip".into() } else { title }
}

/// A path in `dir` for `name` that doesn't exist yet ("x.mp4", "x (2).mp4", ...).
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "mp4"));
    (2..).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !p.exists()).unwrap()
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

fn open(path: &Path) -> Result<IMFSourceReader> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
        Ok(MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs).with_context(|| format!("open {}", path.display()))?)
    }
}

fn blob(t: &IMFMediaType, key: &windows::core::GUID) -> Vec<u8> {
    unsafe {
        let n = t.GetBlobSize(key).unwrap_or(0) as usize;
        let mut v = vec![0u8; n];
        if n > 0 && t.GetBlob(key, &mut v, None).is_err() {
            v.clear();
        }
        v
    }
}

/// A stretch of one file to copy, in ms from the file's start.
#[derive(Debug, Clone)]
pub struct Part {
    pub path: PathBuf,
    pub from_ms: i64,
    /// None copies to the end.
    pub to_ms: Option<i64>,
}

/// The parts of a game's `footage` (files with their start and end) between
/// two moments.
pub fn clip_parts(footage: &[(PathBuf, (i64, i64))], from_ms: i64, to_ms: i64) -> Vec<Part> {
    let spans: Vec<_> = footage.iter().map(|(_, t)| *t).collect();
    crate::clip::pieces(&spans, from_ms, to_ms)
        .into_iter()
        .map(|p| {
            let (start, end) = spans[p.chunk];
            // Up to a chunk's end: all of it, whatever its exact length.
            Part { path: footage[p.chunk].0.clone(), from_ms: p.from_ms, to_ms: (p.to_ms < end - start).then_some(p.to_ms) }
        })
        .collect()
}

/// The moment `at_ms` of a game on the clock of a part's file. It can be before
/// or after what's in it.
pub fn in_part(footage: &[(PathBuf, (i64, i64))], part: &Part, at_ms: i64) -> Option<i64> {
    footage.iter().find(|(p, _)| *p == part.path).map(|(_, (start, _))| at_ms - start)
}

/// Is this file H.264, which everything plays? Recordings can be AV1, and
/// videos from other recorders HEVC. A file that can't be told counts as it,
/// and copying it says what's wrong.
pub fn plays_anywhere(path: &Path) -> bool {
    let kind = crate::health::mf_start().and_then(|()| unsafe { Ok(open(path)?.GetNativeMediaType(VIDEO, 0)?.GetGUID(&MF_MT_SUBTYPE)?) });
    kind.map_or(true, |k| k == MFVideoFormat_H264)
}

/// Saves `parts` as one H.264 video: copied when they are that already (see
/// `write_parts`), else made again, cut exactly.
pub fn save(parts: &[Part], out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    if parts.iter().all(|p| plays_anywhere(&p.path)) {
        return write_parts(parts, out, progress, cancel);
    }
    let size = unsafe { open(&parts[0].path)?.GetNativeMediaType(VIDEO, 0)?.GetUINT64(&MF_MT_FRAME_SIZE)? };
    let scene = crate::scene::Scene::plain((size >> 32) as u32 & !1, size as u32 & !1);
    let shots: Vec<_> = parts.iter().map(|p| (p.clone(), &scene)).collect();
    // Twice what the recording has keeps its quality without a huge file.
    let rate = parts.iter().filter_map(|p| Some(p.path.metadata().ok()?.len() as i64 * 8_000 / crate::store::mp4_duration_ms(&p.path)?.max(1))).max();
    let video = rate.map_or(u32::MAX, |r| (r * 2).clamp(MIN_RATE, u32::MAX as i64) as u32).min(scene.bitrate(MAX_FPS as f64));
    let squeeze = crate::render::Squeeze { video, sound: 192_000, fps: MAX_FPS };
    crate::render::render_small(&shots, &squeeze, out, progress, cancel)
}

/// The least a converted video gets, in bits per second.
const MIN_RATE: i64 = 2_000_000;
/// No recording has more frames per second.
const MAX_FPS: u32 = 240;

/// Copies `parts` one after the other into `out`. Each starts at the last
/// keyframe at or before its `from_ms`. `progress` gets 0..1; `cancel` stops
/// early (the partial file is removed).
pub fn write_parts(parts: &[Part], out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    crate::health::mf_start()?;
    if parts.is_empty() {
        bail!("no footage to export");
    }
    let tmp = out.with_extension("mp4.part");
    let res = copy_parts(parts, &tmp, progress, cancel);
    match res {
        Ok(()) => {
            std::fs::rename(&tmp, out).with_context(|| format!("save {}", out.display()))?;
            progress(1.0);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn copy_parts(parts: &[Part], tmp: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    let length_ms = |p: &Part| p.to_ms.or_else(|| crate::store::mp4_duration_ms(&p.path)).unwrap_or(0) - p.from_ms;
    let total = parts.iter().map(length_ms).sum::<i64>().max(1) * TICKS_PER_MS;
    unsafe {
        let first = open(&parts[0].path)?;
        let vtype = first.GetNativeMediaType(VIDEO, 0).context("no video in the first chunk")?;
        let atype = first.GetNativeMediaType(AUDIO, 0).ok();
        let size = vtype.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
        let header = blob(&vtype, &MF_MT_MPEG_SEQUENCE_HEADER);
        drop(first);

        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let w = MFCreateSinkWriterFromURL(&HSTRING::from(tmp.as_os_str()), None, &attrs).context("create the output file")?;
        let vs = w.AddStream(&vtype)?;
        w.SetInputMediaType(vs, &vtype, None)?;
        let as_ = match &atype {
            Some(t) => {
                let i = w.AddStream(t)?;
                w.SetInputMediaType(i, t, None)?;
                Some(i)
            }
            None => None,
        };
        w.BeginWriting()?;

        let mut offset = 0i64;
        for part in parts {
            let r = open(&part.path)?;
            let vt = r.GetNativeMediaType(VIDEO, 0).with_context(|| format!("no video in {}", part.path.display()))?;
            if vt.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0) != size || blob(&vt, &MF_MT_MPEG_SEQUENCE_HEADER) != header {
                bail!("the footage changes size or quality partway through");
            }
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            let has_audio = as_.is_some() && r.SetStreamSelection(AUDIO, true).is_ok();
            let start = keyframe_before(&part.path, part.from_ms * TICKS_PER_MS)?;
            if start > SOUND_LEAD {
                // The picture then starts on an earlier keyframe; `cut` drops it.
                seek(&r, start - SOUND_LEAD)?;
            }
            let mut cut = Cutter::new(start, part.to_ms.map_or(i64::MAX, |t| t * TICKS_PER_MS), offset, has_audio);
            let mut held: Vec<(i64, i64, IMFSample)> = Vec::new();
            while !cut.done() {
                if cancel() {
                    bail!("cancelled");
                }
                let mut stream = 0u32;
                let mut flags = 0u32;
                let mut ts = 0i64;
                let mut sample: Option<IMFSample> = None;
                r.ReadSample(MF_SOURCE_READER_ANY_STREAM.0 as u32, 0, Some(&mut stream), Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    // ANY_STREAM reports end once every selected stream has ended.
                    break;
                }
                let Some(s) = sample else { continue };
                let dur = s.GetSampleDuration().unwrap_or(0);
                let is_video = r.GetCurrentMediaType(stream).ok().and_then(|m| m.GetGUID(&MF_MT_MAJOR_TYPE).ok()) == Some(MFMediaType_Video);
                if is_video {
                    let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
                    let Put::Write(t) = cut.video(ts, dur, key) else { continue };
                    write_at(&w, vs, &s, ts, t)?;
                    for (ts, dur, s) in held.drain(..) {
                        if let (Put::Write(t), Some(a)) = (cut.audio(ts, dur), as_) {
                            write_at(&w, a, &s, ts, t)?;
                        }
                    }
                } else if let Some(a) = as_.filter(|_| has_audio) {
                    match cut.audio(ts, dur) {
                        Put::Write(t) => write_at(&w, a, &s, ts, t)?,
                        Put::Hold => held.push((ts, dur, s)),
                        Put::Skip => {}
                    }
                }
                progress((cut.end() as f64 / total as f64).min(1.0) as f32);
            }
            offset = cut.end();
        }
        if offset == 0 {
            bail!("no footage in that range");
        }
        w.Finalize().context("finish the output file")?;
    }
    Ok(())
}

/// After a seek the picture starts on the keyframe before, but the sound
/// starts close to the time itself: seeking this much before a keyframe gets
/// all of the sound that goes with it.
const SOUND_LEAD: i64 = 200 * TICKS_PER_MS;

unsafe fn seek(r: &IMFSourceReader, t: i64) -> Result<()> {
    unsafe { r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(t)).context("seek in the footage") }
}

/// The time of the last keyframe at or before `t`.
fn keyframe_before(path: &Path, t: i64) -> Result<i64> {
    if t <= 0 {
        return Ok(0);
    }
    let r = open(path)?;
    unsafe {
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        r.SetStreamSelection(VIDEO, true)?;
        seek(&r, t)?;
        loop {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            if sample.is_some() {
                return Ok(ts);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                bail!("no picture at that point in {}", path.display());
            }
        }
    }
}

/// Writes a sample read at `ts` to the output at `t`.
unsafe fn write_at(w: &IMFSinkWriter, stream: u32, s: &IMFSample, ts: i64, t: i64) -> Result<()> {
    unsafe {
        s.SetSampleTime(t)?;
        // Reordered frames carry their decode time too: it moves along.
        if let Ok(d) = s.GetUINT64(&MFSampleExtension_DecodeTimestamp) {
            s.SetUINT64(&MFSampleExtension_DecodeTimestamp, (d as i64 + t - ts) as u64)?;
        }
        w.WriteSample(stream, s)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_names_are_safe_and_unique() {
        let mut s = Session::new(0, "P");
        s.mode = Some("Ranked".into());
        s.map = Some("SYS$HORIZON: A/B?".into());
        let n = export_name(&s);
        assert!(n.starts_with("Ranked - SYS$HORIZON_ A_B_ - "), "{n}");
        assert!(n.ends_with(".mp4"));
        assert!(!n.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']));

        let dir = std::env::temp_dir().join(format!("fr-export-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_path(&dir, "a.mp4"), dir.join("a.mp4"));
        std::fs::write(dir.join("a.mp4"), b"").unwrap();
        assert_eq!(unique_path(&dir, "a.mp4"), dir.join("a (2).mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clip_names_have_the_title_and_map() {
        let mut s = Session::new(0, "P");
        s.map = Some("Seoul".into());
        assert!(clip_name(&s, " Team wipe? ", 1_000).starts_with("Team wipe_ - Seoul - "));
        assert!(clip_name(&s, "  ", 1_000).starts_with("Clip - Seoul - "));
        assert!(clip_name(&s, &"x".repeat(500), 1_000).len() < 120);
    }

    /// Two 6 s chunks with sound, keyframes 2 s apart.
    fn media(n: u32) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests-media/chunk{n}.mp4"))
    }

    fn cut(name: &str, parts: &[Part]) -> crate::health::ChunkHealth {
        let out = std::env::temp_dir().join(format!("vshub-cut-{name}-{}.mp4", std::process::id()));
        write_parts(parts, &out, &mut |_| {}, &|| false).unwrap();
        assert!(!out.with_extension("mp4.part").exists());
        let h = crate::health::check_file(&out);
        let _ = std::fs::remove_file(&out);
        assert!(h.ok(), "{name}: {h:?}");
        assert!(h.av_start_ms.unwrap().abs() < 60.0, "{name}: {h:?}");
        h
    }

    #[test]
    fn cuts_real_footage_from_the_keyframe_before() {
        // 3.0..5.0 s: starts at the keyframe at 2 s, so 3 s long.
        let h = cut("one", &[Part { path: media(1), from_ms: 3_000, to_ms: Some(5_000) }]);
        assert!((h.video_s - 3.0).abs() < 0.1, "{h:?}");
        assert_eq!(h.video_frames, 90);
        assert_eq!(h.keyframes, 2);
        assert!((h.audio_s.unwrap() - 3.0).abs() < 0.1, "{h:?}");
    }

    #[test]
    fn cuts_across_two_chunks() {
        // The last 2 s of one and the first 1.5 s of the next.
        let h = cut("two", &[Part { path: media(1), from_ms: 4_500, to_ms: None }, Part { path: media(2), from_ms: 0, to_ms: Some(1_500) }]);
        assert!((h.video_s - 3.5).abs() < 0.1, "{h:?}");
    }

    #[test]
    fn whole_chunks_are_copied_in_full() {
        let h = cut("all", &[1, 2].map(|n| Part { path: media(n), from_ms: 0, to_ms: None }));
        assert_eq!(h.video_frames, 360);
    }
}
