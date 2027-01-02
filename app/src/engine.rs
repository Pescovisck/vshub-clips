//! Orchestrator: watches for the game, runs capture/audio/OCR, feeds the
//! detector and session manager, saves reports and enforces retention.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use parking_lot::Mutex;
use serde::Serialize;
use windows_capture::capture::CaptureControl;

use crate::audio::{self, AudioPacket};
use crate::capture::{Capture, CaptureEvent, OcrFrame, RecordConfig, Shared};
use crate::clock;
use crate::detector::Detector;
use crate::ears::Ears;
use crate::diagnostics::{self, Diagnostics};
use crate::postmatch::Stills;
use crate::game;
use crate::hud::HudProfile;
use crate::ocr::Ocr;
use crate::session::{Action, EventKind, FinalizeReason, Phase, SessionManager, Stats};
use crate::settings::{Settings, config_dir};
use crate::store::Store;
use crate::types::{Observation, Signal, Source};
use crate::voice::Reaction;

#[derive(Debug, Clone, Serialize, Default)]
pub struct LiveMatch {
    pub label: String,
    pub stats: Stats,
    pub ended: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct LiveSession {
    pub id: String,
    pub started_ms: i64,
    pub mode: Option<String>,
    pub tournament: bool,
    pub matches: Vec<LiveMatch>,
    pub totals: Stats,
    pub recent: Vec<(i64, String, Option<String>)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub game_running: bool,
    pub capturing: bool,
    pub recording: bool,
    pub phase: Phase,
    pub live: Option<LiveSession>,
    pub errors: Vec<String>,
    pub footage_gb: f32,
    pub cap_gb: f32,
    pub frames_encoded: u64,
    pub ocr_ms: f32,
    pub ocr_ok: bool,
    pub player_name_missing: bool,
    pub diagnostics: bool,
    /// The overhead test's progress, from when it's asked for to its end.
    pub overhead_test: Option<String>,
    /// It's measuring now, not paused.
    pub overhead_measuring: bool,
    /// A game is in progress, but its mode isn't recorded (settings).
    pub skipped_mode: Option<String>,
    pub last_frame_age_ms: i64,
    pub profile_warning: Option<String>,
    /// Capture/encode cost of the current (or last) chunk.
    pub perf: Option<crate::capture::PerfSummary>,
    /// Engine chosen in settings ("standard" / "hardware").
    pub engine_setting: crate::settings::CaptureEngine,
    /// True when the Hardware engine is selected but fell back to Standard.
    pub engine_fallback: bool,
    /// Matches that just ended are still being gone over: their reports can
    /// change.
    pub tidying: bool,
}

/// Process checks (one a second) that must miss the game in a row before it
/// counts as closed.
const GAME_GONE_AFTER_CHECKS: u32 = 4;

pub enum Command {
    SettingsChanged(Settings),
    FinishSession,
    Bookmark,
    /// Measure what each part of the app costs the game (~11 minutes).
    /// Only in the game's menus; matches are recorded as usual.
    OverheadTest,
    StopOverheadTest,
    Shutdown,
}

pub enum EngineEvent {
    Status(Status),
    SessionSaved(String),
    /// Post-match work changed a saved report (event times).
    SessionUpdated(String),
    GameDetected,
    /// THE FINALS has exited (its last game is already finalised).
    GameClosed,
}

#[derive(Clone)]
pub struct EngineHandle {
    pub tx: Sender<Command>,
    pub status: Arc<Mutex<Option<Status>>>,
    /// Disconnects when the engine's thread has ended.
    ended: Receiver<()>,
}

impl EngineHandle {
    /// Stops the engine and waits, up to `max`, until it has finished writing.
    pub fn stop(&self, max: Duration) {
        let _ = self.tx.send(Command::Shutdown);
        let _ = self.ended.recv_timeout(max);
    }
}

struct CaptureRun {
    control: Option<CaptureControl<Capture, anyhow::Error>>,
    audio_stop: Arc<AtomicBool>,
    audio_thread: Option<std::thread::JoinHandle<()>>,
}

impl CaptureRun {
    fn stop(mut self) {
        if let Some(c) = self.control.take() {
            let _ = c.stop();
        }
        self.audio_stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.audio_thread.take() {
            let _ = t.join();
        }
    }
}

enum CaptureSlot {
    Idle { retry_at: Instant },
    Active(CaptureRun),
}

enum GameState {
    Absent,
    Running { missing_checks: u32, capture: CaptureSlot },
}

impl GameState {
    fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    fn is_capturing(&self) -> bool {
        matches!(self, Self::Running { capture: CaptureSlot::Active(_), .. })
    }

    fn stop_capture(&mut self, retry_at: Instant) {
        if let Self::Running { capture, .. } = self {
            let old = std::mem::replace(capture, CaptureSlot::Idle { retry_at });
            if let CaptureSlot::Active(r) = old {
                r.stop();
            }
        }
    }

    fn set_retry_at(&mut self, retry_at: Instant) {
        if let Self::Running { capture: CaptureSlot::Idle { retry_at: r }, .. } = self {
            *r = retry_at;
        }
    }

    fn take_for_exit(&mut self) -> Option<CaptureRun> {
        match std::mem::replace(self, Self::Absent) {
            Self::Running { capture: CaptureSlot::Active(r), .. } => Some(r),
            _ => None,
        }
    }
}

enum PostWorker {
    Idle,
    Tidying { stop: Arc<AtomicBool> },
    Rewatching { stop: Arc<AtomicBool> },
}

impl PostWorker {
    fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    fn is_tidying(&self) -> bool {
        matches!(self, Self::Tidying { .. })
    }

