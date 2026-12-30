#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use finals_core::accent::Accent;
use finals_core::captions::{Caption, Line};
use finals_core::engine::{self, Command, EngineEvent, EngineHandle, Status};
use finals_core::cleanup::Room;
use finals_core::confirm::{self, Answered, Question, Reply};
use finals_core::export::Part;
use finals_core::import::{self, Library};
use finals_core::clock::now_ms;
use finals_core::crew::Level;
use finals_core::leaderboard::{Leaderboard, Point};
use finals_core::music::Track;
use finals_core::netread::{self, NetReader};
use finals_core::ownvoice::{self, Whose};
use finals_core::who;
use finals_core::scene::{Rect, Scene};
use finals_core::session::{EventKind, EventStatus, Session};
use finals_core::settings::{Settings, config_dir};
use finals_core::speech;
use finals_core::store::{SavedMoment, SessionSummary, Store};
use finals_core::taught::{self, Taught};
use finals_core::types::Source;
use finals_core::vault::WindowsVault;
use finals_core::browser::open_page;
use finals_core::voice;
use finals_core::youtube::{self, Config, Vault};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_updater::UpdaterExt;

struct AppState {
    settings: Mutex<Settings>,
    engine: EngineHandle,
    /// A game to open once the window (created on demand) has loaded.
    open_game: Mutex<Option<String>>,
    /// The game being exported to a single video, if any.
    exporting: Arc<Mutex<Option<String>>>,
    /// Set to stop the video being saved.
    stop_export: Arc<AtomicBool>,
    /// A newer release, once a check has found one.
    update: Mutex<Option<UpdateInfo>>,
    updating: std::sync::atomic::AtomicBool,
    /// The microphone check in Settings, while it runs.
    mic_test: Mutex<Option<finals_core::mic_test::MicTest>>,
    /// The recording check, until it's closed.
    check: Mutex<Option<finals_core::check::Check>>,
    /// Signing in to YouTube or uploading to it, while that goes on: set to stop it.
    youtube: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    /// Videos made before this app, and what was found in them.
    old: Arc<Library>,
    /// The one being read, and how far it is.
    reading: Arc<Mutex<Vec<(String, f32)>>>,
}

impl AppState {
    fn store(&self) -> Result<Store, String> {
        Store::new(&self.settings.lock().recordings_dir).map_err(|e| e.to_string())
    }

    /// Where the report with this id is kept.
    fn store_of(&self, id: &str) -> Result<Store, String> {
        if import::is_old(id) { self.old.store().map_err(|e| e.to_string()) } else { self.store() }
    }
}

// ---------------------------------------------------------------- media protocol
// Footage is served over a small custom protocol (`media://`, which WebView2
// sees as http://media.localhost/...) instead of Tauri's asset protocol, whose
// byte-range handling made video stutter and replay in WebView2. Every request
// answers exactly the range asked for, and only files inside the recordings
// folder are served.

const MEDIA_MAX_CHUNK: u64 = 2 * 1024 * 1024;

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse "bytes=a-b" / "bytes=a-" / "bytes=-n" into an inclusive range.
fn parse_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let r = h.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = r.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len.checked_sub(1)?)
    } else {
        let s: u64 = a.parse().ok()?;
        let e = if b.is_empty() { len.checked_sub(1)? } else { b.parse::<u64>().ok()?.min(len.checked_sub(1)?) };
        (s, e)
    };
    (start <= end && start < len).then_some((start, end))
}

/// A file inside one of the `roots`.
fn media_response(roots: &[std::path::PathBuf], req: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    use tauri::http::{Response, StatusCode, header};
    let err = |code: StatusCode| Response::builder().status(code).body(Vec::new()).unwrap();
    let raw = percent_decode(req.uri().path().trim_start_matches('/'));
    let path = std::path::PathBuf::from(raw);
    let Ok(p) = path.canonicalize() else { return err(StatusCode::NOT_FOUND) };
    if !roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| p.starts_with(r)) {
        return err(StatusCode::FORBIDDEN);
    }
    let Ok(mut f) = std::fs::File::open(&p) else { return err(StatusCode::NOT_FOUND) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let ctype = match ext.as_str() {
        "mp4" => "video/mp4",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    };
    let range = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok()).map(|h| parse_range(h, len));
    let (start, end, partial) = match range {
        Some(Some((s, e))) => (s, e.min(s + MEDIA_MAX_CHUNK - 1), true),
        Some(None) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Vec::new())
                .unwrap();
        }
        None => (0, len.saturating_sub(1), false),
    };
    let n = if len == 0 { 0 } else { end - start + 1 };
    let mut buf = vec![0u8; n as usize];
    if f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut buf)).is_err() {
        return err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    let mut b = Response::builder()
        .header(header::CONTENT_TYPE, ctype)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, n.to_string())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    b = if partial { b.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}")) } else { b.status(StatusCode::OK) };
    b.body(buf).unwrap()
}

#[derive(Serialize)]
struct ChunkView {
    file: String,
    path: String,
    start_ms: i64,
    end_ms: i64,
    exists: bool,
}

#[derive(Serialize)]
struct SessionView {
    session: Session,
    chunks: Vec<ChunkView>,
    live: bool,
    /// Its footage is never cleared.
    kept: bool,
    /// The best moments, best first.
    moments: Vec<SavedMoment>,
    /// What went wrong in each match, the worst first.
    costs: Vec<finals_core::costs::Cost>,
    /// What to confirm, in the order it's asked; `skipped` holds the ones left for later.
    questions: Vec<Question>,
    skipped: Vec<Question>,
    answered: Vec<Answered>,
}

/// A game still being played: ours, or one Finals Replay is recording (its
/// report has no end yet).
fn is_live(s: &Session, live_id: Option<&str>) -> bool {
    live_id == Some(s.id.as_str()) || (!engine::records() && s.ended_ms.is_none())
}

fn session_view(store: &Store, s: Session, live_id: Option<&str>) -> SessionView {
    let chunks = s
        .chunks
        .iter()
        .map(|c| {
            let p = store.chunk_path(&c.file);
            ChunkView { file: c.file.clone(), exists: p.exists(), path: p.to_string_lossy().to_string(), start_ms: c.start_ms, end_ms: c.end_ms }
        })
        .collect();
    let live = is_live(&s, live_id);
    let moments = if live { Vec::new() } else { store.moments(&s) };
    let costs = if live { Vec::new() } else { finals_core::costs::costs(&s) };
    let known = taught::current();
    let (skipped, questions) = if live { Default::default() } else { confirm::questions(&s, &known, true).into_iter().partition(|q| s.skipped.contains(&q.id)) };
    let answered = if live { Vec::new() } else { confirm::answered(&s) };
    let kept = store.kept().is_ok_and(|k| k.contains(&s.id));
    SessionView { session: s, chunks, live, kept, moments, costs, questions, skipped, answered }
}

fn live_id(state: &AppState) -> Option<String> {
    state.engine.status.lock().as_ref().and_then(|s| s.live.as_ref().map(|l| l.id.clone()))
}

#[tauri::command]
fn get_status(state: State<AppState>) -> Option<Status> {
    state.engine.status.lock().clone()
}

/// Whether this app records, or shows what Finals Replay recorded.
#[tauri::command]
fn records() -> bool {
    engine::records()
}

/// Start over, to become the recorder once Finals Replay is closed.
#[tauri::command]
fn restart_app(app: AppHandle, state: State<AppState>) {
    stop_engine(&state);
    // Safe: only read by the process started here, which waits for this one.
    unsafe { std::env::set_var(RESTARTED, "1") };
    app.restart();
}

/// While Finals Replay does the recording: is it still running?
#[tauri::command]
fn recorder_running() -> bool {
    finals_core::game::find_process("finals-replay.exe").is_some()
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    state.settings.lock().clone()
}

/// Whether this PC can record in AV1. Async: the first time it tries it out.
#[tauri::command(async)]
fn av1_support() -> finals_core::av1::Support {
    finals_core::av1::support()
}

/// Microphones to choose from, the default first.
#[tauri::command]
async fn list_mics() -> Vec<finals_core::mic::MicDevice> {
    finals_core::mic::list()
}

/// Starts (or restarts on another device) the microphone check.
#[tauri::command]
fn mic_test_start(state: State<AppState>, device: String, volume: u32) {
    let mut t = state.mic_test.lock();
    *t = None;
    *t = Some(finals_core::mic_test::MicTest::start(device, volume));
}

#[tauri::command]
fn mic_test_stop(state: State<AppState>) {
    state.mic_test.lock().take();
}

#[tauri::command]
fn mic_test_volume(state: State<AppState>, volume: u32) {
    if let Some(t) = state.mic_test.lock().as_ref() {
        t.set_volume(volume);
    }
}

/// The check's level, 0 to 1, or none when it isn't running.
#[tauri::command]
fn mic_test_level(state: State<AppState>) -> Option<f32> {
    state.mic_test.lock().as_ref().and_then(|t| t.level())
}

/// Records a few seconds and looks at them (see `check`). Async, so stopping
/// an earlier one doesn't hold up the window.
#[tauri::command(async)]
fn check_start(window: tauri::WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    if !engine::records() {
        return Err("Finals Replay does the recording while it's running.".into());
    }
    if let Some(s) = state.engine.status.lock().as_ref() {
        if s.live.is_some() {
            return Err("You're in a match. Check again when it's over.".into());
        }
        if s.overhead_test.is_some() {
            return Err("The overhead test is running. Check again when it's done.".into());
        }
    }
    let own = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    let settings = state.settings.lock().clone();
    let mut check = state.check.lock();
    *check = None;
    *check = Some(finals_core::check::Check::start(settings, own));
    Ok(())
}

#[tauri::command]
fn check_progress(state: State<AppState>) -> Option<finals_core::check::Progress> {
    // Busy only while an earlier one is being stopped.
    state.check.try_lock()?.as_ref().map(|c| c.progress())
}

/// Ends the check and deletes its recording.
#[tauri::command(async)]
fn check_stop(state: State<'_, AppState>) {
    state.check.lock().take();
}

