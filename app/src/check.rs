//! The recording check: a few seconds recorded the way a match is, then looked
//! at. Is there a picture, the PC's sound, the microphone, and text Windows can
//! read? It runs on THE FINALS' window when the game is open, and otherwise on
//! the app's own, which tries everything but the game itself.
//!
//! It has its own capture, sound and folder, so it never touches the recorder's
//! footage or a match in progress. What it finds is a code for each part; the
//! words for them, and what to do about them, are in ui/check.js.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, bounded, unbounded};
use parking_lot::Mutex;
use serde::Serialize;
use windows::Win32::Foundation::HWND;

use crate::audio::{self, AudioPacket};
use crate::audio_mix::{MicTimeline, gain_of, meter_level, scale};
use crate::capture::{self, CaptureEvent, OcrFrame, RecordConfig, Shared};
use crate::detector::Detector;
use crate::hud::HudProfile;
use crate::ocr::{Image, Ocr};
use crate::settings::{Settings, config_dir};
use crate::types::Signal;
use crate::{game, health, layout, mic};

/// The folder for the test recording, inside the recordings folder.
pub const FOLDER: &str = "check";
/// Length of the test recording.
const RECORD: Duration = Duration::from_secs(6);
/// A window that gives no picture for this long won't.
const FIRST_FRAME: Duration = Duration::from_secs(5);
/// How long a minimised game is waited for.
const RESTORE: Duration = Duration::from_secs(60);
/// How long the recording may take to be written and looked at.
const FINISH: Duration = Duration::from_secs(20);
/// On the meter's scale (0 at -60 dBFS): louder than a quiet room's hiss.
const HEARD: f32 = 0.35;

/// A muted microphone's loudest sample: Windows' conversion can leave a 1 in
/// what was silence.
const SILENT: u16 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// The game is minimised: waiting for the player to go back to it.
    Waiting,
    Recording,
    Looking,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    Good,
    /// Works, but something should be looked at.
    Look,
    Bad,
    /// Switched off in the settings.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub grade: Grade,
    pub code: &'static str,
    /// What Windows said, for the codes where that helps.
    pub detail: Option<String>,
}

fn found(grade: Grade, code: &'static str) -> Finding {
    Finding { grade, code, detail: None }
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// The test recording, if there is one to play.
    pub path: Option<PathBuf>,
    pub picture: Finding,
    pub sound: Finding,
    pub mic: Finding,
    pub reading: Finding,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub step: Step,
    /// Recording THE FINALS, rather than the app's own window.
    pub game: bool,
    /// How loud each is right now, 0 to 1.
    pub sound: f32,
    pub mic: f32,
    pub report: Option<Report>,
}

/// A check, from start to report. Dropping it stops it and deletes its recording.
pub struct Check {
    progress: Arc<Mutex<Progress>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    dir: PathBuf,
}

impl Check {
    /// `own` is the app's window, recorded while the game is closed.
    pub fn start(settings: Settings, own: isize) -> Self {
        let dir = settings.recordings_dir.join(FOLDER);
        let exe = &settings.game_process;
        let open = game::find_game_window(exe).map(|(_, h)| h).or_else(|| game::find_minimized_window(exe)).map(|h| h.0 as isize);
        let step = if open.is_some_and(|h| game::is_minimized(HWND(h as *mut _))) { Step::Waiting } else { Step::Recording };
        let progress = Arc::new(Mutex::new(Progress { step, game: open.is_some(), sound: 0.0, mic: 0.0, report: None }));
        let stop = Arc::new(AtomicBool::new(false));
        let (p, s, d) = (progress.clone(), stop.clone(), dir.clone());
        let thread = std::thread::Builder::new()
            .name("check".into())
            .spawn(move || {
                let report = run(&settings, open.unwrap_or(own), open.is_some(), &d, &p, &s);
                log::info!("recording check: {report:?}");
                let mut p = p.lock();
                p.report = Some(report);
                p.step = Step::Done;
            })
            .expect("spawn check thread");
        Self { progress, stop, thread: Some(thread), dir }
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().clone()
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        clear(&self.dir);
    }
}