    fn update_stop(&self, in_game: bool, game_running: bool) {
        match self {
            Self::Idle => {}
            Self::Tidying { stop, .. } => stop.store(in_game, Ordering::Relaxed),
            Self::Rewatching { stop, .. } => stop.store(in_game || game_running, Ordering::Relaxed),
        }
    }
}

/// Guarantees the engine's `post_worker` returns to `Idle` even if the worker
/// thread panics before sending its outcome.
struct PostFinishGuard(Option<(String, Sender<(String, PostOutcome)>)>);

impl PostFinishGuard {
    fn finish(mut self, out: PostOutcome) {
        if let Some((id, tx)) = self.0.take() {
            let _ = tx.send((id, out));
        }
    }
}

impl Drop for PostFinishGuard {
    fn drop(&mut self) {
        if let Some((id, tx)) = self.0.take() {
            let _ = tx.send((id, PostOutcome::Unchanged));
        }
    }
}

static RECORDS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Whether this run of the app records games. Finals Replay writes to the same
/// folder, and two apps recording there would record twice and mistake each
/// other's game in progress for a crash, so only one of them does. Settled
/// once at startup (see `claim_recording`); false until then.
pub fn records() -> bool {
    RECORDS.get().copied().unwrap_or(false)
}

/// Become the recorder, unless Finals Replay is already running. Takes the
/// lock Finals Replay uses to run only once, for as long as this app runs, so
/// it can't start recording next to us either.
pub fn claim_recording() -> bool {
    *RECORDS.get_or_init(|| claim(windows::core::w!("Local\\FinalsReplaySingleInstance")))
}

fn claim(name: windows::core::PCWSTR) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    unsafe {
        let Ok(h) = CreateMutexW(None, true, name) else { return false };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return false;
        }
        // The handle stays open: held for the life of the process.
        true
    }
}

/// An engine that takes commands and does nothing with them.
pub fn idle() -> EngineHandle {
    let (tx, rx) = unbounded::<Command>();
    let (running, ended) = bounded::<()>(0);
    std::thread::Builder::new()
        .name("engine-idle".into())
        .spawn(move || {
            let _running = running;
            while !matches!(rx.recv(), Ok(Command::Shutdown) | Err(_)) {}
        })
        .expect("spawn engine");
    EngineHandle { tx, status: Arc::new(Mutex::new(None)), ended }
}

pub fn start(settings: Settings, on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>) -> EngineHandle {
    let (tx, rx) = unbounded::<Command>();
    let (running, ended) = bounded::<()>(0);
    let status = Arc::new(Mutex::new(None));
    let st2 = status.clone();
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || {
            let _running = running;
            let mut e = Engine::new(settings, on_event, st2);
            e.run(rx);
        })
        .expect("spawn engine");
    EngineHandle { tx, status, ended }
}

struct Engine {
    /// A running overhead test.
    overhead: Option<crate::overhead::OverheadTest>,
    /// Asked for; starts once the game is captured.
    /// Where the stage timeline goes, and the last stage written to it.
    overhead_log: Option<std::path::PathBuf>,
    overhead_last: u8,
    settings: Settings,
    on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
    status_out: Arc<Mutex<Option<Status>>>,
    store: Store,
    detector: Detector,
    manager: SessionManager,
    shared: Arc<Shared>,
    cap_events: Receiver<CaptureEvent>,
    audio_tx: Sender<AudioPacket>,
    /// The microphone the audio thread mixes in (see `Settings::mic_choice`).
    mic: audio::MicChoice,
    /// Listens to it for laughter and shouting, while a game is recorded.
    ears: Ears,
    reactions: Receiver<Reaction>,
    obs_rx: Receiver<(Observation, f32)>,
    boost_until: Arc<AtomicI64>,
    /// Loading screens of the maps in the game being played.
    stills: Arc<Mutex<Stills>>,
    diag: Arc<Mutex<Option<Diagnostics>>>,
    diag_enabled: Arc<AtomicBool>,
    ocr_ok: Arc<AtomicBool>,
    game: GameState,
    last_game_check: Instant,
    recent_saved: VecDeque<(String, i64)>,
    errors: VecDeque<String>,
    ocr_ms: f32,
    last_autosave: Instant,
    last_status: Instant,
    profile_warning: Option<String>,
    frames_total: Arc<AtomicU64>,
    /// Reports waiting for post-match work, done one at a time while no game
    /// is in progress.
    post_queue: VecDeque<String>,
    /// Older reports to fill in from their footage, once the others are done
    /// and while THE FINALS is closed.
    rewatch_queue: VecDeque<String>,
    /// Explicit state of the background post-match / rewatch worker.
    post_worker: PostWorker,
    post_rx: Receiver<(String, PostOutcome)>,
    post_tx: Sender<(String, PostOutcome)>,
    last_post_check: Instant,
    post_attempts: std::collections::HashMap<String, u32>,
    /// Finished chunks the index couldn't take yet (file held by another
    /// program): retried until they're in, so no footage is left out.
    pending_chunks: Vec<crate::session::ChunkRef>,
    /// Reports that couldn't be saved yet, retried the same way.
    pending_saves: Vec<crate::session::Session>,
    last_retry: Instant,
}

enum PostOutcome {
    Updated,
    Unchanged,
    /// Interrupted (a game started) or footage not ready: try again later.
    Retry,
    /// The game started while a report was being filled in: once it closes.
    Later,
}