#[tauri::command]
fn open_windows_settings(page: String) -> Result<(), String> {
    finals_core::browser::open_settings(&page)
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> Result<Settings, String> {
    let s = settings.sanitized();
    std::fs::create_dir_all(&s.recordings_dir).map_err(|e| format!("Recordings folder: {e}"))?;
    s.save().map_err(|e| e.to_string())?;
    if !on_trial() && let Err(e) = finals_core::autostart::apply(engine::records() && s.start_with_windows) {
        log::warn!("start with Windows: {e}");
    }
    let _ = app.asset_protocol_scope().allow_directory(&s.recordings_dir, true);
    let moved = std::mem::replace(&mut *state.settings.lock(), s.clone()).recordings_dir != s.recordings_dir;
    if moved {
        taught::open(&s.recordings_dir);
        state.old.open(&s.recordings_dir);
    }
    crew_now(&state);
    let _ = state.engine.tx.send(Command::SettingsChanged(s.clone()));
    Ok(s)
}

#[derive(Clone, Serialize)]
struct ExportEvent {
    /// The game it's from.
    id: String,
    /// A clip rather than the whole game.
    clip: bool,
    progress: f32,
    path: Option<String>,
    error: Option<String>,
}

/// How the footage becomes the video.
enum How {
    /// As it is, which is quick and keeps the quality (converted when it isn't
    /// H.264).
    Copy,
    /// Drawn again. Each part has its scene, by index; the pictures (image
    /// files) are shared. The parts in `joins` come in with a transition, and
    /// `accents` has what happens at the big moments of each, `captions` the lines
    /// that show in it, and `fade_out_ms` fades out the end.
    Draw { scenes: Vec<Scene>, which: Vec<usize>, joins: Vec<usize>, accents: Vec<Accent>, captions: Vec<Vec<Caption>>, files: Vec<Vec<u8>>, music: Option<Track>, fade_out_ms: i64 },
}

/// The interface's pictures: image files in base64.
fn picture_files(pictures: &[String]) -> Result<Vec<Vec<u8>>, String> {
    use base64::Engine;
    let files = pictures.iter().map(|p| base64::engine::general_purpose::STANDARD.decode(p)).collect::<Result<Vec<_>, _>>().map_err(|_| "A picture couldn't be read.")?;
    Ok(files)
}

/// Writes a video from a game's footage; `prep` picks the parts and the file
/// to write. See `run_export`.
fn start_export(
    app: AppHandle,
    state: &AppState,
    id: String,
    clip: bool,
    how: How,
    prep: impl FnOnce(&Store, &Session) -> Result<(Vec<Part>, std::path::PathBuf), String>,
) -> Result<(), String> {
    // The video goes to the clips folder, whichever match it's from.
    let store = state.store()?;
    let s = state.store_of(&id)?.load_session(&id).map_err(|e| e.to_string())?;
    if is_live(&s, live_id(state).as_deref()) {
        return Err("This game is still recording.".into());
    }
    let (parts, out) = prep(&store, &s)?;
    run_export(app, state, id, clip, how, parts, out)
}

/// Writes `parts` to `out` in the background, one video at a time. Progress,
/// then the saved path or an error, arrive as "export" events.
fn run_export(app: AppHandle, state: &AppState, id: String, clip: bool, how: How, parts: Vec<Part>, out: std::path::PathBuf) -> Result<(), String> {
    let (busy, stop) = claim_export(state, &id)?;
    std::thread::spawn(move || {
        let ev = |progress: f32, path: Option<String>, error: Option<String>| ExportEvent { id: id.clone(), clip, progress, path, error };
        let mut last = -1.0f32;
        let progress = &mut |p| {
            if p - last >= 0.01 {
                last = p;
                let _ = app.emit("export", ev(p, None, None));
            }
        };
        let cancel = &|| stop.load(Ordering::Relaxed);
        let res = match &how {
            How::Copy => finals_core::export::save(&parts, &out, progress, cancel),
            How::Draw { scenes, which, joins, accents, captions, files, music, fade_out_ms } => files
                .iter()
                .map(|f| finals_core::render::picture(f))
                .collect::<anyhow::Result<Vec<_>>>()
                .and_then(|pictures| {
                    // One scene is for every part.
                    let shots: Vec<_> = parts.iter().enumerate().map(|(i, p)| (p.clone(), &scenes[which.get(i).copied().unwrap_or(0)])).collect();
                    finals_core::render::render(&shots, joins, accents, captions, &pictures, music.as_ref(), *fade_out_ms, &out, progress, cancel)
                }),
        };
        *busy.lock() = None;
        let done = match res {
            Ok(()) => ev(1.0, Some(out.to_string_lossy().into_owned()), None),
            Err(e) => {
                log::warn!("export {id}: {e:#}");
                ev(0.0, None, Some(format!("{e:#}")))
            }
        };
        let _ = app.emit("export", done);
    });
    Ok(())
}

type Claim = (Arc<Mutex<Option<String>>>, Arc<AtomicBool>);

/// Takes the one place for a video being made. Whoever has it empties the
/// first when done, and stops when the second says so.
fn claim_export(state: &AppState, id: &str) -> Result<Claim, String> {
    let mut busy = state.exporting.lock();
    if busy.is_some() {
        return Err("Another video is being saved.".into());
    }
    *busy = Some(id.to_string());
    state.stop_export.store(false, Ordering::Relaxed);
    Ok((state.exporting.clone(), state.stop_export.clone()))
}

/// A file to write in one of the recordings folder's subfolders.
fn new_file(store: &Store, folder: &str, name: &str) -> Result<std::path::PathBuf, String> {
    let dir = store.root.join(folder);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(finals_core::export::unique_path(&dir, name))
}

/// Merges a game's footage into one MP4 in `<recordings>\exports`.
#[tauri::command]
fn export_game(app: AppHandle, state: State<AppState>, id: String) -> Result<(), String> {
    start_export(app, &state, id, false, How::Copy, |store, s| {
        let parts: Vec<_> = store.footage(s).into_iter().map(|(path, _)| Part { path, from_ms: 0, to_ms: None }).collect();
        if parts.is_empty() {
            return Err("This game has no footage.".into());
        }
        Ok((parts, new_file(store, "exports", &finals_core::export::export_name(s))?))
    })
}

/// Saves the footage between two moments of a game to `<recordings>\clips`.
#[tauri::command]
fn export_clip(app: AppHandle, state: State<AppState>, id: String, from_ms: i64, to_ms: i64, title: String) -> Result<(), String> {
    long_enough(from_ms, to_ms)?;
    start_export(app, &state, id, true, How::Copy, |store, s| clip_of(store, s, from_ms, to_ms, &title))
}

fn long_enough(from_ms: i64, to_ms: i64) -> Result<(), String> {
    if to_ms - from_ms < finals_core::clip::MIN_CLIP_MS { Err("That clip is too short.".into()) } else { Ok(()) }
}

/// The footage between two moments of a game, and the clip file for it.
fn clip_of(store: &Store, s: &Session, from_ms: i64, to_ms: i64, title: &str) -> Result<(Vec<Part>, std::path::PathBuf), String> {
    let parts = finals_core::export::clip_parts(&store.footage(s), from_ms, to_ms);
    if parts.is_empty() {
        return Err("There's no footage in that part of the game.".into());
    }
    Ok((parts, new_file(store, finals_core::clips::FOLDER, &finals_core::export::clip_name(s, title, from_ms))?))
}

fn planned_accent(hits: &[finals_core::accent::PlannedHit], map: impl Fn(i64) -> Option<i64>) -> Accent {
    Accent {
        hits: hits
            .iter()
            .filter_map(|h| Some(finals_core::accent::Hit { at: map(h.at_ms)? * finals_core::clip::TICKS_PER_MS, slow: h.slow, zoom: h.zoom, stay: h.stay }))
            .collect(),
    }
}

/// A caption, as the interface asks for it: when it shows, on the clip's clock,
/// and which picture where.
#[derive(serde::Deserialize, Clone)]
struct CaptionAsk {
    from_ms: i64,
    to_ms: i64,
    index: usize,
    place: Rect,
}

/// The captions on the clock of a file: `clock` tells where a moment is in it,
/// clamped to `[from_ms, to_ms]` so cut-out idle stretches don't carry captions.
fn captions_in_range(all: &[CaptionAsk], from_ms: i64, to_ms: i64, clock: impl Fn(i64) -> Option<i64>) -> Vec<Caption> {
    let tick = |ms: i64| clock(ms).map(|t| t * finals_core::clip::TICKS_PER_MS);
    all.iter()
        .filter_map(|c| {
            let f = c.from_ms.max(from_ms);
            let t = c.to_ms.min(to_ms);
            if t <= f {
                return None;
            }
            Some(Caption { from: tick(f)?, to: tick(t)?, index: c.index, place: c.place })
        })
        .collect()
}

/// Saves an edited clip: the footage between two moments of a game (`id`), or
/// of a saved clip (`path`, counted from its start), drawn as `scene` says.
/// `pictures` are image files in base64, `elims_ms` are elims on a saved clip's
/// clock, `captions` are on the same clock.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn render_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
    path: Option<String>,
    from_ms: i64,
    to_ms: i64,
    title: String,
    scene: Scene,
    pictures: Vec<String>,
    music: Option<Track>,
    effects: Option<bool>,
    elims_ms: Option<Vec<i64>>,
    plain: Option<bool>,
    captions: Option<Vec<CaptionAsk>>,
) -> Result<(), String> {
    long_enough(from_ms, to_ms)?;
    let said = captions.unwrap_or_default();
    let music = music_file(&app, &state, music)?;
    let fx = effects.unwrap_or(false) && !plain.unwrap_or(false);
    let files = picture_files(&pictures)?;
    let how = |joins, accents, captions, fade_out_ms| How::Draw { scenes: vec![scene], which: Vec::new(), joins, accents, captions, files, music, fade_out_ms };
    let splice = |elims: Vec<i64>| {
        if fx {
            finals_core::accent::splice_clip(&finals_core::accent::ClipInput { from_ms, to_ms, elims_ms: elims })
        } else {
            vec![finals_core::accent::SpliceSegment { from_ms, to_ms, elims_ms: Vec::new() }]
        }
    };
    let plan_segs = |segs: &[finals_core::accent::SpliceSegment]| {
        if fx {
            let inputs: Vec<_> = segs.iter().map(|s| finals_core::accent::ClipInput { from_ms: s.from_ms, to_ms: s.to_ms, elims_ms: s.elims_ms.clone() }).collect();
            finals_core::accent::plan(&inputs)
        } else {
            finals_core::accent::Plan::default()
        }
    };
    match (id, path) {
        (Some(id), _) => {
            let store = state.store()?;
            let s = state.store_of(&id)?.load_session(&id).map_err(|e| e.to_string())?;
            if is_live(&s, live_id(&state).as_deref()) {
                return Err("This game is still recording.".into());
            }
            let footage = store.footage(&s);
            let elims = if fx {
                finals_core::highlights::own_elims(&s).into_iter().map(|e| e.t_ms).filter(|&t| t > from_ms && t < to_ms).collect()
            } else {
                Vec::new()
            };
            let segs = splice(elims);
            let plan = plan_segs(&segs);
            let (mut parts, mut joins, mut accents, mut captions) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for (si, seg) in segs.iter().enumerate() {
                let seg_to = if si + 1 == segs.len() { plan.last_to_ms.unwrap_or(seg.to_ms) } else { seg.to_ms };
                let hits = plan.hits.get(si).map(Vec::as_slice).unwrap_or(&[]);
                let found = finals_core::export::clip_parts(&footage, seg.from_ms, seg_to);
                if !found.is_empty() {
                    if fx && !parts.is_empty() {
                        joins.push(parts.len());
                    }
                    accents.extend(found.iter().map(|p| planned_accent(hits, |t| finals_core::export::in_part(&footage, p, t))));
                    captions.extend(found.iter().map(|p| captions_in_range(&said, seg.from_ms, seg_to, |t| finals_core::export::in_part(&footage, p, t))));
                    parts.extend(found);
                }
            }
            if parts.is_empty() {
                return Err("There's no footage in that part of the game.".into());
            }
            let out = new_file(&store, finals_core::clips::FOLDER, &finals_core::export::clip_name(&s, &title, from_ms))?;
            run_export(app, &state, id, true, how(joins, accents, captions, plan.fade_out_ms), parts, out)
        }
        (None, Some(path)) => {
            let store = state.store()?;
            let file = finals_core::clips::checked(&store.root, path.as_ref()).map_err(|e| e.to_string())?;
            let elims = if fx { elims_ms.unwrap_or_default() } else { Vec::new() };
            let segs = splice(elims);
            let plan = plan_segs(&segs);
            let (mut parts, mut joins, mut accents, mut captions) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for (si, seg) in segs.iter().enumerate() {
                let seg_to = if si + 1 == segs.len() { plan.last_to_ms.unwrap_or(seg.to_ms) } else { seg.to_ms };
                let hits = plan.hits.get(si).map(Vec::as_slice).unwrap_or(&[]);
                if fx && !parts.is_empty() {
                    joins.push(parts.len());
                }
                accents.push(planned_accent(hits, Some));
                captions.push(captions_in_range(&said, seg.from_ms, seg_to, Some));
                parts.push(Part { path: file.clone(), from_ms: seg.from_ms, to_ms: Some(seg_to) });
            }
            let out = new_file(&store, finals_core::clips::FOLDER, &finals_core::clips::edited_name(&file, &title))?;
            run_export(app, &state, path, true, how(joins, accents, captions, plan.fade_out_ms), parts, out)
        }
        _ => Err("There's nothing to save.".into()),
    }
}

/// One piece of a reel: part of a game (`id`) or of a saved clip (`path`).
#[derive(serde::Deserialize)]
struct ReelItem {
    id: Option<String>,
    path: Option<String>,
    from_ms: i64,
    to_ms: i64,
    /// Which of the scenes it's drawn with.
    scene: usize,
    /// Its elims on a saved clip's clock.
    #[serde(default)]
    elims_ms: Vec<i64>,
    #[serde(default)]
    plain: bool,
    #[serde(default)]
    captions: Vec<CaptionAsk>,
}