/// Deletes the test recordings, and the folder if nothing else is in it.
fn clear(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if f.path().extension().is_some_and(|e| e == "mp4") {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Everything a take left behind.
#[derive(Default)]
struct Take {
    path: Option<PathBuf>,
    frames: Vec<Image>,
    /// The last thing the recorder complained about.
    error: Option<String>,
    sound: f32,
    mic: f32,
    mic_opened: bool,
    /// The microphone's loudest sample as it came in. The meter shows 0 for
    /// anything very quiet; only this tells quiet from nothing at all.
    mic_peak: u16,
}

fn run(settings: &Settings, hwnd: isize, on_game: bool, dir: &Path, progress: &Mutex<Progress>, stop: &AtomicBool) -> Report {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    clear(dir);
    let mic_on = settings.mic_choice().is_some();
    let nothing = |picture: Finding| Report { path: None, picture, sound: found(Grade::Off, "untested"), mic: found(Grade::Off, "untested"), reading: found(Grade::Off, "untested") };
    if let Err(e) = std::fs::create_dir_all(dir) {
        return nothing(Finding { detail: Some(e.to_string()), ..found(Grade::Bad, "folder") });
    }
    let h = HWND(hwnd as *mut _);
    if on_game && game::is_minimized(h) {
        let until = Instant::now() + RESTORE;
        while game::is_minimized(h) {
            if stop.load(Ordering::Relaxed) || Instant::now() > until {
                return nothing(found(Grade::Bad, "minimized"));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        // The game draws itself back in first.
        std::thread::sleep(Duration::from_secs(1));
    }
    progress.lock().step = Step::Recording;
    let mut take = record(settings, h, dir, progress, stop);
    progress.lock().step = Step::Looking;
    let mut picture = judge_picture(&take);
    // Hardware footage that doesn't play is remembered, and Standard used from
    // then on: that's how matches will be recorded, so that's what to test.
    // The same goes for AV1, with Hardware's own H.264 before Standard.
    for _ in 0..1 + settings.av1 as usize {
        if picture.code != "unplayable" || settings.capture_engine != crate::settings::CaptureEngine::Hardware || stop.load(Ordering::Relaxed) {
            break;
        }
        progress.lock().step = Step::Recording;
        take = record(settings, h, dir, progress, stop);
        progress.lock().step = Step::Looking;
        picture = judge_picture(&take);
    }
    if mic_on {
        log::info!("recording check: microphone opened: {}, loudest sample {}", take.mic_opened, take.mic_peak);
    }
    let has_audio = take.path.as_deref().is_some_and(|p| health::check_file(p).audio_s.is_some_and(|s| s > 1.0));
    Report {
        sound: judge_sound(settings.record_audio, take.path.is_some(), has_audio, take.sound),
        mic: judge_mic(mic_on, take.mic_opened, take.mic_peak, take.mic),
        reading: judge_reading(on_game, &read(settings, on_game, &take.frames)),
        picture,
        path: take.path,
    }
}

fn record(settings: &Settings, hwnd: HWND, dir: &Path, progress: &Mutex<Progress>, stop: &AtomicBool) -> Take {
    let mut take = Take::default();
    let (ocr_tx, ocr_rx) = bounded::<OcrFrame>(1);
    let (audio_tx, audio_rx) = bounded::<AudioPacket>(2_000);
    let (ev_tx, ev_rx) = unbounded::<CaptureEvent>();
    let shared = Arc::new(Shared::new(
        RecordConfig { preset: settings.quality.preset(), audio: settings.record_audio, chunk_seconds: 600, chunks_dir: dir.to_path_buf(), engine: settings.capture_engine, av1: settings.av1 },
        ocr_tx,
        audio_rx,
        ev_tx,
    ));
    shared.want_record.store(true, Ordering::Relaxed);

    // The recording's own sound, and each source again by itself for its level.
    let quiet = Arc::new(AtomicBool::new(false));
    let mixed = audio::spawn(audio_tx, quiet.clone(), Arc::new(Mutex::new(settings.mic_choice())), None);
    let (pc_tx, pc_rx) = bounded::<AudioPacket>(2_000);
    let pc = audio::spawn(pc_tx, quiet.clone(), Arc::new(Mutex::new(None)), None);
    let voice = settings.mic_choice().map(|m| {
        let (timeline, live) = (Arc::new(Mutex::new(MicTimeline::default())), Arc::new(AtomicBool::new(false)));
        let thread = mic::spawn(m.device, timeline.clone(), live.clone(), quiet.clone(), None);
        (timeline, live, gain_of(m.volume), thread)
    });

    match capture::start(hwnd, shared.clone()) {
        Ok(control) => {
            let asked = Instant::now();
            let mut first: Option<Instant> = None;
            let mut kept: Option<Instant> = None;
            while !stop.load(Ordering::Relaxed) && !control.is_finished() {
                std::thread::sleep(Duration::from_millis(50));
                if first.is_none() && shared.frames_encoded.load(Ordering::Relaxed) > 0 {
                    first = Some(Instant::now());
                }
                if first.map_or(asked.elapsed() > FIRST_FRAME, |f| f.elapsed() > RECORD) {
                    break;
                }
                if let Ok(f) = ocr_rx.try_recv() {
                    // One a second is plenty to read.
                    if kept.is_none_or(|k| k.elapsed() > Duration::from_secs(1)) {
                        kept = Some(Instant::now());
                        take.frames.push(f.image);
                    }
                }
                let now = loudest(&pc_rx);
                take.sound = take.sound.max(now);
                let mut said = 0.0;
                if let Some((timeline, live, gain, _)) = &voice {
                    take.mic_opened |= live.load(Ordering::Relaxed);
                    let raw = timeline.lock().take();
                    take.mic_peak = raw.iter().flatten().map(|s| s.unsigned_abs()).fold(take.mic_peak, u16::max);
                    let frames: Vec<[i16; 2]> = raw.into_iter().map(|f| f.map(|s| scale(s, *gain))).collect();
                    said = meter_level(&frames);
                    take.mic = take.mic.max(said);
                }
                let mut p = progress.lock();
                (p.sound, p.mic) = (now, said);
            }
            let _ = control.stop();
        }
        Err(e) => take.error = Some(format!("{e:#}")),
    }
    quiet.store(true, Ordering::Relaxed);
    let _ = mixed.join();
    let _ = pc.join();
    if let Some((.., thread)) = voice {
        let _ = thread.join();
    }

    // The file is finished on a thread of its own, which holds `shared` until then.
    let until = Instant::now() + FINISH;
    loop {
        let writing = Arc::strong_count(&shared) > 1;
        while let Ok(ev) = ev_rx.recv_timeout(Duration::from_millis(50)) {
            match ev {
                CaptureEvent::ChunkFinished(c) => take.path = Some(dir.join(c.file)),
                CaptureEvent::Error(e) => take.error = Some(e),
                _ => {}
            }
        }
        if !writing || Instant::now() > until {
            break;
        }
    }
    take
}

/// The loudest of the sound that has arrived since the last look.
fn loudest(rx: &Receiver<AudioPacket>) -> f32 {
    let mut top = 0.0f32;
    while let Ok(p) = rx.try_recv() {
        let frames: Vec<[i16; 2]> = p.pcm.chunks_exact(4).map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])]).collect();
        top = top.max(meter_level(&frames));
    }
    top
}