impl Engine {
    fn new(settings: Settings, on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>, status_out: Arc<Mutex<Option<Status>>>) -> Self {
        let store = Store::new(&settings.recordings_dir).unwrap_or_else(|e| {
            log::error!("recordings dir unusable ({e:#}); falling back to config dir");
            Store::new(&config_dir().join("recordings")).expect("fallback store")
        });
        let (profile, profile_warning) = HudProfile::load_or_default(&config_dir());
        let detector = Detector::new(profile.clone(), &settings.player_name);
        let manager = SessionManager::new(&settings.player_name);

        let (ocr_tx, ocr_rx) = bounded::<OcrFrame>(1);
        let (audio_tx, audio_rx) = bounded::<AudioPacket>(2_000);
        let (ev_tx, ev_rx) = unbounded::<CaptureEvent>();
        let shared = Arc::new(Shared::new(
            RecordConfig {
                preset: settings.quality.preset(),
                audio: settings.record_audio,
                chunk_seconds: settings.chunk_seconds,
                chunks_dir: store.chunks_dir(),
                engine: settings.capture_engine,
                av1: settings.av1,
            },
            ocr_tx,
            audio_rx,
            ev_tx,
        ));

        let (obs_tx, obs_rx) = unbounded::<(Observation, f32)>();
        let boost_until = Arc::new(AtomicI64::new(0));
        let diag_enabled = Arc::new(AtomicBool::new(settings.diagnostics));
        let diag = Arc::new(Mutex::new(None::<Diagnostics>));
        let stills = Arc::new(Mutex::new(Stills::default()));
        let ocr_ok = Arc::new(AtomicBool::new(true));
        let (post_tx, post_rx) = unbounded::<(String, PostOutcome)>();
        spawn_ocr_thread(profile, ocr_rx, obs_tx, boost_until.clone(), diag.clone(), diag_enabled.clone(), shared.clone(), ocr_ok.clone(), stills.clone());

        let mic = Arc::new(Mutex::new(settings.mic_choice()));
        let (ears, reactions) = Ears::open();
        let mut e = Self {
            settings,
            on_event,
            status_out,
            store,
            detector,
            manager,
            shared,
            cap_events: ev_rx,
            audio_tx,
            mic,
            ears,
            reactions,
            obs_rx,
            boost_until,
            diag,
            stills,
            diag_enabled,
            ocr_ok,
            game: GameState::Absent,
            last_game_check: Instant::now() - Duration::from_secs(10),
            recent_saved: VecDeque::new(),
            errors: VecDeque::new(),
            ocr_ms: 0.0,
            overhead: None,
            overhead_log: None,
            overhead_last: 0,
            last_autosave: Instant::now(),
            last_status: Instant::now() - Duration::from_secs(10),
            profile_warning,
            frames_total: Arc::new(AtomicU64::new(0)),
            post_queue: VecDeque::new(),
            rewatch_queue: VecDeque::new(),
            post_worker: PostWorker::Idle,
            post_rx,
            post_tx,
            last_post_check: Instant::now(),
            post_attempts: Default::default(),
            pending_chunks: Vec::new(),
            pending_saves: Vec::new(),
            last_retry: Instant::now(),
        };
        // Older reports that never had it (newest first).
        let mut pending: Vec<_> = e.store.list_sessions().into_iter().filter(crate::postmatch::pending).map(|s| (s.started_ms, s.id)).collect();
        pending.sort();
        e.post_queue.extend(pending.into_iter().rev().map(|(_, id)| id));
        e.recover_interrupted_sessions();
        // Footage left out of the index (and so out of its report) by a
        // failed index write: put it back and attach it.
        match e.store.reindex_strays() {
            Ok(found) if !found.is_empty() => {
                for id in e.store.heal_attachments() {
                    log::info!("report {id}: missing footage attached");
                }
            }
            Ok(_) => {}
            Err(err) => log::warn!("re-indexing chunks: {err:#}"),
        }
        // Rebuild reports saved by older logic, fold results-screen echoes.
        for id in e.store.upgrade_sessions() {
            log::info!("report {id} rebuilt with the current logic");
        }
        // What older versions didn't read, where the footage is still there.
        e.rewatch_queue.extend(e.store.list_sessions().into_iter().filter(|s| crate::rewatch::pending(&e.store, s)).map(|s| s.id));
        // Re-check ranked games with the current cross-checks.
        for id in e.store.heal_ranked() {
            log::info!("ranked: healed RS for {id}");
        }
        e
    }

    fn err(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        log::warn!("{m}");
        let stamp = chrono::Local::now().format("%H:%M:%S");
        self.errors.push_front(format!("{stamp}  {m}"));
        self.errors.truncate(8);
    }

    fn recover_interrupted_sessions(&mut self) {
        for mut s in self.store.list_sessions() {
            if s.ended_ms.is_none() {
                let last = s
                    .matches
                    .iter()
                    .flat_map(|m| m.ended_ms.into_iter().chain(m.events.iter().map(|e| e.t_ms)).chain(std::iter::once(m.started_ms)))
                    .max()
                    .unwrap_or(s.started_ms);
                for m in &mut s.matches {
                    if m.ended_ms.is_none() {
                        m.ended_ms = Some(last.max(m.started_ms));
                    }
                }
                s.ended_ms = Some(last);
                s.notes.push("Recovered after the app closed unexpectedly.".into());
                s.recompute();
                self.store.attach_chunks(&mut s);
                let _ = self.store.save_session(&s);
            }
        }
    }

    fn run(&mut self, rx: Receiver<Command>) {
        loop {
            // Commands
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    Command::SettingsChanged(s) => self.apply_settings(s),
                    Command::FinishSession => self.finalize(FinalizeReason::UserRequested),
                    Command::Bookmark => self.bookmark(),
                    Command::OverheadTest => {
                        if self.overhead.is_none() {
                            self.overhead = Some(crate::overhead::OverheadTest::new());
                            let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
                            self.overhead_log = Some(self.store.root.join(format!("overhead_stages_{stamp}.csv")));
                            self.overhead_last = 0;
                            log::info!("overhead test requested; it runs in the game's menus");
                        }
                    }
                    Command::StopOverheadTest => {
                        if self.overhead.is_some() {
                            self.end_overhead();
                            log::info!("overhead test stopped");
                        }
                    }
                    Command::Shutdown => {
                        self.finalize(FinalizeReason::GameClosed);
                        if let Some(r) = self.game.take_for_exit() {
                            r.stop();
                        }
                        self.wait_for_chunks(Duration::from_secs(5));
                        self.retry_pending();
                        if let Some(d) = self.diag.lock().as_mut() {
                            d.flush();
                        }
                        return;
                    }
                }
            }

            if self.last_game_check.elapsed() >= Duration::from_secs(1) {
                self.last_game_check = Instant::now();
                self.watch_game();
            }

            self.drain_capture_events();
            self.drain_observations();

            let now = clock::now_ms();
            for a in self.manager.tick(now) {
                self.handle_action(a);
            }
            let want = self.game.is_running() && self.manager.want_recording(now) && self.skipped_mode().is_none();
            self.shared.want_record.store(want, Ordering::Relaxed);
            let hears = want && self.manager.session.is_some();
            self.ears.listen(hears && self.settings.listens());
            let keep = |on: bool| (hears && on).then(|| self.store.root.clone());
            self.ears.keep(crate::ears::Keep { own: keep(self.settings.keeps_voice()), friends: keep(self.settings.keeps_friends()) });
            self.take_reactions();
            self.overhead_tick(now);