/// Saves pieces of games and clips, one after the other, as one video. With
/// `effects`, transitions, slow motion, zoom, and a finale fade-to-black are
/// mixed across the reel.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn render_reel(
    app: AppHandle,
    state: State<'_, AppState>,
    items: Vec<ReelItem>,
    title: String,
    scenes: Vec<Scene>,
    pictures: Vec<String>,
    effects: bool,
    music: Option<Track>,
) -> Result<(), String> {
    let music = music_file(&app, &state, music)?;
    let files = picture_files(&pictures)?;
    let store = state.store()?;
    let live = live_id(&state);

    enum Resolved {
        Session(Vec<(PathBuf, (i64, i64))>),
        Clip(PathBuf),
    }

    let mut resolved = Vec::with_capacity(items.len());
    let mut item_segs = Vec::with_capacity(items.len());
    let mut seg_inputs = Vec::new();
    for i in &items {
        long_enough(i.from_ms, i.to_ms)?;
        if i.scene >= scenes.len() {
            return Err("There's nothing to save.".into());
        }
        let (src, elims_ms) = match (&i.id, &i.path) {
            (Some(id), _) => {
                let s = state.store_of(id)?.load_session(id).map_err(|_| "One of the matches in the reel is gone. Take it out and try again.")?;
                if is_live(&s, live.as_deref()) {
                    return Err("One of the matches in the reel is still recording.".into());
                }
                let footage = store.footage(&s);
                let elims_ms = if effects && !i.plain {
                    finals_core::highlights::own_elims(&s).into_iter().map(|e| e.t_ms).filter(|&t| t > i.from_ms && t < i.to_ms).collect()
                } else {
                    Vec::new()
                };
                (Resolved::Session(footage), elims_ms)
            }
            (None, Some(path)) => {
                let path = finals_core::clips::checked(&store.root, path.as_ref()).map_err(|_| "One of your clips in the reel is gone. Take it out and try again.")?;
                let elims_ms = if effects && !i.plain { i.elims_ms.clone() } else { Vec::new() };
                (Resolved::Clip(path), elims_ms)
            }
            _ => return Err("There's nothing to save.".into()),
        };
        let segs = if effects && !i.plain {
            finals_core::accent::splice_clip(&finals_core::accent::ClipInput { from_ms: i.from_ms, to_ms: i.to_ms, elims_ms })
        } else {
            vec![finals_core::accent::SpliceSegment { from_ms: i.from_ms, to_ms: i.to_ms, elims_ms: Vec::new() }]
        };
        seg_inputs.extend(segs.iter().map(|s| finals_core::accent::ClipInput { from_ms: s.from_ms, to_ms: s.to_ms, elims_ms: s.elims_ms.clone() }));
        item_segs.push(segs);
        resolved.push(src);
    }

    let total_segs = seg_inputs.len();
    let plan = if effects { finals_core::accent::plan(&seg_inputs) } else { finals_core::accent::Plan::default() };
    let (mut parts, mut which, mut joins, mut accents, mut captions) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut seg_idx = 0usize;
    for ((i, src), segs) in items.iter().zip(resolved).zip(item_segs) {
        let before_parts = parts.len();
        for seg in segs {
            let seg_to = if seg_idx + 1 == total_segs { plan.last_to_ms.unwrap_or(seg.to_ms) } else { seg.to_ms };
            let hits = plan.hits.get(seg_idx).map(Vec::as_slice).unwrap_or(&[]);
            seg_idx += 1;
            match &src {
                Resolved::Session(footage) => {
                    let found = finals_core::export::clip_parts(footage, seg.from_ms, seg_to);
                    if !found.is_empty() {
                        if effects && !parts.is_empty() {
                            joins.push(parts.len());
                        }
                        accents.extend(found.iter().map(|p| planned_accent(hits, |t| finals_core::export::in_part(footage, p, t))));
                        captions.extend(found.iter().map(|p| captions_in_range(&i.captions, seg.from_ms, seg_to, |t| finals_core::export::in_part(footage, p, t))));
                        parts.extend(found);
                    }
                }
                Resolved::Clip(path) => {
                    if effects && !parts.is_empty() {
                        joins.push(parts.len());
                    }
                    accents.push(planned_accent(hits, Some));
                    captions.push(captions_in_range(&i.captions, seg.from_ms, seg_to, Some));
                    parts.push(Part { path: path.clone(), from_ms: seg.from_ms, to_ms: Some(seg_to) });
                }
            }
        }
        if parts.len() == before_parts {
            return Err("The footage of one of the clips is gone. Take it out and try again.".into());
        }
        // A piece can run over several files or spliced segments.
        which.resize(parts.len(), i.scene);
    }
    let how = How::Draw { scenes, which, joins, accents, captions, files, music, fade_out_ms: plan.fade_out_ms };
    let now = chrono::Local::now().format(finals_core::clips::TIME_FORMAT).to_string();
    let out = new_file(&store, finals_core::clips::FOLDER, &finals_core::export::titled(&title, None, Some(&now)))?;
    run_export(app, &state, "reel".into(), true, how, parts, out)
}

// ---------------------------------------------------------------- captions

fn captions_dir() -> PathBuf {
    config_dir().join(speech::FOLDER)
}

/// Stops hearing words, and the download of what does it.
static STOP_WORDS: AtomicBool = AtomicBool::new(false);
static STOP_MODEL: AtomicBool = AtomicBool::new(false);
/// One clip is heard at a time.
static HEARING: Mutex<()> = Mutex::new(());
static FETCHING: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
struct CaptionsStatus {
    ready: bool,
    /// How big the download is.
    bytes: u64,
    languages: &'static [&'static str],
    /// What tells friends' voices apart.
    friends_ready: bool,
    friends_bytes: u64,
}

/// ONNX Runtime, shared with what reads videos on the graphics card.
fn runtime_dir() -> PathBuf {
    config_dir().join(netread::FOLDER)
}

#[tauri::command(async)]
fn captions_status() -> CaptionsStatus {
    let dir = captions_dir();
    let runtime = if netread::fetched(&runtime_dir()) { 0 } else { netread::DOWNLOAD };
    CaptionsStatus { ready: speech::ready(&dir), bytes: speech::SIZE, languages: &speech::LANGUAGES, friends_ready: who::ready(&dir) && runtime == 0, friends_bytes: who::SIZE + runtime }
}

/// Downloads what hears the words, or (`friends`) what tells friends' voices
/// apart. How far it is arrives as "captions-model" events, 0 to 1.
#[tauri::command(async)]
fn get_captions_model(app: AppHandle, friends: Option<bool>) -> Result<(), String> {
    let Some(_one) = FETCHING.try_lock() else { return Err("It's being downloaded already.".into()) };
    STOP_MODEL.store(false, Ordering::Relaxed);
    let mut last = -1.0f32;
    let progress = &mut |p: f32| {
        if p - last >= 0.01 {
            last = p;
            let _ = app.emit("captions-model", p);
        }
    };
    let (dir, stop) = (captions_dir(), || STOP_MODEL.load(Ordering::Relaxed));
    let res = if friends == Some(true) {
        who::fetch(&dir, progress, &stop).and_then(|()| netread::fetch(&runtime_dir()))
    } else {
        speech::fetch(&dir, progress, &stop)
    };
    res.map_err(|e| {
        log::warn!("captions model: {e:#}");
        e.to_string()
    })
}

#[tauri::command]
fn stop_captions_model() {
    STOP_MODEL.store(true, Ordering::Relaxed);
}

/// Frees the space again.
#[tauri::command(async)]
fn remove_captions_model() {
    STOP_MODEL.store(true, Ordering::Relaxed);
    STOP_WORDS.store(true, Ordering::Relaxed);
    let (_a, _b) = (FETCHING.lock(), HEARING.lock());
    speech::remove(&captions_dir());
    who::remove(&captions_dir());
}

#[derive(Serialize)]
struct Heard {
    /// On the clip's clock.
    lines: Vec<Line>,
    language: Option<String>,
    /// From voices kept by themselves. Otherwise from all the sound of the
    /// clip, with whoever else talks in it.
    alone: bool,
}

/// A stretch of a game (`id`) or of a saved clip (`path`). A clip saved from a
/// match says which (`from_id`), and how far the match's clock is ahead of its
/// own (`ahead_ms`).
#[derive(serde::Deserialize)]
struct Stretch {
    id: Option<String>,
    path: Option<String>,
    from_ms: i64,
    to_ms: i64,
    from_id: Option<String>,
    ahead_ms: Option<i64>,
}

impl Stretch {
    /// What was kept of a voice then, by itself. None when it wasn't.
    fn voice(&self, store: &Store, whose: Whose) -> Option<Vec<f32>> {
        let (id, ahead) = match (&self.id, &self.from_id) {
            (Some(id), _) => (id, 0),
            (None, Some(id)) => (id, self.ahead_ms.unwrap_or(0)),
            _ => return None,
        };
        if import::is_old(id) {
            return None;
        }
        let s = store.load_session(id).ok()?;
        ownvoice::read(&store.root, whose, (self.from_ms + ahead, self.to_ms + ahead), (s.started_ms, s.ended_ms.unwrap_or(i64::MAX)))
    }

    /// All of its sound.
    fn sound(&self, state: &AppState, store: &Store) -> Result<Vec<f32>, String> {
        let (from_ms, to_ms) = (self.from_ms, self.to_ms);
        let parts: Vec<(i64, Part)> = match (&self.id, &self.path) {
            (Some(id), _) => {
                let store = state.store_of(id)?;
                let footage = store.footage(&store.load_session(id).map_err(|e| e.to_string())?);
                finals_core::export::clip_parts(&footage, from_ms, to_ms)
                    .into_iter()
                    .filter_map(|p| Some((footage.iter().find(|(f, _)| *f == p.path)?.1.0 + p.from_ms, p)))
                    .collect()
            }
            (None, Some(path)) => {
                let path = finals_core::clips::checked(&store.root, path.as_ref()).map_err(|e| e.to_string())?;
                vec![(from_ms, Part { path, from_ms, to_ms: Some(to_ms) })]
            }
            _ => Vec::new(),
        };
        if parts.is_empty() {
            return Err("The footage of this clip is gone.".into());
        }
        let mut all = vec![0f32; (to_ms - from_ms) as usize * voice::RATE / 1000];
        for (at, p) in parts {
            let heard = finals_core::render::heard(&p, &|| STOP_WORDS.load(Ordering::Relaxed)).map_err(|e| format!("{e:#}"))?;
            let at = ((at - from_ms).max(0) as usize * voice::RATE / 1000).min(all.len());
            let n = heard.len().min(all.len() - at);
            all[at..at + n].copy_from_slice(&heard[..n]);
        }
        Ok(all)
    }
}

/// The part of `sound` between two moments, in ms.
fn between(sound: &[f32], from: i64, to: i64) -> &[f32] {
    let at = |ms: i64| (ms.max(0) as usize * voice::RATE / 1000).min(sound.len());
    &sound[at(from)..at(to).max(at(from))]
}

/// The voices model, when it's here and works.
fn open_voices() -> Option<who::Voices> {
    let dir = captions_dir();
    if !who::ready(&dir) || !netread::fetched(&runtime_dir()) {
        return None;
    }
    who::Voices::open(&dir, &runtime_dir()).inspect_err(|e| log::warn!("captions: {e:#}")).ok()
}

/// The words in a stretch, as lines.
#[tauri::command(async)]
fn hear_clip(state: State<'_, AppState>, clip: Stretch, language: Option<String>) -> Result<Heard, String> {
    let _one = HEARING.lock();
    STOP_WORDS.store(false, Ordering::Relaxed);
    let dir = captions_dir();
    let Some(model) = speech::ready(&dir).then(|| speech::file(&dir)) else { return Err("Captions aren't downloaded yet.".into()) };
    if clip.to_ms <= clip.from_ms || clip.to_ms - clip.from_ms > 15 * 60_000 {
        return Err("That clip is too long for captions.".into());
    }
    let store = state.store()?;
    // The voices by themselves, when they were kept in that match. Each is heard
    // apart, so people can talk at once.
    let mut sounds: Vec<(Option<Whose>, Vec<f32>)> = [Whose::Own, Whose::Friends].into_iter().filter_map(|w| Some((Some(w), clip.voice(&store, w)?))).collect();
    let alone = !sounds.is_empty();
    if !alone {
        sounds.push((None, clip.sound(&state, &store)?));
    }
    // THE FINALS keeps most of the processor when it's open.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let playing = state.engine.status.lock().as_ref().is_some_and(|s| s.game_running);
    let threads = if playing { 2 } else { (cores / 2).clamp(2, 8) };
    let started = std::time::Instant::now();
    let ears = voice::Model::load();
    let mut language = language.filter(|l| speech::LANGUAGES.contains(&l.as_str()));
    let mut heard: Vec<_> = sounds.into_iter().map(|(w, s)| (w, voice::talk(&s, |x| ears.hear(x)), s)).collect();
    // Most talk first: its language is the surest, and friends share it.
    heard.sort_by_key(|(_, talk, _)| std::cmp::Reverse(talk.iter().map(|t| t.1 - t.0).sum::<usize>()));
    let mut lines: Vec<Line> = Vec::new();
    let mut words = 0;
    for (whose, talk, sound) in &heard {
        // Friends are told apart first, then each is heard alone.
        let people = match (*whose == Some(Whose::Friends) && !talk.is_empty()).then(open_voices).flatten() {
            Some(mut v) => who::split(sound, talk, |s| v.print(s)).map_err(|e| format!("{e:#}"))?,
            None => vec![talk.clone()],
        };
        for (n, talk) in people.iter().enumerate() {
            let said = speech::hear(&model, sound, talk, language.as_deref(), threads, &STOP_WORDS).map_err(|e| {
                log::warn!("captions: {e:#}");
                format!("{e:#}")
            })?;
            words += said.words.len();
            language = language.or(said.language);
            let who = whose.map(|w| if w == Whose::Own { 0 } else { n as u32 + 1 });
            lines.extend(finals_core::captions::lines(&said.words).into_iter().map(|l| Line { from: l.from + clip.from_ms, to: l.to + clip.from_ms, who, ..l }));
        }
    }
    lines.sort_by_key(|l| l.from);
    // How it went, never what was said.
    log::info!("captions: {words} words in {:.1} s, {:.1} s ({} voices kept)", (clip.to_ms - clip.from_ms) as f32 / 1000.0, started.elapsed().as_secs_f32(), if alone { heard.len() } else { 0 });
    Ok(Heard { lines, language, alone })
}