fn judge_picture(take: &Take) -> Finding {
    let Some(path) = &take.path else {
        // Pictures came in but no file came out, or nothing came in at all.
        let code = if take.error.is_some() { "encoder" } else { "no_picture" };
        return Finding { detail: take.error.clone(), ..found(Grade::Bad, code) };
    };
    if let Err(why) = health::check_picture(path) {
        return Finding { detail: Some(why), ..found(Grade::Bad, "unplayable") };
    }
    if !take.frames.is_empty() && take.frames.iter().all(is_black) {
        return found(Grade::Bad, "black");
    }
    found(Grade::Good, "ok")
}

/// Nothing on it but black, give or take a pixel in a thousand.
fn is_black(img: &Image) -> bool {
    let (mut lit, mut n) = (0usize, 0usize);
    for p in img.bgra.chunks_exact(4).step_by(37) {
        n += 1;
        lit += usize::from(p[0].max(p[1]).max(p[2]) > 16);
    }
    lit * 1000 <= n
}

fn judge_sound(on: bool, recorded: bool, in_file: bool, level: f32) -> Finding {
    match () {
        _ if !on => found(Grade::Off, "off"),
        _ if !recorded => found(Grade::Off, "untested"),
        _ if !in_file => found(Grade::Bad, "missing"),
        _ if level <= 0.0 => found(Grade::Look, "silent"),
        _ => found(Grade::Good, "ok"),
    }
}