            if self.last_retry.elapsed() >= Duration::from_secs(5) && (!self.pending_chunks.is_empty() || !self.pending_saves.is_empty()) {
                self.last_retry = Instant::now();
                self.retry_pending();
            }
            if self.last_autosave.elapsed() >= Duration::from_secs(20) {
                self.last_autosave = Instant::now();
                self.store.mark_coverage(now);
                self.autosave();
            }
            if self.last_status.elapsed() >= Duration::from_millis(1000) {
                self.last_status = Instant::now();
                self.publish_status();
            }
            self.post_match_work();
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn apply_settings(&mut self, s: Settings) {
        {
            let mut c = self.shared.config.lock();
            c.preset = s.quality.preset();
            c.audio = s.record_audio;
            *self.mic.lock() = s.mic_choice();
            c.chunk_seconds = s.chunk_seconds;
            if c.engine != s.capture_engine {
                // A fresh choice gets a fresh chance after an earlier fallback.
                self.shared.hw_probe.reset();
                crate::capture::forget_hw_bad();
            }
            c.engine = s.capture_engine;
            if c.av1 != s.av1 {
                self.shared.av1_probe.reset();
                crate::capture::forget_av1_bad();
            }
            c.av1 = s.av1;
        }
        if s.recordings_dir != self.settings.recordings_dir {
            if self.manager.session.is_none() && !self.shared.recording.load(Ordering::Relaxed) {
                match Store::new(&s.recordings_dir) {
                    Ok(st) => {
                        self.shared.config.lock().chunks_dir = st.chunks_dir();
                        self.store = st;
                    }
                    Err(e) => self.err(format!("Can't use recordings folder: {e:#}")),
                }
            } else {
                self.err("The recordings folder change applies after the current game.");
            }
        }
        self.detector.set_player_name(&s.player_name);
        self.manager.set_player(&s.player_name);
        self.diag_enabled.store(s.diagnostics, Ordering::Relaxed);
        if s.player_name != self.settings.player_name {
            if let Some(sess) = self.manager.session.as_mut() {
                sess.player_name = s.player_name.clone();
            }
        }
        // Reload the HUD profile too, so edits to hud_profile.json apply live.
        let (profile, warn) = HudProfile::load_or_default(&config_dir());
        self.profile_warning = warn;
        self.detector = Detector::new(profile, &s.player_name);
        self.settings = s;
        self.enforce_retention();
        self.publish_status();
    }

    // -------------------------------------------------------------- game

    fn watch_game(&mut self) {
        let pid = game::find_process(&self.settings.game_process);
        match pid {
            Some(_pid) => {
                match &mut self.game {
                    GameState::Absent => {
                        self.game = GameState::Running { missing_checks: 0, capture: CaptureSlot::Idle { retry_at: Instant::now() } };
                        (self.on_event)(EngineEvent::GameDetected);
                        self.diag_new_folder();
                    }
                    GameState::Running { missing_checks, .. } => {
                        if *missing_checks > 0 {
                            log::info!("game process found again after {missing_checks} missed check(s)");
                            *missing_checks = 0;
                        }
                    }
                }
                let dead = matches!(
                    &self.game,
                    GameState::Running { capture: CaptureSlot::Active(r), .. }
                        if r.control.as_ref().map(|c| c.is_finished()).unwrap_or(false)
                );
                if dead {
                    self.game.stop_capture(Instant::now() + Duration::from_secs(3));
                }
                let ready_to_start = matches!(
                    &self.game,
                    GameState::Running { capture: CaptureSlot::Idle { retry_at }, .. } if Instant::now() >= *retry_at
                );
                if ready_to_start {
                    if let Some((_, hwnd)) = game::find_game_window(&self.settings.game_process) {
                        match self.start_capture(hwnd) {
                            Ok(r) => {
                                if let GameState::Running { capture, .. } = &mut self.game {
                                    *capture = CaptureSlot::Active(r);
                                }
                            }
                            Err(e) => {
                                self.err(format!("Capture failed to start: {e:#}"));
                                self.game.set_retry_at(Instant::now() + Duration::from_secs(5));
                            }
                        }
                    }
                }
            }
            None => {
                let closed = match &mut self.game {
                    GameState::Absent => false,
                    GameState::Running { missing_checks, .. } => {
                        // One empty process list isn't proof the game closed: a
                        // snapshot can fail or come back short. Ending the game on
                        // it would split the report and pop the window up over
                        // the game, so wait for a few misses in a row.
                        *missing_checks += 1;
                        *missing_checks >= GAME_GONE_AFTER_CHECKS
                    }
                };
                if closed {
                    log::info!("game closed");
                    self.shared.want_record.store(false, Ordering::Relaxed);
                    if let Some(r) = self.game.take_for_exit() {
                        r.stop();
                    }
                    self.finalize(FinalizeReason::GameClosed);
                    self.manager.reset_for_game_exit();
                    if let Some(d) = self.diag.lock().as_mut() {
                        d.flush();
                    }
                    (self.on_event)(EngineEvent::GameClosed);
                }
            }
        }
    }

    fn start_capture(&mut self, hwnd: windows::Win32::Foundation::HWND) -> anyhow::Result<CaptureRun> {
        let control = crate::capture::start(hwnd, self.shared.clone())?;
        let audio_stop = Arc::new(AtomicBool::new(false));
        let audio_thread = Some(audio::spawn(self.audio_tx.clone(), audio_stop.clone(), self.mic.clone(), Some(self.ears.clone())));
        log::info!("capture started");
        Ok(CaptureRun { control: Some(control), audio_stop, audio_thread })
    }

    fn drain_capture_events(&mut self) {
        while let Ok(ev) = self.cap_events.try_recv() {
            match ev {
                CaptureEvent::ChunkStarted { .. } => {}
                CaptureEvent::ChunkFinished(c) => {
                    if let Err(e) = self.store.add_chunk(c.clone()) {
                        self.err(format!("chunk index (will retry): {e:#}"));
                        self.pending_chunks.push(c);
                    }
                    self.attach_recent_chunks();
                    self.prune_buffer();
                }
                CaptureEvent::Error(m) => self.err(m),
                CaptureEvent::Closed => {
                    self.game.set_retry_at(Instant::now() + Duration::from_secs(2));
                }
            }
        }
    }