/// Lines friends said in a clip, on its clock.
#[derive(serde::Deserialize)]
struct FriendsLines {
    clip: Stretch,
    lines: Vec<(i64, i64)>,
}

/// Which friends' lines, over several clips, are the same person's. Numbered as
/// they come; None where it can't be told.
#[tauri::command(async)]
fn same_voices(state: State<'_, AppState>, clips: Vec<FriendsLines>) -> Result<Vec<Vec<Option<usize>>>, String> {
    let _one = HEARING.lock();
    let store = state.store()?;
    let mut voices = open_voices();
    let mut prints = Vec::new();
    for c in &clips {
        let sound = c.clip.voice(&store, Whose::Friends).unwrap_or_default();
        for (from, to) in &c.lines {
            let part = between(&sound, from - c.clip.from_ms, to - c.clip.from_ms);
            prints.push(voices.as_mut().and_then(|v| v.print(part).inspect_err(|e| log::warn!("captions: {e:#}")).ok()).flatten());
        }
    }
    let mut all = who::group(&prints).into_iter();
    Ok(clips.iter().map(|c| all.by_ref().take(c.lines.len()).collect()).collect())
}

#[derive(Clone, Serialize)]
struct CopyEvent {
    /// The clip, as the interface calls it.
    key: String,
    progress: f32,
    done: Option<Copied>,
    error: Option<String>,
}

#[derive(Clone, Serialize)]
struct Copied {
    path: std::path::PathBuf,
    bytes: u64,
    /// Long for its size, so it doesn't look good.
    rough: bool,
    /// It's on the clipboard. Another program can be in the way.
    pasteable: bool,
}

/// Puts a copy of a clip on the clipboard that is small enough for a chat (see
/// `share`): the footage between two moments of a game (`id`), or of a saved
/// clip (`path`). How it goes arrives as "copy" events.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn copy_clip(app: AppHandle, state: State<'_, AppState>, key: String, id: Option<String>, path: Option<String>, from_ms: i64, to_ms: i64, title: String, map: Option<String>) -> Result<(), String> {
    long_enough(from_ms, to_ms)?;
    let (parts, whole) = match (id, path) {
        (Some(id), _) => {
            let store = state.store_of(&id)?;
            let s = store.load_session(&id).map_err(|e| e.to_string())?;
            (finals_core::export::clip_parts(&store.footage(&s), from_ms, to_ms), None)
        }
        (None, Some(path)) => {
            let file = finals_core::clips::checked(&state.store()?.root, path.as_ref()).map_err(|e| e.to_string())?;
            let all = from_ms <= 0 && finals_core::store::mp4_duration_ms(&file).is_some_and(|d| to_ms >= d);
            (vec![Part { path: file.clone(), from_ms, to_ms: Some(to_ms) }], all.then_some(file))
        }
        _ => (Vec::new(), None),
    };
    if parts.is_empty() {
        return Err("The footage of this clip is gone.".into());
    }
    let name = finals_core::export::titled(&title, map.as_deref(), None);
    let (busy, stop) = claim_export(&state, &key)?;
    std::thread::spawn(move || {
        let ev = |progress: f32, done: Option<Copied>, error: Option<String>| CopyEvent { key: key.clone(), progress, done, error };
        let mut last = -1.0f32;
        let progress = &mut |p: f32| {
            // A second try starts over.
            if (p - last).abs() >= 0.01 {
                last = p;
                let _ = app.emit("copy", ev(p, None, None));
            }
        };
        let res = finals_core::share::make(&parts, whole.as_deref(), &name, progress, &|| stop.load(Ordering::Relaxed));
        *busy.lock() = None;
        let done = match res {
            Ok(s) => {
                let window = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize);
                let put = finals_core::clipboard::put_file(&s.path, window);
                if let Err(e) = &put {
                    log::warn!("clipboard: {e:#}");
                }
                ev(1.0, Some(Copied { path: s.path, bytes: s.bytes, rough: s.rough, pasteable: put.is_ok() }), None)
            }
            Err(e) => {
                log::warn!("small copy: {e:#}");
                ev(0.0, None, Some(format!("{e:#}")))
            }
        };
        let _ = app.emit("copy", done);
    });
    Ok(())
}

/// Puts a match card on the clipboard. The picture (a PNG) is the body of the call.
#[tauri::command(async)]
fn copy_card(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(png) = request.body() else { return Err("That picture can't be read.".into()) };
    let img = tauri::image::Image::from_bytes(png).map_err(|e| e.to_string())?;
    let window = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize);
    finals_core::clipboard::put_picture(png, img.rgba(), img.width(), img.height(), window).map_err(|e| {
        log::warn!("clipboard: {e:#}");
        format!("{e:#}")
    })
}

/// Saves a match card as a file and returns where. The picture is the body of
/// the call, its name (percent-encoded) a header.
#[tauri::command(async)]
fn save_card(state: State<'_, AppState>, request: tauri::ipc::Request<'_>) -> Result<std::path::PathBuf, String> {
    let tauri::ipc::InvokeBody::Raw(png) = request.body() else { return Err("That picture can't be read.".into()) };
    let name = percent_decode(request.headers().get("name").and_then(|v| v.to_str().ok()).unwrap_or_default());
    finals_core::card::save(&state.store()?.root, &name, png).map_err(|e| format!("{e:#}"))
}