fn judge_mic(on: bool, opened: bool, peak: u16, level: f32) -> Finding {
    match () {
        _ if !on => found(Grade::Off, "off"),
        _ if !opened => found(Grade::Bad, "not_opened"),
        // Even a quiet room makes some noise: nothing at all is a mute button.
        _ if peak <= SILENT => found(Grade::Look, "muted"),
        _ if level < HEARD => found(Grade::Look, "quiet"),
        _ => found(Grade::Good, "ok"),
    }
}

/// What could be read from the pictures.
#[derive(Debug, Default)]
struct Read {
    /// Windows can read text at all.
    engine: bool,
    /// It reads English, rather than another language it has.
    english: bool,
    looked: bool,
    /// The most lines of text in one picture.
    lines: usize,
    /// The game's menu was recognised.
    menu: bool,
}

fn read(settings: &Settings, on_game: bool, frames: &[Image]) -> Read {
    let Ok(ocr) = Ocr::new() else { return Read::default() };
    let mut out = Read { engine: true, english: Ocr::has_english(), looked: !frames.is_empty(), ..Default::default() };
    let (profile, _) = HudProfile::load_or_default(&config_dir());
    let mut detector = Detector::new(profile.clone(), &settings.player_name);
    let Some(full) = profile.region("full").cloned() else { return out };
    // The last pictures, once anything opening has settled.
    for (i, img) in frames.iter().rev().take(3).enumerate() {
        let raw = Arc::new(img.clone());
        // The app's window has no HUD to line up.
        let frame = if on_game { crate::ocr::prepare(&raw, &layout::current()) } else { raw };
        match crate::ocr::observe(&ocr, &profile, "full", &full, &frame, 1_000 * (i as i64 + 1)) {
            Ok(obs) => {
                out.lines = out.lines.max(obs.lines.len());
                out.menu |= detector.feed(&obs).iter().any(|s| matches!(s, Signal::Menu { .. }));
            }
            Err(e) => log::warn!("recording check, reading: {e:#}"),
        }
    }
    crate::ocr::clear_prepared();
    out
}