    fn wait_for_chunks(&mut self, max: Duration) {
        let until = Instant::now() + max;
        while Instant::now() < until {
            self.drain_capture_events();
            if !self.shared.recording.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                self.drain_capture_events();
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    // ------------------------------------------------------- detection

    fn drain_observations(&mut self) {
        let mut sigs = Vec::new();
        while let Ok((obs, ms)) = self.obs_rx.try_recv() {
            if obs.region == "perf" {
                if let (Some(t), Some(r)) = (self.overhead.as_mut(), crate::overhead::parse_overlay(&obs.lines)) {
                    t.add(clock::now_ms(), r);
                }
                continue;
            }
            self.ocr_ms = self.ocr_ms * 0.95 + ms * 0.05;
            if self.diag_enabled.load(Ordering::Relaxed) {
                if let Some(d) = self.diag.lock().as_mut() {
                    d.log_observation(&obs);
                }
            }
            sigs.extend(self.detector.feed(&obs));
            if self.detector.scoreboard_active(obs.t_ms) {
                self.boost_until.store(obs.t_ms + 2_000, Ordering::Relaxed);
            }
        }
        for s in sigs {
            self.apply_signal(s);
        }
    }

    fn apply_signal(&mut self, s: Signal) {
        if self.diag_enabled.load(Ordering::Relaxed) {
            if let Some(d) = self.diag.lock().as_mut() {
                d.log_signal(&s);
            }
        }
        if matches!(s, Signal::Scoreboard { .. } | Signal::MatchEnd { .. } | Signal::RoundBanner { .. } | Signal::Placement { .. } | Signal::RankedTable { .. } | Signal::PlayerRs { .. } | Signal::MenuRs { .. }) {
            log::info!("signal: {s:?}");
        }
        // The menu's rank score is kept outside any session: it tells the
        // previous ranked game's RS afterwards. Heal right away.
        if let Signal::MenuRs { t, within } = &s {
            self.store.add_menu_rs(*t, *within);
            for id in self.store.heal_ranked() {
                log::info!("ranked: healed RS for {id}");
            }
        }
        // Post-match screens opened after the report was saved: they still
        // belong to that game while no other has started.
        if matches!(s, Signal::FinalStats { .. } | Signal::FinalBoard { .. } | Signal::RsUpdate { .. }) && self.manager.session.is_none() {
            if let Some(mut last) = self.store.list_sessions().into_iter().max_by_key(|x| x.started_ms) {
                let recent = last.ended_ms.is_some_and(|e| s.t() >= e && s.t() - e < LATE_FINAL_MS);
                let applied = match s {
                    Signal::RsUpdate { .. } => crate::session::apply_rs_update(&mut last, &s),
                    _ => crate::session::apply_final(&mut last, &s),
                };
                if recent && applied && self.store.save_session(&last).is_ok() {
                    log::info!("post-match screen added to {}", last.id);
                    (self.on_event)(EngineEvent::SessionSaved(last.id.clone()));
                }
            }
            return;
        }
        let actions = self.manager.on_signal(&s);
        for a in actions {
            self.handle_action(a);
        }
    }

    fn handle_action(&mut self, a: Action) {
        match a {
            Action::SessionStarted => {
                log::info!("session started");
            }
            Action::MatchStarted(i) => {
                log::info!("match {i} started");
                self.detector.reset_match();
            }
            Action::MatchEnded(i) => {
                log::info!("match {i} ended");
                self.autosave();
            }
            Action::FinalizeRequested(r) => self.finalize(r),
        }
    }

    fn bookmark(&mut self) {
        let now = clock::now_ms();
        if let Some(s) = self.manager.session.as_mut() {
            if let Some(i) = s.matches.iter().rposition(|m| m.started_ms <= now) {
                let id = s.next_event_id;
                s.next_event_id += 1;
                s.matches[i].events.push(crate::session::Event {
                    id,
                    t_ms: now,
                    kind: EventKind::Bookmark,
                    detail: Some("Manual bookmark".into()),
                    raw_detail: None,
                    team: None,
                    weapon: None,
                    source: Source::Manual,
                    confidence: 1.0,
                    status: crate::session::EventStatus::Confirmed,
                    range_start_ms: None,
                    user_locked: true,
                    user_who: None,
                });
            }
        }
    }

    /// Adds what the microphone gave away to the game it happened in.
    fn take_reactions(&mut self) {
        while let Ok(r) = self.reactions.try_recv() {
            let Some(s) = self.manager.session.as_mut().filter(|s| r.end_ms >= s.started_ms) else { continue };
            log::info!("reaction: {:?} for {:.1} s ({:.2})", r.kind, (r.end_ms - r.start_ms) as f32 / 1000.0, r.strength);
            s.reactions.push(r);
        }
    }

    // -------------------------------------------------------- sessions

    fn finalize(&mut self, reason: FinalizeReason) {
        if self.manager.session.is_none() {
            return;
        }
        for s in self.detector.flush(i64::MAX) {
            if self.diag_enabled.load(Ordering::Relaxed) {
                if let Some(d) = self.diag.lock().as_mut() {
                    d.log_signal(&s);
                }
            }
            let _ = self.manager.on_signal(&s);
        }
        self.ears.finish();
        self.take_reactions();
        let now = clock::now_ms();
        let Some(mut s) = self.manager.finalize(now, reason.clone()) else { return };
        self.detector.reset_match();
        if !self.settings.wants_mode(s.mode.as_deref(), s.private) {
            // A mode left out in settings: no report, and its footage goes
            // with the rolling buffer.
            log::info!("session {} not kept: {:?} isn't recorded", s.id, s.mode);
            let _ = self.store.delete_session_file(&s.id);
            self.stills.lock().forget(&s);
            self.shared.cut_request.store(true, Ordering::Relaxed);
            self.publish_status();
            return;
        }
        log::info!("session {} finalised ({reason:?}): {} matches", s.id, s.matches.len());
        // Close the running chunk so the end of the game is on disk promptly.
        self.shared.cut_request.store(true, Ordering::Relaxed);
        self.store.attach_chunks(&mut s);
        if let Err(e) = self.store.save_session(&s) {
            self.err(format!("saving report (will retry): {e:#}"));
            self.pending_saves.retain(|x| x.id != s.id);
            self.pending_saves.push(s.clone());
        }
        self.stills.lock().save(&self.store, &s);
        self.recent_saved.push_back((s.id.clone(), now));
        self.post_queue.retain(|x| *x != s.id);
        self.post_queue.push_front(s.id.clone());
        while self.recent_saved.len() > 4 {
            self.recent_saved.pop_front();
        }
        (self.on_event)(EngineEvent::SessionSaved(s.id.clone()));
        for id in self.store.upgrade_sessions() {
            (self.on_event)(EngineEvent::SessionSaved(id));
        }
        if crate::ranked::is_ranked(&s) {
            self.store.mark_coverage(now);
            for id in self.store.heal_ranked() {
                log::info!("ranked: healed RS for {id}");
            }
        }
        self.enforce_retention();
        self.publish_status();
    }

    /// Post-match work (deaths lined up with the footage, map art): one report
    /// at a time on a low-priority thread, only while no game is in progress;
    /// a game starting stops it, and it's picked up again afterwards.
    fn post_match_work(&mut self) {
        while let Ok((id, out)) = self.post_rx.try_recv() {
            self.post_worker = PostWorker::Idle;
            match out {
                PostOutcome::Updated => (self.on_event)(EngineEvent::SessionUpdated(id)),
                PostOutcome::Unchanged => {}
                PostOutcome::Later => self.rewatch_queue.push_front(id),
                PostOutcome::Retry => {
                    let n = self.post_attempts.entry(id.clone()).or_insert(0);
                    *n += 1;
                    if *n < 300 && !self.post_queue.contains(&id) {
                        self.post_queue.push_back(id);
                    }
                }
            }
        }
        let in_game = self.manager.session.is_some();
        let game_running = self.game.is_running();
        self.post_worker.update_stop(in_game, game_running);
        if in_game || !self.post_worker.is_idle() || self.last_post_check.elapsed() < Duration::from_secs(5) {
            return;
        }
        self.last_post_check = Instant::now();
        // Not before the game's last chunk is attached and written.
        self.attach_recent_chunks();
        let waiting = self.post_queue.pop_front();
        let (id, rewatching) = match waiting {
            Some(id) => (id, false),
            None if !game_running => match self.rewatch_queue.pop_front() {
                Some(id) => (id, true),
                None => return,
            },
            None => return,
        };
        let root = self.store.root.clone();
        let stop = Arc::new(AtomicBool::new(false));
        self.post_worker = if rewatching {
            PostWorker::Rewatching { stop: stop.clone() }
        } else {
            PostWorker::Tidying { stop: stop.clone() }
        };
        let tx = self.post_tx.clone();
        let spawned = std::thread::Builder::new().name("post-match".into()).spawn(move || {
            let guard = PostFinishGuard(Some((id.clone(), tx)));
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            if rewatching {
                let out = match Store::new(&root).map_err(anyhow::Error::from).and_then(|st| crate::rewatch::run(&st, &id, &|| stop.load(Ordering::Relaxed))) {
                    Ok(Some(_)) => PostOutcome::Updated,
                    Ok(None) => PostOutcome::Unchanged,
                    // The game started: again later. Any other error would come back.
                    Err(_) if stop.load(Ordering::Relaxed) => PostOutcome::Later,
                    Err(e) => {
                        log::warn!("rewatch {id}: {e:#}");
                        PostOutcome::Unchanged
                    }
                };
                guard.finish(out);
                return;
            }
            let out = match Store::new(&root).map_err(anyhow::Error::from).and_then(|st| {
                let s = st.load_session(&id)?;
                let ready = crate::postmatch::pending(&s);
                let r = crate::postmatch::run(&st, &id, &|| stop.load(Ordering::Relaxed))?;
                let still = st.load_session(&id).map(|s| crate::postmatch::pending(&s)).unwrap_or(false);
                Ok((ready, r.is_some(), still))
            }) {
                Ok((_, true, _)) => PostOutcome::Updated,
                // Footage not on disk yet (recent game): later.
                Ok((true, false, true)) => PostOutcome::Retry,
                Ok(_) => PostOutcome::Unchanged,
                Err(e) => {
                    log::info!("post-match {id}: {e:#}");
                    PostOutcome::Retry
                }
            };
            guard.finish(out);
        });
        if spawned.is_err() {
            self.post_worker = PostWorker::Idle;
        }
    }

    /// Retry index entries and reports whose write failed earlier.
    fn retry_pending(&mut self) {
        let mut added = false;
        for c in std::mem::take(&mut self.pending_chunks) {
            match self.store.add_chunk(c.clone()) {
                Ok(()) => {
                    log::info!("chunk {} added to the index on retry", c.file);
                    added = true;
                }
                Err(_) => self.pending_chunks.push(c),
            }
        }
        for mut s in std::mem::take(&mut self.pending_saves) {
            self.store.attach_chunks(&mut s);
            match self.store.save_session(&s) {
                Ok(()) => {
                    log::info!("report {} saved on retry", s.id);
                    (self.on_event)(EngineEvent::SessionSaved(s.id.clone()));
                }
                Err(_) => self.pending_saves.push(s),
            }
        }
        if added {
            for id in self.store.heal_attachments() {
                (self.on_event)(EngineEvent::SessionUpdated(id));
            }
        }
    }

    /// Attach newly finished chunks to sessions that just ended.
    fn attach_recent_chunks(&mut self) {
        let now = clock::now_ms();
        self.recent_saved.retain(|(_, t)| now - t < 10 * 60_000);
        let ids: Vec<String> = self.recent_saved.iter().map(|(id, _)| id.clone()).collect();
        for id in ids {
            if let Ok(mut s) = self.store.load_session(&id) {
                if self.store.attach_chunks(&mut s) {
                    let _ = self.store.save_session(&s);
                }
            }
        }
    }

    fn autosave(&mut self) {
        if let Some(id) = self.skipped_mode().and_then(|_| self.manager.session.as_ref().map(|s| s.id.clone())) {
            let _ = self.store.delete_session_file(&id);
            return;
        }
        if let Some(s) = self.manager.session.as_mut() {
            let mut copy = s.clone();
            copy.recompute();
            self.store.attach_chunks(&mut copy);
            let _ = self.store.save_session(&copy);
        }
    }

    /// The game in progress is of a mode left out in settings.
    fn skipped_mode(&self) -> Option<String> {
        let s = self.manager.session.as_ref()?;
        let mode = if s.private { crate::session::PRIVATE_MATCH.to_string() } else { s.mode.clone()? };
        (!self.settings.wants_mode(s.mode.as_deref(), s.private)).then_some(mode)
    }

    /// Footage outside any game is only kept as a short rolling buffer.
    fn prune_buffer(&mut self) {
        let now = clock::now_ms();
        let protect = self.manager.session.as_ref().map(|s| s.footage_window());
        if let Err(e) = self.store.prune_unreferenced(now, protect, 4 * 60_000) {
            self.err(format!("prune: {e:#}"));
        }
    }

    fn enforce_retention(&mut self) {
        let cap = (self.settings.storage_cap_gb as f64 * 1e9) as u64;
        let live = self.manager.session.as_ref().map(|s| s.id.clone());
        match self.store.enforce_cap(cap, live.as_deref()) {
            Ok(d) if !d.is_empty() => log::info!("retention: removed footage of {} old games", d.len()),
            Ok(_) => {}
            Err(e) => self.err(format!("retention: {e:#}")),
        }
        diagnostics::prune(&self.store.diagnostics_dir(), (self.settings.diagnostics_cap_gb as f64 * 1e9) as u64);
    }

    fn diag_new_folder(&mut self) {
        *self.diag.lock() = Some(Diagnostics::new(&self.store.diagnostics_dir()));
    }

    // ----------------------------------------------------------- status

    /// Drive a running overhead test: switch the app's parts per stage while
    /// the game is in its menus, everything back on the moment it isn't, and
    /// at the end write the report.
    fn overhead_tick(&mut self, now: i64) {
        use crate::overhead::Now;
        let in_menu = self.game.is_capturing() && self.manager.idle_in_menu(now);
        let Some(t) = self.overhead.as_mut() else { return };
        let state = t.tick(now, in_menu);
        // Stage timeline for fpsmon: "epoch_ms,label", then "end".
        let (code, label) = match state {
            Now::Measuring(s) => (s as u8, s.label()),
            Now::Paused => (0, "paused"),
            Now::Done => (255, "end"),
        };
        if code != self.overhead_last {
            self.overhead_last = code;
            log::info!("overhead test: {label}");
            if let Some(p) = &self.overhead_log {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                    let _ = writeln!(f, "{now},{label}");
                }
            }
        }
        match state {
            Now::Measuring(stage) => {
                self.shared.test_stage.store(stage as u8, Ordering::Relaxed);
                self.diag_enabled.store(stage.diagnostics(), Ordering::Relaxed);
                // Only ever more recording than usual, never less.
                self.shared.want_record.fetch_or(stage.records(), Ordering::Relaxed);
            }
            Now::Paused => {
                self.shared.test_stage.store(0, Ordering::Relaxed);
                self.diag_enabled.store(self.settings.diagnostics, Ordering::Relaxed);
            }
            Now::Done => {
                let ctx = crate::overhead::ReportContext {
                    version: env!("CARGO_PKG_VERSION").into(),
                    quality: format!("{:?}", self.settings.quality),
                    codec: if self.settings.av1 { "AV1" } else { "H.264" }.into(),
                    engine: format!("{:?}", self.settings.capture_engine),
                    audio: self.settings.record_audio,
                    mic: self.settings.record_mic,
                    voice_highlights: self.settings.listens(),
                    discord_captions: self.settings.keeps_friends(),
                };
                let report = t.report_with(Some(&ctx));
                self.end_overhead();
                let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
                let path = self.store.root.join(format!("overhead_test_{stamp}.txt"));
                match std::fs::write(&path, &report) {
                    Ok(()) => log::info!("overhead test finished: {}\n{report}", path.display()),
                    Err(e) => self.err(format!("saving overhead test: {e}")),
                }
            }
        }
    }

    /// Back to recording and reading as usual.
    fn end_overhead(&mut self) {
        self.overhead = None;
        self.shared.test_stage.store(0, Ordering::Relaxed);
        self.diag_enabled.store(self.settings.diagnostics, Ordering::Relaxed);
        // The stage timeline ends here too when the test is cut short.
        if self.overhead_last != 255 {
            self.overhead_last = 255;
            if let Some(p) = &self.overhead_log {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(p) {
                    let _ = writeln!(f, "{},end", clock::now_ms());
                }
            }
        }
    }

    fn publish_status(&mut self) {
        let now = clock::now_ms();
        let live = self.manager.session.as_ref().map(|s| {
            let mut c = s.clone();
            c.recompute();
            let mut recent: Vec<(i64, String, Option<String>)> = c
                .matches
                .iter()
                .flat_map(|m| m.events.iter())
                .filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Death | EventKind::Bookmark))
                .map(|e| (e.t_ms, format!("{:?}", e.kind).to_lowercase(), e.detail.clone()))
                .collect();
            recent.sort_by_key(|r| std::cmp::Reverse(r.0));
            recent.truncate(8);
            LiveSession {
                id: c.id.clone(),
                started_ms: c.started_ms,
                mode: c.mode.clone(),
                tournament: c.tournament,
                matches: c.matches.iter().map(|m| LiveMatch { label: m.label.clone(), stats: m.stats.clone(), ended: m.ended_ms.is_some() }).collect(),
                totals: c.totals.clone(),
                recent,
            }
        });
        let frames = self.shared.frames_encoded.load(Ordering::Relaxed);
        self.frames_total.store(frames, Ordering::Relaxed);
        let st = Status {
            game_running: self.game.is_running(),
            capturing: self.game.is_capturing(),
            recording: self.shared.recording.load(Ordering::Relaxed),
            phase: self.manager.phase,
            live,
            errors: self.errors.iter().cloned().collect(),
            footage_gb: self.store.footage_bytes() as f32 / 1e9,
            cap_gb: self.settings.storage_cap_gb,
            frames_encoded: frames,
            ocr_ms: self.ocr_ms,
            ocr_ok: self.ocr_ok.load(Ordering::Relaxed),
            player_name_missing: self.settings.player_name.trim().is_empty(),
            diagnostics: self.settings.diagnostics,
            skipped_mode: self.skipped_mode(),
            overhead_test: self.overhead.as_ref().map(|t| {
                let left = t.left_ms() / 1000;
                let what = match t.stage().filter(|_| t.measuring()) {
                    Some(s) => format!("Measuring: {}", s.label()),
                    None => "Paused, goes on in the game's menu".into(),
                };
                format!("{what} ({}:{:02} left)", left / 60, left % 60)
            }),
            overhead_measuring: self.overhead.as_ref().is_some_and(|t| t.measuring()),
            last_frame_age_ms: now - self.shared.last_frame_ms.load(Ordering::Relaxed),
            profile_warning: self.profile_warning.clone(),
            perf: self.shared.perf(),
            engine_setting: self.settings.capture_engine,
            engine_fallback: self.settings.capture_engine == crate::settings::CaptureEngine::Hardware && self.shared.hw_probe.is_disabled(),
            tidying: !self.post_queue.is_empty() || self.post_worker.is_tidying(),
        };
        *self.status_out.lock() = Some(st.clone());
        (self.on_event)(EngineEvent::Status(st));
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_ocr_thread(
    profile: HudProfile,
    rx: Receiver<OcrFrame>,
    tx: Sender<(Observation, f32)>,
    boost_until: Arc<AtomicI64>,
    diag: Arc<Mutex<Option<Diagnostics>>>,
    diag_enabled: Arc<AtomicBool>,
    shared: Arc<Shared>,
    ocr_ok: Arc<AtomicBool>,
    stills: Arc<Mutex<Stills>>,
) {
    std::thread::Builder::new()
        .name("ocr".into())
        .spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let ocr = match Ocr::new() {
                Ok(o) => o,
                Err(e) => {
                    log::error!("{e:#}");
                    ocr_ok.store(false, Ordering::Relaxed);
                    return;
                }
            };
            // Lower priority than the game.
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            let mut last_run: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
            let anchors: Vec<String> = profile.def.rules.scoreboard_anchors.iter().map(|a| a.to_uppercase()).collect();
            let regions = crate::ocr::region_order(&profile);
            while let Ok(f) = rx.recv() {
                let t = f.t_ms;
                if f.perf {
                    // The overlay crop, enlarged 4x (its text is ~7 px tall).
                    let r = crate::hud::RegionDef { rect: [0.0, 0.0, 1.0, 1.0], scale: 4.0, every_ms: 1000, boost_ms: None };
                    let started = Instant::now();
                    crate::ocr::clear_prepared();
                    if let Ok(lines) = crate::ocr::recognize_region(&ocr, &profile, "perf", &r, &f.image) {
                        let _ = tx.send((Observation { t_ms: t, region: "perf".into(), lines, icons: Vec::new() }, started.elapsed().as_secs_f32() * 1000.0));
                    }
                    continue;
                }
                let boosted = boost_until.load(Ordering::Relaxed) > t;
                // Any resolution, aspect ratio and HUD scale: read as the
                // 16:9 1080p frame the reading is tuned on.
                let layout = crate::layout::current();
                let raw = std::sync::Arc::new(f.image);
                stills.lock().look(t, &raw);
                let frame = crate::ocr::prepare(&raw, &layout);
                for (name, r) in &regions {
                    let every = if boosted { r.boost_ms.unwrap_or(r.every_ms) } else { r.every_ms } as i64;
                    let last = last_run.get(name).copied().unwrap_or(0);
                    if t - last < every - 60 {
                        continue;
                    }
                    last_run.insert(name.clone(), t);
                    let started = Instant::now();
                    let _ = &anchors;
                    let res = crate::ocr::observe(&ocr, &profile, name, r, &frame, t);
                    match res {
                        Ok(o) => {
                            let ms = started.elapsed().as_secs_f32() * 1000.0;
                            let _ = tx.send((o, ms));
                        }
                        Err(e) => log::warn!("ocr {name}: {e:#}"),
                    }
                }
                // Diagnostics keep sampling outside recording too, so pre-game
                // screens (ranked RS table) are captured for tuning.
                if diag_enabled.load(Ordering::Relaxed) {
                    let slow = !shared.want_record.load(Ordering::Relaxed);
                    if let Some(d) = diag.lock().as_mut() {
                        d.note_layout(&layout);
                        d.maybe_save_frame(t, &raw, boosted && !slow, slow);
                    }
                }
            }
        })
        .expect("spawn ocr");
}