/// Where the files that come with the app are.
fn app_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    // Without the \\?\ in front, which the window can't ask for.
    app.path().resource_dir().ok().map(|d| std::path::PathBuf::from(d.to_string_lossy().trim_start_matches(r"\\?\")))
}

/// The music for a video, if its song is still there.
fn music_file(app: &AppHandle, state: &AppState, music: Option<Track>) -> Result<Option<Track>, String> {
    let Some(t) = music else { return Ok(None) };
    let ours = app_dir(app).and_then(|d| finals_core::music::checked(&d, &t.path).ok());
    let path = match ours {
        Some(p) => p,
        None => finals_core::music::checked(&state.store()?.root, &t.path).map_err(|e| e.to_string())?,
    };
    Ok(Some(Track { path, ..t }))
}

/// The songs that come with the app, then those in the music folder.
#[tauri::command(async)]
fn list_music(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<finals_core::music::Song>, String> {
    let mut all = app_dir(&app).map(|d| finals_core::music::built_in(&d)).unwrap_or_default();
    all.extend(finals_core::music::list(&state.store()?.root));
    Ok(all)
}

#[tauri::command]
fn open_music_folder(state: State<AppState>) -> Result<(), String> {
    open_path(state.store()?.root.join(finals_core::music::FOLDER).to_string_lossy().into_owned())
}

/// Copies a song into the music folder. The file is the body of the call, its
/// name (percent-encoded) a header.
#[tauri::command(async)]
fn add_music(state: State<'_, AppState>, request: tauri::ipc::Request<'_>) -> Result<finals_core::music::Song, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else { return Err("That file can't be read.".into()) };
    let name = percent_decode(request.headers().get("name").and_then(|v| v.to_str().ok()).unwrap_or_default());
    finals_core::music::add(&state.store()?.root, &name, bytes, finals_core::render::check_music).map_err(|e| e.to_string())
}

/// Stops the video being saved, if there is one.
#[tauri::command]
fn cancel_export(state: State<AppState>) {
    state.stop_export.store(true, Ordering::Relaxed);
}

/// The game the window should open on, if it was created to show one.
#[tauri::command]
fn take_open_game(state: State<AppState>) -> Option<String> {
    state.open_game.lock().take()
}

/// Stops the engine, with a moment to finalise the running chunk and report.
fn stop_engine(state: &AppState) {
    let _ = state.engine.tx.send(Command::Shutdown);
    if engine::records() {
        std::thread::sleep(std::time::Duration::from_millis(2500));
    }
}

/// The title bar's close button: hide to the tray, or quit if that setting is off.
#[tauri::command]
fn close_window(app: AppHandle, window: tauri::WebviewWindow, state: State<AppState>) {
    if engine::records() && state.settings.lock().close_to_tray {
        let _ = window.hide();
        rest_window(&window);
    } else {
        stop_engine(&state);
        app.exit(0);
    }
}

#[tauri::command]
fn ranked_history(state: State<AppState>) -> Result<Vec<finals_core::ranked::HistoryEntry>, String> {
    Ok(state.store()?.ranked_history())
}

/// Your scores on the public leaderboard, as saved so far.
#[tauri::command]
fn leaderboard_points(state: State<AppState>) -> Vec<Point> {
    let s = state.settings.lock();
    Leaderboard::new(&s.recordings_dir).points(&s.player_name)
}

/// Saves your score on the leaderboard the page just downloaded.
#[tauri::command]
fn save_leaderboard_point(state: State<AppState>, season: u32, place: u32, score: i32) -> Result<Vec<Point>, String> {
    let s = state.settings.lock();
    Leaderboard::new(&s.recordings_dir).save(&s.player_name, Point { at_ms: now_ms(), season, place, score }).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn list_sessions(state: State<AppState>) -> Result<Vec<SessionSummary>, String> {
    let store = state.store()?;
    // Without the videos' matches, yours are still there.
    let videos = state.old.matches(&store.spans()).unwrap_or_else(|e| {
        log::warn!("matches from videos: {e:#}");
        Vec::new()
    });
    Ok(store.summaries_with(videos))
}

#[tauri::command]
fn get_session(state: State<AppState>, id: String) -> Result<SessionView, String> {
    if import::is_old(&id) {
        return old_session(&state, &id);
    }
    let store = state.store()?;
    let s = store.load_session(&id).map_err(|e| e.to_string())?;
    Ok(session_view(&store, s, live_id(&state).as_deref()))
}

/// A match read from a video. What you say about one is kept with the video,
/// not in the report: that's made again when the reading gets better.
fn old_session(state: &AppState, id: &str) -> Result<SessionView, String> {
    let s = state.old.session(id).map_err(|e| format!("{e:#}"))?;
    let mut v = session_view(&state.old.store().map_err(|e| e.to_string())?, s, None);
    v.questions.clear();
    v.skipped.clear();
    v.answered.clear();
    Ok(v)
}

/// Post-match work (deaths lined up with the footage, map art) for a report
/// that hasn't had it yet: normally done in the background after the game,
/// this catches up when a game page is opened first. Returns the updated
/// report if event times changed.
#[tauri::command]
async fn align_session(state: State<'_, AppState>, id: String) -> Result<Option<SessionView>, String> {
    if !engine::records() || import::is_old(&id) {
        return Ok(None); // Finals Replay does it, or it's done
    }
    let live = live_id(&state);
    if live.as_deref() == Some(id.as_str()) {
        return Ok(None);
    }
    let root = state.store()?.root.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let store = Store::new(&root).map_err(|e| e.to_string())?;
        let s = finals_core::postmatch::run(&store, &id, &|| false).map_err(|e| e.to_string())?;
        Ok::<_, String>(s.map(|s| session_view(&store, s, None)))
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(res.map(|mut v| {
        v.live = false;
        v
    }))
}

/// Pictures and colour of each map, for the games list.
#[tauri::command]
fn map_art(state: State<AppState>) -> Result<std::collections::BTreeMap<String, finals_core::store::MapArt>, String> {
    Ok(state.store()?.map_art())
}

#[tauri::command]
fn delete_session(state: State<AppState>, id: String) -> Result<(), String> {
    if live_id(&state).as_deref() == Some(id.as_str()) {
        return Err("This game is still in progress.".into());
    }
    if !engine::records() {
        return Err("Delete games in Finals Replay for now: it looks after the recordings.".into());
    }
    if import::is_old(&id) {
        return Err("That match is in one of your own videos, which this app doesn't delete.".into());
    }
    state.store()?.delete_session(&id).map_err(|e| e.to_string())
}

/// Keeps a match's footage from being cleared, or lets it go again.
#[tauri::command(async)]
fn keep_match(state: State<AppState>, id: String, on: bool) -> Result<(), String> {
    if !engine::records() {
        return Err("Finals Replay is running and looks after the recordings, and it can't keep matches.".into());
    }
    if import::is_old(&id) {
        return Err("That match is in one of your own videos, which this app never deletes.".into());
    }
    let store = state.store()?;
    if on && !store.session_path(&id).exists() {
        return Err("That match is gone.".into());
    }
    store.set_kept(&id, on).map_err(|e| format!("{e:#}"))
}

/// What clearing matches older than this many days would delete now.
#[tauri::command(async)]
fn old_footage(state: State<AppState>, days: u32) -> Result<Room, String> {
    state.store()?.old_footage(days, now_ms(), live_id(&state).as_deref()).map_err(|e| format!("{e:#}"))
}

/// Clears the footage of old matches, when that's chosen: soon after the app
/// starts or the choice changes, and every hour. Never during a match or while
/// a video is being saved from footage.
fn clear_old_footage(app: AppHandle) {
    use std::time::{Duration, Instant};
    std::thread::spawn(move || {
        // The recorder looks after the reports first when it starts.
        std::thread::sleep(Duration::from_secs(60));
        let mut done: Option<(u32, PathBuf, Instant)> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let st = app.state::<AppState>();
            let (days, dir) = {
                let s = st.settings.lock();
                (s.clear_after_days, s.recordings_dir.clone())
            };
            let fresh = done.as_ref().is_some_and(|(n, d, at)| *n == days && *d == dir && at.elapsed() < Duration::from_secs(3600));
            if days == 0 || fresh || live_id(&st).is_some() || st.exporting.lock().is_some() || st.updating.load(Ordering::Relaxed) {
                continue;
            }
            match st.store().and_then(|s| s.clear_old(days, now_ms(), None).map_err(|e| format!("{e:#}"))) {
                Ok(ids) if !ids.is_empty() => {
                    log::info!("cleanup: removed footage of {} matches older than {days} days", ids.len());
                    let _ = app.emit("footage-cleared", ids);
                }
                Ok(_) => {}
                Err(e) => log::warn!("cleanup: {e}"),
            }
            done = Some((days, dir, Instant::now()));
        }
    });
}

/// A report to edit. While Finals Replay is still writing it, an edit would be
/// lost or undo what it wrote.
fn load_finished(store: &Store, id: &str) -> Result<Session, String> {
    let s = store.load_session(id).map_err(|e| e.to_string())?;
    if is_live(&s, None) {
        return Err("This game is still recording.".into());
    }
    Ok(s)
}

fn old_event(state: &AppState, id: &str, event: u32) -> Result<finals_core::session::Event, String> {
    let s = state.old.session(id).map_err(|e| format!("{e:#}"))?;
    s.matches.into_iter().flat_map(|m| m.events).find(|e| e.id == event).ok_or_else(|| "Event not found".into())
}

/// action: "remove" | "restore" | "confirm"
#[tauri::command]
fn update_event(state: State<AppState>, session_id: String, event_id: u32, action: String) -> Result<SessionView, String> {
    if import::is_old(&session_id) {
        let e = old_event(&state, &session_id, event_id)?;
        // One you added is gone when it's taken out.
        let real = if action != "remove" { Some(true) } else if e.source == Source::Manual { None } else { Some(false) };
        state.old.fix_event(&session_id, e.kind, e.t_ms, real, e.user_who).map_err(|e| format!("{e:#}"))?;
        return old_session(&state, &session_id);
    }
    let store = state.store()?;
    let mut s = load_finished(&store, &session_id)?;
    let mut found = false;
    for m in &mut s.matches {
        if let Some(e) = m.events.iter_mut().find(|e| e.id == event_id) {
            found = true;
            match action.as_str() {
                "remove" => {
                    e.status = EventStatus::Removed;
                    e.user_locked = false;
                }
                "restore" => {
                    // Restored by hand: automatic passes leave it alone.
                    e.status = EventStatus::Unverified;
                    e.user_locked = true;
                }
                "confirm" => e.user_locked = true,
                _ => return Err("unknown action".into()),
            }
        }
    }
    if !found {
        // Inferred markers are regenerated on recalibration; pin one to keep it.
        return Err("Event not found".into());
    }
    s.recompute();
    store.save_session(&s).map_err(|e| e.to_string())?;
    Ok(session_view(&store, s, live_id(&state).as_deref()))
}

/// Name the other player of an elim/death by hand (None hands it back to
/// the automatic reads).
#[tauri::command]
fn set_event_who(app: AppHandle, state: State<AppState>, session_id: String, event_id: u32, who: Option<String>) -> Result<SessionView, String> {
    let who = who.map(|w| w.trim().to_string()).filter(|w| !w.is_empty());
    if import::is_old(&session_id) {
        let e = old_event(&state, &session_id, event_id)?;
        // Without a name it's back to what was read, unless you added it.
        let real = (who.is_some() || e.source == Source::Manual).then_some(true);
        state.old.fix_event(&session_id, e.kind, e.t_ms, real, who).map_err(|e| format!("{e:#}"))?;
        return old_session(&state, &session_id);
    }
    teach(&app, &state, &session_id, |s, t| {
        confirm::name_event(s, t, event_id, who.as_deref())?;
        s.recompute_with(t);
        Ok(())
    })
}

/// Change a match together with what the app knows from your answers, then
/// bring the other matches up to date in the background ("session-updated").
fn teach(app: &AppHandle, state: &AppState, id: &str, f: impl FnOnce(&mut Session, &mut Taught) -> Result<(), String>) -> Result<SessionView, String> {
    let store = state.store()?;
    let root = state.settings.lock().recordings_dir.clone();
    let _one = confirm::editing();
    let mut s = load_finished(&store, id)?;
    let before = taught::current();
    let mut done = Ok(());
    let new = taught::change(&root, |t| {
        let old = t.clone();
        done = f(&mut s, t);
        if done.is_err() {
            *t = old;
        }
    })
    .map_err(|e| e.to_string())?;
    done?;
    store.save_session(&s).map_err(|e| e.to_string())?;
    if new {
        let now = taught::current();
        let gone: Vec<String> = before.names.iter().filter(|n| !now.names.contains(n)).map(|n| n.read.clone()).collect();
        spread(app, store.clone(), id.to_string(), gone);
    }
    Ok(session_view(&store, s, live_id(state).as_deref()))
}

fn spread(app: &AppHandle, store: Store, except: String, gone: Vec<String>) {
    let app = app.clone();
    std::thread::spawn(move || {
        for id in confirm::spread(&store, &except, &gone) {
            let _ = app.emit("session-updated", id);
        }
    });
}

/// Answer something the app wasn't sure of: a player's name, or a weapon (""
/// for an icon that is none).
#[tauri::command]
fn answer_question(app: AppHandle, state: State<AppState>, session_id: String, id: String, answer: String) -> Result<SessionView, String> {
    teach(&app, &state, &session_id, |s, t| confirm::answer(s, t, &id, Reply::Is(answer)))
}

#[tauri::command]
fn skip_question(app: AppHandle, state: State<AppState>, session_id: String, id: String) -> Result<SessionView, String> {
    teach(&app, &state, &session_id, |s, t| confirm::answer(s, t, &id, Reply::Skip))
}

/// Ask what was skipped in this match again.
#[tauri::command]
fn ask_skipped(app: AppHandle, state: State<AppState>, session_id: String) -> Result<SessionView, String> {
    teach(&app, &state, &session_id, |s, _| {
        s.skipped.clear();
        Ok(())
    })
}

#[tauri::command]
fn undo_answer(app: AppHandle, state: State<AppState>, session_id: String, id: String) -> Result<SessionView, String> {
    teach(&app, &state, &session_id, |s, t| confirm::undo(s, t, &id))
}

/// Weapons to pick from: the ones it knows, and the ones you added.
#[tauri::command]
fn list_weapons() -> Vec<String> {
    let mut v = finals_core::weapon::known_weapons();
    v.extend(taught::current().icons.iter().map(|i| i.weapon.clone()).filter(|w| !w.is_empty()));
    v.sort_by_key(|w| w.to_lowercase());
    v.dedup();
    v
}

/// How many names and icons your answers taught the app.
#[tauri::command]
fn taught_count() -> (usize, usize) {
    let t = taught::current();
    (t.names.len(), t.icons.len())
}

/// Forget all of it. What you answered stays in the matches you answered it in.
#[tauri::command]
fn forget_taught(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let store = state.store()?;
    let root = state.settings.lock().recordings_dir.clone();
    let gone = taught::current().names.iter().map(|n| n.read.clone()).collect();
    if taught::change(&root, |t| *t = Taught::default()).map_err(|e| e.to_string())? {
        spread(&app, store, String::new(), gone);
    }
    Ok(())
}

/// RS going in and after a ranked game, entered by hand (None clears one).
/// The ranked games around it are worked out again.
#[tauri::command]
fn set_ranked_rs(state: State<AppState>, session_id: String, before: Option<i32>, after: Option<i32>) -> Result<SessionView, String> {
    let store = state.store()?;
    let mut s = load_finished(&store, &session_id)?;
    let ok = |v: Option<i32>| v.filter(|x| (0..=200_000).contains(x));
    let r = s.ranked.get_or_insert_with(Default::default);
    r.rs_before_manual = ok(before);
    r.rs_after_manual = ok(after);
    r.reconcile();
    store.save_session(&s).map_err(|e| e.to_string())?;
    store.heal_ranked();
    let s = store.load_session(&session_id).map_err(|e| e.to_string())?;
    Ok(session_view(&store, s, live_id(&state).as_deref()))
}

/// Add a manual elim/death/bookmark at a time (used from the replay viewer).
#[tauri::command]
fn add_event(state: State<AppState>, session_id: String, t_ms: i64, kind: String) -> Result<SessionView, String> {
    let kind = match kind.as_str() {
        "elim" => EventKind::Elim,
        "death" => EventKind::Death,
        _ => EventKind::Bookmark,
    };
    if import::is_old(&session_id) {
        state.old.fix_event(&session_id, kind, t_ms, Some(true), None).map_err(|e| format!("{e:#}"))?;
        return old_session(&state, &session_id);
    }
    let store = state.store()?;
    let mut s = load_finished(&store, &session_id)?;
    let idx = s.matches.iter().rposition(|m| m.started_ms <= t_ms).unwrap_or(0);
    if s.matches.is_empty() {
        return Err("No matches in this game".into());
    }
    let id = s.next_event_id.max(1);
    s.next_event_id = id + 1;
    s.matches[idx].events.push(finals_core::session::Event {
        id,
        t_ms,
        kind,
        detail: Some("Added manually".into()),
        raw_detail: None,
        team: None,
        weapon: None,
        source: Source::Manual,
        confidence: 1.0,
        status: EventStatus::Unverified,
        range_start_ms: None,
        user_locked: true,
        user_who: None,
    });
    s.recompute();
    store.save_session(&s).map_err(|e| e.to_string())?;
    Ok(session_view(&store, s, live_id(&state).as_deref()))
}

#[tauri::command]
fn finish_session(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::FinishSession);
}

#[tauri::command]
fn add_live_bookmark(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::Bookmark);
}

#[tauri::command]
fn start_overhead_test(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::OverheadTest);
}

#[tauri::command]
fn stop_overhead_test(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::StopOverheadTest);
}

/// Path to the newest `overhead_test_*.txt` report in the recordings folder.
#[tauri::command]
fn last_overhead_report(state: State<AppState>) -> Result<Option<String>, String> {
    let root = state.store()?.root;
    let newest = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("overhead_test_") && n.ends_with(".txt"))
        })
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    Ok(newest.map(|p| p.to_string_lossy().into_owned()))
}

/// Save or clear a match's quick feeling rating (1 = rough .. 5 = great).
#[tauri::command]
fn set_session_feeling(state: State<AppState>, id: String, feeling: Option<u8>) -> Result<Option<u8>, String> {
    if feeling.is_some_and(|f| !(1..=5).contains(&f)) {
        return Err("Feeling must be between 1 and 5.".into());
    }
    let store = state.store_of(&id)?;
    let mut s = store.load_session(&id).map_err(|e| e.to_string())?;
    s.feeling = feeling;
    store.save_session(&s).map_err(|e| e.to_string())?;
    Ok(s.feeling)
}

#[derive(Serialize)]
struct CommunityPreview {
    endpoint_ready: bool,
    count: usize,
    sample: Option<finals_core::community::SharedMatch>,
    rollup: finals_core::community::CommunityRollup,
}