fn judge_reading(on_game: bool, r: &Read) -> Finding {
    match () {
        _ if !r.engine => found(Grade::Bad, "no_language"),
        _ if !r.looked => found(Grade::Off, "untested"),
        _ if r.lines == 0 => found(Grade::Bad, "nothing"),
        _ if !r.english => found(Grade::Look, "not_english"),
        _ if !on_game => found(Grade::Good, "app"),
        _ if r.menu => found(Grade::Good, "menu"),
        _ => found(Grade::Look, "not_menu"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grade(f: Finding) -> (Grade, &'static str) {
        (f.grade, f.code)
    }

    #[test]
    fn sound_and_microphone() {
        assert_eq!(grade(judge_sound(false, true, false, 0.0)), (Grade::Off, "off"));
        assert_eq!(grade(judge_sound(true, false, false, 0.5)), (Grade::Off, "untested"));
        assert_eq!(grade(judge_sound(true, true, false, 0.5)), (Grade::Bad, "missing"));
        assert_eq!(grade(judge_sound(true, true, true, 0.0)), (Grade::Look, "silent"));
        assert_eq!(grade(judge_sound(true, true, true, 0.2)), (Grade::Good, "ok"));

        assert_eq!(grade(judge_mic(false, false, 0, 0.0)), (Grade::Off, "off"));
        assert_eq!(grade(judge_mic(true, false, 0, 0.0)), (Grade::Bad, "not_opened"));
        assert_eq!(grade(judge_mic(true, true, 0, 0.0)), (Grade::Look, "muted"));
        assert_eq!(grade(judge_mic(true, true, 1, 0.0)), (Grade::Look, "muted"));
        // Too quiet for the meter, but not muted.
        assert_eq!(grade(judge_mic(true, true, 20, meter_level(&[[20, -20]]))), (Grade::Look, "quiet"));
        // A quiet room is about -50 dBFS; talking peaks well above -39.
        assert_eq!(grade(judge_mic(true, true, 104, meter_level(&[[104, -104]]))), (Grade::Look, "quiet"));
        assert_eq!(grade(judge_mic(true, true, 2600, meter_level(&[[2600, 0]]))), (Grade::Good, "ok"));
    }

    #[test]
    fn reading() {
        let r = |engine, english, lines, menu| Read { engine, english, looked: true, lines, menu };
        assert_eq!(grade(judge_reading(true, &r(false, false, 0, false))), (Grade::Bad, "no_language"));
        assert_eq!(grade(judge_reading(true, &r(true, true, 0, false))), (Grade::Bad, "nothing"));
        assert_eq!(grade(judge_reading(true, &r(true, false, 20, true))), (Grade::Look, "not_english"));
        assert_eq!(grade(judge_reading(true, &r(true, true, 20, false))), (Grade::Look, "not_menu"));
        assert_eq!(grade(judge_reading(true, &r(true, true, 20, true))), (Grade::Good, "menu"));
        assert_eq!(grade(judge_reading(false, &r(true, true, 20, false))), (Grade::Good, "app"));
        assert_eq!(grade(judge_reading(true, &Read { engine: true, english: true, ..Default::default() })), (Grade::Off, "untested"));
    }

    #[test]
    fn no_recording_says_why() {
        assert_eq!(grade(judge_picture(&Take::default())), (Grade::Bad, "no_picture"));
        let f = judge_picture(&Take { error: Some("could not start encoder".into()), ..Default::default() });
        assert_eq!((f.code, f.detail.as_deref()), ("encoder", Some("could not start encoder")));
    }

    #[test]
    fn black_pictures() {
        let img = |v: u8| Image { width: 100, height: 100, bgra: [v, v, v, 255].repeat(10_000) };
        assert!(is_black(&img(0)) && is_black(&img(12)));
        assert!(!is_black(&img(40)));
        // A dark screen with a little on it is a picture.
        let mut menu = img(0);
        menu.bgra[..4 * 500].fill(200);
        assert!(!is_black(&menu));
    }

    /// Only its own recordings go, and the folder with them once it's empty.
    #[test]
    fn clears_only_its_recordings() {
        let dir = std::env::temp_dir().join(format!("vshub-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.mp4"), b"x").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        clear(&dir);
        assert!(!dir.join("a.mp4").exists() && dir.join("notes.txt").exists());
        std::fs::remove_file(dir.join("notes.txt")).unwrap();
        clear(&dir);
        assert!(!dir.exists());
        clear(&dir);
    }
}