/// How long after a game its post-match screens can still be opened.
const LATE_FINAL_MS: i64 = 20 * 60_000;

#[cfg(test)]
mod claim_tests {
    use super::*;

    #[test]
    fn only_one_app_claims_the_recording() {
        let name = windows::core::w!("Local\\VshubClipsClaimTest");
        assert!(claim(name));
        assert!(!claim(name));
    }

    #[test]
    fn game_state_and_post_worker_transitions_are_explicit() {
        let mut g = GameState::Absent;
        assert!(!g.is_running() && !g.is_capturing());
        g = GameState::Running { missing_checks: 0, capture: CaptureSlot::Idle { retry_at: Instant::now() } };
        assert!(g.is_running() && !g.is_capturing());
        g.take_for_exit();
        assert!(!g.is_running());

        let stop = Arc::new(AtomicBool::new(false));
        let pw = PostWorker::Tidying { stop: stop.clone() };
        assert!(pw.is_tidying() && !pw.is_idle());
        pw.update_stop(false, true);
        assert!(!stop.load(Ordering::Relaxed));
        pw.update_stop(true, true);
        assert!(stop.load(Ordering::Relaxed));

        let stop2 = Arc::new(AtomicBool::new(false));
        let rw = PostWorker::Rewatching { stop: stop2.clone() };
        assert!(!rw.is_tidying() && !rw.is_idle());
        rw.update_stop(false, true);
        assert!(stop2.load(Ordering::Relaxed));

        let (tx, rx) = unbounded();
        {
            let _guard = PostFinishGuard(Some(("panic-id".into(), tx)));
        }
        let (id, out) = rx.try_recv().unwrap();
        assert_eq!(id, "panic-id");
        assert!(matches!(out, PostOutcome::Unchanged));
    }
}