fn shared_rows(state: &AppState) -> Result<Vec<finals_core::community::SharedMatch>, String> {
    let store = state.store()?;
    let videos = state.old.matches(&store.spans()).unwrap_or_default();
    let all = store.summaries_with(videos);
    Ok(all.iter().filter_map(|s| finals_core::community::from_summary(s, env!("CARGO_PKG_VERSION"))).collect())
}

#[tauri::command]
fn community_preview(state: State<AppState>) -> Result<CommunityPreview, String> {
    let rows = shared_rows(&state)?;
    let rollup = finals_core::community::summarize(&rows);
    Ok(CommunityPreview {
        endpoint_ready: finals_core::community::endpoint().is_some(),
        count: rows.len(),
        sample: rows.into_iter().next(),
        rollup,
    })
}

/// Writes anonymized match summaries as JSON or CSV in the recordings folder.
#[tauri::command]
fn export_open_data(state: State<AppState>, format: String) -> Result<String, String> {
    let rows = shared_rows(&state)?;
    let root = state.store()?.root;
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let (ext, body) = match format.to_ascii_lowercase().as_str() {
        "csv" => ("csv", finals_core::community::to_csv(&rows)),
        _ => ("json", serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?),
    };
    let out = finals_core::export::unique_path(&root, &format!("vshub-open-data-{day}.{ext}"));
    std::fs::write(&out, body).map_err(|e| e.to_string())?;
    Ok(out.to_string_lossy().into_owned())
}

/// The clips saved so far, newest first.
#[tauri::command(async)]
fn list_clips(state: State<'_, AppState>) -> Result<Vec<finals_core::clips::SavedClip>, String> {
    Ok(finals_core::clips::list(&state.store()?.root))
}

/// Gives a clip a new title. Returns its new path.
#[tauri::command(async)]
fn rename_clip(state: State<'_, AppState>, path: String, title: String) -> Result<std::path::PathBuf, String> {
    finals_core::clips::rename(&state.store()?.root, path.as_ref(), &title).map_err(|e| e.to_string())
}

/// Moves a clip to the Recycle Bin.
#[tauri::command(async)]
fn delete_clip(state: State<'_, AppState>, path: String) -> Result<(), String> {
    finals_core::clips::delete(&state.store()?.root, path.as_ref()).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_path(path: String) -> Result<(), String> {
    finals_core::explorer::open_folder(path.as_ref()).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn open_config_dir() -> Result<(), String> {
    open_path(config_dir().to_string_lossy().to_string())
}

const HUB_URL: &str = "https://vshub.io";

/// Opens Versus Hub in the default browser (no URL comes from the UI).
#[tauri::command]
fn open_hub() -> Result<(), String> {
    std::process::Command::new("explorer").arg(HUB_URL).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// The author of Finals Replay, which this app is built on.
const SUPPORT_URL: &str = "https://ko-fi.com/quentinsoftpaw";

/// Opens the fixed Ko-fi page in the default browser (no URL comes from the UI).
#[tauri::command]
fn open_support() -> Result<(), String> {
    std::process::Command::new("explorer").arg(SUPPORT_URL).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn reveal_file(path: String) -> Result<(), String> {
    finals_core::explorer::show_file(path.as_ref()).map_err(|e| format!("{e:#}"))
}

// ---------------------------------------------------------------- old recordings

#[derive(Clone, Serialize)]
struct OldProgress {
    /// The video being read, and how much of it was.
    id: Option<String>,
    /// How many are being read.
    at_once: usize,
    /// How much of them, added up.
    progress: f32,
    waiting: usize,
    /// How many are gone through again, which the player needn't see.
    again: usize,
    /// How many there are, read or not.
    total: usize,
    /// Each of them, and how far it is.
    reading: Vec<(String, f32)>,
    /// How much of the PC it may take.
    level: Level,
    /// How long the rest takes, once that's known.
    left_ms: Option<u64>,
    /// Why none is being read, if some are waiting: "paused", "game" or "viewer".
    held: Option<&'static str>,
}

#[derive(Serialize)]
struct OldView {
    #[serde(flatten)]
    view: import::View,
    now: OldProgress,
}

fn game_open(app: &AppHandle) -> bool {
    finals_core::game::find_process(&app.state::<AppState>().settings.lock().game_process).is_some()
}

fn old_progress(app: &AppHandle) -> OldProgress {
    let st = app.state::<AppState>();
    let reading = st.old.shown(st.reading.lock().clone());
    let held = if st.old.paused() {
        Some("paused")
    } else if !engine::records() {
        Some("viewer")
    } else if reading.is_empty() && game_open(app) {
        Some("game")
    } else {
        None
    };
    let left_ms = held.is_none().then(|| st.old.left(&reading)).flatten().map(|d| d.as_millis() as u64);
    let level = st.settings.lock().import_level;
    OldProgress { level, left_ms, id: reading.first().map(|r| r.0.clone()), at_once: reading.len(), progress: reading.iter().map(|r| r.1).sum(), waiting: st.old.waiting(), again: st.old.again(), total: st.old.count(), reading, held }
}

fn old_view(app: &AppHandle) -> Result<OldView, String> {
    let view = {
        let st = app.state::<AppState>();
        st.old.view(&st.store()?.spans()).map_err(|e| format!("{e:#}"))?
    };
    Ok(OldView { view, now: old_progress(app) })
}

#[tauri::command(async)]
fn old_recordings(app: AppHandle) -> Result<OldView, String> {
    old_view(&app)
}

/// How far the reading is, without the videos themselves.
#[tauri::command(async)]
fn old_now(app: AppHandle) -> OldProgress {
    old_progress(&app)
}

/// Asks for a folder of videos and adds what's in it. None if none was picked.
#[tauri::command(async)]
fn add_old_folder(app: AppHandle) -> Result<Option<usize>, String> {
    let owner = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map_or(0, |h| h.0 as isize);
    let Some(folder) = import::pick_folder(owner).map_err(|e| format!("{e:#}"))? else { return Ok(None) };
    app.state::<AppState>().old.add(&folder).map(Some).map_err(|e| format!("{e:#}"))
}

/// The other names you had in the game, for videos from back then.
#[tauri::command(async)]
fn set_old_names(app: AppHandle, names: Vec<String>) -> Result<OldView, String> {
    app.state::<AppState>().old.set_names(names).map_err(|e| format!("{e:#}"))?;
    old_view(&app)
}

/// Whether a name seen in the player's place is theirs.
#[tauri::command(async)]
fn say_old_name(app: AppHandle, name: String, mine: bool) -> Result<OldView, String> {
    app.state::<AppState>().old.say_name(&name, mine).map_err(|e| format!("{e:#}"))?;
    old_view(&app)
}

/// What the player says about an elim in an old recording: there is one, there
/// isn't, or (None) whatever the app thinks.
#[tauri::command(async)]
fn fix_old_elim(app: AppHandle, id: String, at_ms: i64, real: Option<bool>) -> Result<OldView, String> {
    app.state::<AppState>().old.fix(&id, at_ms, real).map_err(|e| format!("{e:#}"))?;
    old_view(&app)
}

/// Puts a video with your matches or with the clips.
#[tauri::command(async)]
fn place_old_video(app: AppHandle, id: String, to: finals_core::bucket::Bucket) -> Result<OldView, String> {
    app.state::<AppState>().old.place(&id, to).map_err(|e| format!("{e:#}"))?;
    old_view(&app)
}

/// What you say about a match in a video: its mode, map or how it ended.
#[tauri::command(async)]
fn say_old_match(app: AppHandle, id: String, said: finals_core::bucket::Said) -> Result<OldView, String> {
    if said.mode.as_ref().is_some_and(|m| !finals_core::modes::is_known(m)) {
        return Err("That isn't one of the game's modes.".into());
    }
    app.state::<AppState>().old.say(&id, said).map_err(|e| format!("{e:#}"))?;
    old_view(&app)
}

#[derive(Serialize)]
struct GameLists {
    /// The game's modes, to pick from: each group's title and modes.
    modes: Vec<(&'static str, Vec<&'static str>)>,
    /// The same for the maps.
    maps: Vec<(&'static str, Vec<String>)>,
    /// Modes with one side against the other.
    sides: Vec<&'static str>,
}

#[tauri::command]
fn game_lists() -> GameLists {
    use finals_core::modes;
    let event = |m: &str| modes::EVENT_MAPS.iter().any(|e| e.0 == m);
    let mut maps = finals_core::hud::HudProfile::default_profile().def.rules.maps;
    maps.retain(|m| !event(m));
    maps.sort();
    GameLists { modes: modes::groups(), maps: vec![("Maps", maps), ("Event maps", modes::EVENT_MAPS.iter().map(|m| m.0.into()).collect())], sides: modes::two_sided() }
}

/// Takes a folder off the list. The videos in it stay as they are.
#[tauri::command(async)]
fn remove_old_folder(app: AppHandle, folder: String) -> Result<OldView, String> {
    app.state::<AppState>().old.remove(folder.as_ref()).map_err(|e| format!("{e:#}"))?;
    old_view(&app)
}

#[tauri::command(async)]
fn pause_old(app: AppHandle, on: bool) -> Result<OldView, String> {
    app.state::<AppState>().old.pause(on).map_err(|e| format!("{e:#}"))?;
    old_view(&app)
}

/// How much of the PC importing takes from now on.
#[tauri::command(async)]
fn set_old_level(app: AppHandle, level: Level) -> Result<OldProgress, String> {
    let st = app.state::<AppState>();
    let s = {
        let mut s = st.settings.lock();
        s.import_level = level;
        s.clone()
    };
    s.save().map_err(|e| format!("{e:#}"))?;
    crew_now(&st);
    let _ = st.engine.tx.send(Command::SettingsChanged(s));
    Ok(old_progress(&app))
}

/// As many readers as the level and the free memory allow now.
fn crew_now(st: &AppState) {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    st.old.1.set(st.settings.lock().import_level, cores, finals_core::crew::free_memory());
}

/// Reads old recordings while THE FINALS is closed, with as much of the PC as
/// the player lets it. Tells how it goes with "old" events.
fn read_old_recordings(app: AppHandle) {
    use std::time::{Duration, Instant};
    let run = move || {
        // Not while the app is starting.
        std::thread::sleep(Duration::from_secs(5));
        app.state::<AppState>().old.look_again();
        // The graphics card's memory is only taken while there's something to
        // read. None: not looked at yet.
        let mut net: Option<Option<NetReader>> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let st = app.state::<AppState>();
            let busy = || st.old.paused() || st.exporting.lock().is_some() || st.updating.load(Ordering::Relaxed) || game_open(&app);
            if busy() {
                net = None;
                continue;
            }
            if net.is_none() && st.old.wants_card() {
                net = Some(match netread::on_the_card(&config_dir().join(netread::FOLDER)) {
                    Ok(card) => {
                        if let Err(e) = st.old.card_tried(card.is_some()) {
                            log::warn!("old recordings: {e:#}");
                        }
                        card
                    }
                    Err(e) => {
                        // No internet, say. Tried again when the app next starts.
                        log::warn!("the graphics card's text reader: {e:#}");
                        None
                    }
                });
            }
            if st.old.waiting() + st.old.again() == 0 {
                // Kept when it can't be had, not to ask for it all the time.
                if matches!(net, Some(Some(_))) {
                    net = None;
                    log::info!("old recordings: all read, the graphics card's text reader is closed");
                }
                continue;
            }
            let player = st.settings.lock().player_name.clone();
            if player.is_empty() {
                continue; // your elims can't be told from the others'
            }
            let (prof, _) = finals_core::hud::HudProfile::load_or_default(&config_dir());
            // Asked for every picture; looking for the game takes longer. A
            // video being made waits for nothing, but no more are started.
            let last = Mutex::new((Instant::now(), false));
            let stop = || {
                let mut l = last.lock();
                if !l.1 && l.0.elapsed() > Duration::from_secs(1) {
                    *l = (Instant::now(), st.old.paused() || st.updating.load(Ordering::Relaxed) || game_open(&app));
                }
                l.1
            };
            let said = Mutex::new((Instant::now(), 0usize));
            let told = |going: &[(String, f32)]| {
                let mut s = said.lock();
                *st.reading.lock() = going.to_vec();
                if s.0.elapsed() > Duration::from_millis(300) || s.1 != going.len() {
                    *s = (Instant::now(), going.len());
                    let _ = app.emit("old", old_progress(&app));
                }
            };
            crew_now(&st);
            // A video being made gets the PC once those at it are done.
            let enough = || st.exporting.lock().is_some();
            log::info!("old recordings: {} to read, {} to go through again, PC use {:?}", st.old.waiting(), st.old.again(), st.settings.lock().import_level);
            let res = st.old.read_waiting(&player, &prof, &enough, net.as_ref().and_then(Option::as_ref), &stop, &told);
            st.reading.lock().clear();
            log::info!("old recordings: stopped with {} left to read, {} to go through again", st.old.waiting(), st.old.again());
            if let Err(e) = res {
                // The disk is full or the like: not again and again.
                log::warn!("old recordings: {e:#}");
                std::thread::sleep(Duration::from_secs(60));
            }
            let _ = app.emit("old", old_progress(&app));
        }
    };
    let _ = std::thread::Builder::new().name("old-recordings".into()).spawn(run);
}

// ---------------------------------------------------------------- YouTube

fn youtube_config() -> Result<Config, String> {
    Config::built_in().ok_or_else(|| "This version can't publish to YouTube.".into())
}

fn youtube_vault(config: &Config) -> WindowsVault {
    WindowsVault::new(if config.test { "VSHUB Clips test/YouTube" } else { "VSHUB Clips/YouTube" })
}

/// Marks signing in or uploading as going on, one at a time.
fn youtube_begin(state: &AppState) -> Result<Arc<AtomicBool>, String> {
    let mut busy = state.youtube.lock();
    if busy.is_some() {
        return Err("Something is already on its way to YouTube.".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    *busy = Some(stop.clone());
    Ok(stop)
}

#[derive(Serialize)]
struct YoutubeStatus {
    connected: bool,
    /// Not the real YouTube, but a stand-in for trying things out.
    test: bool,
}

/// None when this build can't publish, and then nothing about it shows.
#[tauri::command(async)]
fn youtube_status() -> Option<YoutubeStatus> {
    let config = Config::built_in()?;
    Some(YoutubeStatus { connected: youtube_vault(&config).load().is_some(), test: config.test })
}

/// Lets the player connect their channel in the browser. Answers when they're
/// done there.
#[tauri::command]
async fn youtube_connect(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let config = youtube_config()?;
    let stop = youtube_begin(&state)?;
    let res = tauri::async_runtime::spawn_blocking(move || {
        let vault = youtube_vault(&config);
        youtube::connect(&config, &vault, &open_page, &|| stop.load(Ordering::Relaxed)).map_err(|e| e.to_string())
    })
    .await;
    *state.youtube.lock() = None;
    // Back from the browser.
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        show_main(&h);
    });
    res.map_err(|e| e.to_string())?
}

/// Forgets the channel. False if Google couldn't be told.
#[tauri::command(async)]
fn youtube_disconnect(state: State<'_, AppState>) -> Result<bool, String> {
    let config = youtube_config()?;
    youtube_begin(&state)?;
    let res = youtube::disconnect(&config, &youtube_vault(&config));
    *state.youtube.lock() = None;
    res.map_err(|e| e.to_string())
}

#[derive(Clone, Serialize)]
struct YoutubeEvent {
    /// The clip it's about.
    path: String,
    progress: f64,
    /// The connection is gone and it's being tried again.
    waiting: bool,
    video: Option<youtube::Video>,
    error: Option<String>,
}

/// Uploads a saved clip in the background: the player's press on Publish, and
/// the only way anything goes to YouTube. "youtube" events tell how it goes.
#[tauri::command(async)]
fn youtube_publish(app: AppHandle, state: State<'_, AppState>, path: String, post: youtube::Post) -> Result<(), String> {
    let config = youtube_config()?;
    let file = finals_core::clips::checked(&state.store()?.root, path.as_ref()).map_err(|e| e.to_string())?;
    let stop = youtube_begin(&state)?;
    let busy = state.youtube.clone();
    std::thread::spawn(move || {
        let ev = |progress: f64, waiting: bool| YoutubeEvent { path: path.clone(), progress, waiting, video: None, error: None };
        let mut last = (-1.0f64, false);
        let mut progress = |p| {
            let (at, waiting) = match p {
                youtube::Progress::Sending(at) => (at, false),
                youtube::Progress::Waiting(at) => (at, true),
            };
            if (at - last.0).abs() >= 0.005 || waiting != last.1 {
                last = (at, waiting);
                let _ = app.emit("youtube", ev(at, waiting));
            }
        };
        let res = youtube::publish(&config, &youtube_vault(&config), &post, &file, &mut progress, stop);
        *busy.lock() = None;
        let done = match res {
            Ok(v) => YoutubeEvent { video: Some(v), ..ev(1.0, false) },
            Err(e) => YoutubeEvent { error: Some(e.to_string()), ..ev(0.0, false) },
        };
        let _ = app.emit("youtube", done);
    });
    Ok(())
}

/// Stops signing in or uploading.
#[tauri::command]
fn youtube_stop(state: State<AppState>) {
    if let Some(stop) = state.youtube.lock().as_ref() {
        stop.store(true, Ordering::Relaxed);
    }
}

/// Opens one of the pages around publishing; no address comes from the UI.
#[tauri::command]
fn youtube_open(page: String, id: Option<String>) -> Result<(), String> {
    match page.as_str() {
        "video" => open_page(&youtube::video_url(&id.unwrap_or_default()).ok_or("not a video")?),
        "studio" => open_page("https://studio.youtube.com/"),
        "terms" => open_page("https://www.youtube.com/t/terms"),
        "google-privacy" => open_page("https://policies.google.com/privacy"),
        "access" => open_page("https://security.google.com/settings/security/permissions"),
        "privacy" => open_page(&youtube_config()?.privacy_url),
        _ => Err("not a page".into()),
    }
}

// ---------------------------------------------------------------- updates

#[derive(Clone, Serialize)]
struct UpdateInfo {
    version: String,
    current: String,
    notes: String,
}

fn updates_on(app: &AppHandle) -> bool {
    finals_core::updates::enabled(app.config().plugins.0.get("updater"))
}

/// Why an update can't be installed now, if it can't.
fn update_blocked_by(app: &AppHandle) -> Option<&'static str> {
    let st = app.state::<AppState>();
    let game_open = finals_core::game::find_process(&st.settings.lock().game_process).is_some();
    let saving = st.exporting.lock().is_some();
    finals_core::updates::blocked(game_open, st.engine.status.lock().as_ref(), saving)
}

fn check_failed(e: tauri_plugin_updater::Error) -> String {
    log::warn!("update check: {e}");
    match e {
        tauri_plugin_updater::Error::ReleaseNotFound => "Couldn't find any version to download.".into(),
        _ => "Couldn't check for updates. Are you online?".into(),
    }
}

/// Asks GitHub for the latest release; tells the window when it's newer.
async fn find_update(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let found = app.updater().map_err(|e| e.to_string())?.check().await.map_err(check_failed)?;
    let info = found.map(|u| UpdateInfo { version: u.version.clone(), current: u.current_version.clone(), notes: u.body.clone().unwrap_or_default() });
    *app.state::<AppState>().update.lock() = info.clone();
    if let Some(i) = &info {
        log::info!("update available: {} -> {}", i.current, i.version);
        let _ = app.emit("update-available", i);
    }
    Ok(info)
}

/// Looks shortly after launch, then every few hours, while the setting is on.
fn watch_for_updates(app: AppHandle) {
    use finals_core::updates::{CHECK_EVERY_S, FIRST_CHECK_AFTER_S};
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(FIRST_CHECK_AFTER_S));
        loop {
            let on = app.state::<AppState>().settings.lock().check_updates;
            if on {
                // A failed check is in the log; the next one is hours away.
                let _ = tauri::async_runtime::block_on(find_update(&app));
            }
            std::thread::sleep(std::time::Duration::from_secs(CHECK_EVERY_S));
        }
    });
}

#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
fn get_update(state: State<AppState>) -> Option<UpdateInfo> {
    state.update.lock().clone()
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    if !updates_on(&app) {
        return Err("This early version doesn't update itself yet.".into());
    }
    find_update(&app).await
}

/// Asked while the update window is open, to say what it's waiting for.
#[tauri::command]
fn update_blocked(app: AppHandle) -> Option<&'static str> {
    update_blocked_by(&app)
}

/// Downloads the new installer (its signature is checked), then closes the
/// app cleanly and runs it; the new version starts when it's done.
#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    if !updates_on(&app) {
        return Err("This version doesn't update itself.".into());
    }
    let st = app.state::<AppState>();
    if st.updating.swap(true, Ordering::SeqCst) {
        return Err("Already updating.".into());
    }
    let stopped = Arc::new(AtomicBool::new(false));
    let res = download_and_install(&app, stopped.clone()).await;
    st.updating.store(false, Ordering::SeqCst);
    if stopped.load(Ordering::SeqCst) {
        // The installer didn't start, but the engine is already stopped: start
        // over, or the next match wouldn't be recorded.
        log::error!("update: {}", res.as_ref().err().map_or("the installer didn't start", |e| e));
        // Safe: only read by the process started here, which waits for this one.
        unsafe { std::env::set_var(RESTARTED, "1") };
        app.restart();
    }
    res
}

/// Only returns if the update wasn't installed: the installer replaces this
/// process. `stopped` is set once the engine has been stopped for it.
async fn download_and_install(app: &AppHandle, stopped: Arc<AtomicBool>) -> Result<(), String> {
    let ready = || update_blocked_by(app).map_or(Ok(()), |why| Err(why.to_string()));
    ready()?;
    let (engine, h) = (app.state::<AppState>().engine.clone(), app.clone());
    let updater = app
        .updater_builder()
        .on_before_exit(move || {
            stopped.store(true, Ordering::SeqCst);
            let _ = std::fs::write(finals_core::updates::marker_path(), b"");
            engine.stop(finals_core::updates::STOP_WITHIN);
            h.cleanup_before_exit();
        })
        .build()
        .map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(check_failed)? else {
        return Err("Already up to date.".to_string());
    };
    let mut got = 0usize;
    let bytes = update
        .download(
            |n, total| {
                got += n;
                if let Some(t) = total.filter(|t| *t > 0) {
                    let _ = app.emit("update-progress", (got as f64 / t as f64).min(1.0));
                }
            },
            || {},
        )
        .await
        .map_err(|e| {
            log::warn!("update download: {e}");
            "The download didn't finish. Nothing was changed; try again.".to_string()
        })?;
    // The game may have been opened during the download.
    ready()?;
    log::info!("installing {}", update.version);
    update.install(bytes).map_err(|e| format!("Couldn't start the installer: {e}"))
}

/// Opens a release's page on GitHub (only ever a version from the update check).
#[tauri::command]
fn open_release_notes(version: String) -> Result<(), String> {
    let url = finals_core::updates::release_url(&version).ok_or("not a version")?;
    std::process::Command::new("explorer").arg(url).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// Set for the new process when the app restarts itself.
const RESTARTED: &str = "VSHUB_CLIPS_RESTARTED";

/// Set to try a build next to the installed app, with APPDATA and
/// WEBVIEW2_USER_DATA_FOLDER pointing to folders of its own. It doesn't record,
/// and leaves what starts with Windows alone.
fn on_trial() -> bool {
    std::env::var_os("VSHUB_CLIPS_TRIAL").is_some()
}

fn single_instance() -> bool {
    if on_trial() {
        return true;
    }
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::w;
    unsafe {
        let Ok(h) = CreateMutexW(None, true, w!("Local\\VshubClipsSingleInstance")) else { return true };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return false;
        }
        // The handle stays open: held for the life of the process.
        true
    }
}

/// The logo for the tray, at the size and in the colour it is shown.
fn tray_logo() -> Option<tauri::image::Image<'static>> {
    use finals_core::icons;
    tauri::image::Image::from_bytes(icons::png(icons::sizes().0, icons::light_taskbar())).map_err(|e| log::warn!("tray icon: {e}")).ok()
}

fn window_logo(w: &tauri::WebviewWindow) {
    if let Ok(h) = w.hwnd() {
        finals_core::icons::set_on_window(h.0, finals_core::icons::light_taskbar());
    }
}

/// Tells the window's page whether it's seen. In the tray or minimized it's
/// asked to draw nothing and to use as little memory as it can; it still hears
/// everything, so it's up to date when it's back.
fn rest_window(w: &tauri::WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows::core::Interface;
    static RESTING: AtomicBool = AtomicBool::new(false);
    let rest = !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false);
    if RESTING.swap(rest, Ordering::Relaxed) == rest {
        return;
    }
    let told = w.with_webview(move |v| unsafe {
        let level = if rest { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
        let c = v.controller();
        let _ = c.SetIsVisible(!rest);
        // Not in older versions of the web view.
        if let Ok(page) = c.CoreWebView2().and_then(|p| p.cast::<ICoreWebView2_19>()) {
            let _ = page.SetMemoryUsageTargetLevel(level);
        }
    });
    if let Err(e) = told {
        log::warn!("the window's memory: {e}");
    }
}

/// Shows the main window, creating it first if the app started in the tray
/// (the web view isn't loaded until someone opens it). Returns true if it
/// already existed.
fn show_main(app: &AppHandle) -> bool {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        rest_window(&w);
        let _ = w.set_focus();
        return true;
    }
    if let Some(cfg) = app.config().app.windows.iter().find(|w| w.label == "main") {
        match tauri::WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
            Ok(w) => {
                window_logo(&w);
                let _ = w.set_focus();
            }
            Err(e) => log::error!("couldn't open the window: {e}"),
        }
    }
    false
}

const SHOW_EVENT: windows::core::PCWSTR = windows::core::w!("Local\\VshubClipsShow");

/// Another launch (Start menu, shortcut) signals the running instance to
/// show its window, whether or not one exists yet.
fn listen_for_show(app: AppHandle) {
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    let Ok(ev) = (unsafe { CreateEventW(None, false, false, SHOW_EVENT) }) else { return };
    let ev = ev.0 as usize;
    std::thread::spawn(move || loop {
        let h = windows::Win32::Foundation::HANDLE(ev as *mut _);
        unsafe { WaitForSingleObject(h, INFINITE) };
        let a = app.clone();
        let _ = app.run_on_main_thread(move || {
            show_main(&a);
        });
    });
}

fn signal_running_instance() {
    use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    unsafe {
        if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, SHOW_EVENT) {
            let _ = SetEvent(h);
        }
    }
}

fn main() {
    finals_core::logging::init(Some(&config_dir().join("logs").join("app.log")));
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
    }));
    // Restarting: the process this replaces may still be closing.
    let mut tries = if std::env::var_os(RESTARTED).is_some() { 50 } else { 0 };
    let mut first = single_instance();
    while !first && tries > 0 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        tries -= 1;
        first = single_instance();
    }
    if !first {
        log::warn!("another instance is already running");
        if !finals_core::autostart::started_in_tray(std::env::args()) {
            signal_running_instance();
        }
        return;
    }
    log::info!("VSHUB Clips {} starting", env!("CARGO_PKG_VERSION"));
    if on_trial() {
        log::info!("a trial: recording is off");
    } else if engine::claim_recording() {
        log::info!("recording is on");
    } else {
        log::info!("Finals Replay is running: it records, this app only shows the games");
    }

    let settings = Settings::load();
    if !Settings::path().exists() {
        let _ = settings.save();
    }
    // Keeps the Run entry pointing at this executable (or removes it).
    if !on_trial() && let Err(e) = finals_core::autostart::apply(engine::records() && settings.start_with_windows) {
        log::warn!("start with Windows: {e}");
    }
    // From the Run entry: stay in the tray (setup still shows on a first run).
    // After an update the new version opens its window, even if the old one
    // was started from the Run entry.
    let after_update = finals_core::updates::take_marker();
    let tray_start = finals_core::autostart::started_in_tray(std::env::args()) && settings.setup_done && !after_update;

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("media", |ctx, req, responder| {
            let root = ctx.app_handle().try_state::<AppState>().map(|s| s.settings.lock().recordings_dir.clone());
            let ours = app_dir(ctx.app_handle()).map(|d| d.join(finals_core::music::FOLDER));
            // Of the old recordings, only the videos themselves.
            let old = ctx.app_handle().try_state::<AppState>().map(|s| s.old.clone());
            std::thread::spawn(move || match root {
                Some(root) => {
                    let asked = std::path::PathBuf::from(percent_decode(req.uri().path().trim_start_matches('/')));
                    let old = old.filter(|o| o.has(&asked)).map(|_| asked);
                    responder.respond(media_response(&std::iter::once(root).chain(ours).chain(old).collect::<Vec<_>>(), &req))
                }
                None => responder.respond(tauri::http::Response::builder().status(503).body(Vec::new()).unwrap()),
            });
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let _ = std::fs::create_dir_all(&settings.recordings_dir);
            taught::open(&settings.recordings_dir);
            finals_core::clips::clear_unfinished(&settings.recordings_dir);
            let _ = app.asset_protocol_scope().allow_directory(&settings.recordings_dir, true);

            let h2 = handle.clone();
            // The last game finished while THE FINALS was open: shown when it closes.
            let last_game: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
            let on_event: Arc<dyn Fn(EngineEvent) + Send + Sync> = Arc::new(move |ev| match ev {
                EngineEvent::Status(s) => {
                    let _ = h2.emit("status", s);
                }
                EngineEvent::SessionSaved(id) => {
                    *last_game.lock() = Some(id.clone());
                    let _ = h2.emit("session-saved", id);
                }
                EngineEvent::GameClosed => {
                    // Popping up while the game is open would steal focus from
                    // it, so the window comes back once THE FINALS closes, on
                    // that session's last game, if it was tucked away.
                    // Never pop up over the game: if it's still (or again)
                    // running, leave the window where it is.
                    if let Some(st) = h2.try_state::<AppState>() {
                        let exe = st.settings.lock().game_process.clone();
                        if finals_core::game::find_process(&exe).is_some() {
                            log::info!("game still running, not showing the window");
                            return;
                        }
                    }
                    let Some(id) = last_game.lock().take() else { return };
                    let away = match h2.get_webview_window("main") {
                        Some(w) => !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false),
                        None => true,
                    };
                    if away {
                        let h3 = h2.clone();
                        let _ = h2.run_on_main_thread(move || {
                            if show_main(&h3) {
                                let _ = h3.emit("open-game", id);
                            } else {
                                // A new window asks for it once loaded.
                                *h3.state::<AppState>().open_game.lock() = Some(id);
                            }
                        });
                    }
                }
                EngineEvent::SessionUpdated(id) => {
                    let _ = h2.emit("session-updated", id);
                }
                EngineEvent::GameDetected => {
                    let _ = h2.emit("game-detected", ());
                }
            });
            let eng = if engine::records() { engine::start(settings.clone(), on_event) } else { engine::idle() };
            // `--overhead-test`: run the overhead test once the game is in its menu.
            if std::env::args().any(|a| a == "--overhead-test") {
                let _ = eng.tx.send(Command::OverheadTest);
            }
            app.manage(AppState { settings: Mutex::new(settings.clone()), engine: eng, open_game: Mutex::new(None), exporting: Arc::new(Mutex::new(None)), stop_export: Default::default(), update: Mutex::new(None), updating: Default::default(), mic_test: Mutex::new(None), check: Mutex::new(None), youtube: Default::default(), old: Default::default(), reading: Default::default() });
            app.state::<AppState>().old.open(&settings.recordings_dir);
            finals_core::share::clear_old(&finals_core::share::folder());
            if engine::records() || on_trial() {
                read_old_recordings(handle.clone());
            }
            if engine::records() {
                clear_old_footage(handle.clone());
            }
            if !on_trial() {
                listen_for_show(handle.clone());
            }
            if updates_on(&handle) {
                watch_for_updates(handle.clone());
            }
            if !tray_start {
                show_main(&handle);
            }

            // Tray
            let lang = app.state::<AppState>().settings.lock().language.clone();
            let (open_lbl, finish_lbl, quit_lbl) = tray_labels(lang.as_deref());
            let open = MenuItem::with_id(app, "open", open_lbl, true, None::<&str>)?;
            let finish = MenuItem::with_id(app, "finish", finish_lbl, true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", quit_lbl, true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &finish, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main").tooltip("VSHUB Clips").menu(&menu).show_menu_on_left_click(false);
            if let Some(icon) = tray_logo() {
                tray = tray.icon(icon);
            }
            tray.on_menu_event(|app, e| match e.id.as_ref() {
                "open" => {
                    show_main(app);
                }
                "finish" => {
                    let st = app.state::<AppState>();
                    let _ = st.engine.tx.send(Command::FinishSession);
                }
                "quit" => {
                    let st = app.state::<AppState>();
                    stop_engine(&st);
                    app.exit(0);
                }
                _ => {}
            })
            .on_tray_icon_event(|tray, e| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    show_main(tray.app_handle());
                }
            })
            .build(app)?;
            finals_core::icons::on_theme_change(move || {
                if let Some(tray) = handle.tray_by_id("main") {
                    let _ = tray.set_icon(tray_logo());
                }
                if let Some(w) = handle.get_webview_window("main") {
                    window_logo(&w);
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Minimizing is a change of size too, and so is coming back.
            if let WindowEvent::Resized(_) = event && let Some(w) = window.get_webview_window(window.label()) {
                rest_window(&w);
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let st = window.state::<AppState>();
                if engine::records() && st.settings.lock().close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                    if let Some(w) = window.get_webview_window(window.label()) {
                        rest_window(&w);
                    }
                } else {
                    stop_engine(&st);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            records,
            recorder_running,
            restart_app,
            take_open_game,
            export_game,
            export_clip,
            render_clip,
            render_reel,
            captions_status,
            get_captions_model,
            stop_captions_model,
            remove_captions_model,
            hear_clip,
            same_voices,
            cancel_export,
            copy_clip,
            copy_card,
            save_card,
            list_music,
            add_music,
            open_music_folder,
            youtube_status,
            youtube_connect,
            youtube_disconnect,
            youtube_publish,
            youtube_stop,
            youtube_open,
            list_clips,
            rename_clip,
            delete_clip,
            get_settings,
            av1_support,
            save_settings,
            keep_match,
            old_footage,
            list_mics,
            mic_test_start,
            mic_test_stop,
            mic_test_volume,
            mic_test_level,
            check_start,
            check_progress,
            check_stop,
            open_windows_settings,
            list_sessions,
            ranked_history,
            leaderboard_points,
            save_leaderboard_point,
            close_window,
            get_session,
            align_session,
            map_art,
            delete_session,
            update_event,
            set_event_who,
            answer_question,
            skip_question,
            ask_skipped,
            undo_answer,
            list_weapons,
            taught_count,
            forget_taught,
            add_event,
            set_ranked_rs,
            finish_session,
            add_live_bookmark,
            start_overhead_test,
            stop_overhead_test,
            last_overhead_report,
            set_session_feeling,
            community_preview,
            export_open_data,
            open_path,
            open_config_dir,
            open_hub,
            open_support,
            reveal_file,
            app_version,
            get_update,
            check_update,
            update_blocked,
            install_update,
            open_release_notes,
            old_recordings,
            old_now,
            add_old_folder,
            remove_old_folder,
            set_old_names,
            set_old_level,
            say_old_name,
            fix_old_elim,
            pause_old,
            place_old_video,
            say_old_match,
            game_lists
        ])
        .run(tauri::generate_context!())
        .expect("error while running VSHUB Clips");
}

fn tray_labels(lang: Option<&str>) -> (&'static str, &'static str, &'static str) {
    let code = lang.unwrap_or("").to_ascii_lowercase();
    if code.starts_with("es") {
        ("Abrir VSHUB Clips", "Finalizar partida actual", "Salir")
    } else if code.starts_with("pt") {
        ("Abrir o VSHUB Clips", "Encerrar partida atual", "Sair")
    } else {
        ("Open VSHUB Clips", "End current game now", "Quit")
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-200", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
    }

    #[test]
    fn decodes_paths_and_serves_only_inside_root() {
        assert_eq!(percent_decode("C%3A%5CUsers%5Cme%20x.mp4"), r"C:\Users\me x.mp4");
        let root = std::env::temp_dir().join("fr_media_test");
        let _ = std::fs::create_dir_all(&root);
        let f = root.join("a.mp4");
        std::fs::write(&f, (0u8..=255).collect::<Vec<_>>()).unwrap();
        let enc = |p: &std::path::Path| p.to_string_lossy().bytes().map(|b| format!("%{b:02X}")).collect::<String>();
        let req = tauri::http::Request::builder().uri(format!("http://media.localhost/{}", enc(&f))).header("Range", "bytes=16-31").body(Vec::new()).unwrap();
        let r = media_response(std::slice::from_ref(&root), &req);
        assert_eq!(r.status(), 206);
        assert_eq!(r.body(), &(16u8..=31).collect::<Vec<_>>());
        assert_eq!(r.headers()["content-range"], "bytes 16-31/256");
        let outside = std::env::temp_dir().join("fr_media_outside.mp4");
        std::fs::write(&outside, b"x").unwrap();
        let req = tauri::http::Request::builder().uri(format!("http://media.localhost/{}", enc(&outside))).body(Vec::new()).unwrap();
        assert_eq!(media_response(std::slice::from_ref(&root), &req).status(), 403);
    }
}
