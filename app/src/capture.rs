//! Window capture (Windows Graphics Capture) feeding the chunked recorder and
//! the OCR thread.
//!
//! Each captured frame is copied into a small ring of GPU textures (so the
//! capture pool can recycle its buffers safely) and handed to the hardware
//! encoder. Footage is split into short chunks so a crash loses at most one
//! chunk and detection mistakes never lose footage.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use crossbeam_channel::{Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Query, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
use windows::core::Interface;
use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use crate::audio::AudioPacket;
use crate::clock;
use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE, ChunkEncoder, EncoderConfig};
use crate::encoder_hw::{HwEncoder, SendDevice};
use crate::ocr::Image;
use crate::session::ChunkRef;
use crate::settings::{CaptureEngine, EncodePreset};

const RING: usize = 16;
const OCR_GRAB_INTERVAL_100NS: i64 = 3_300_000; // ~3 Hz

#[derive(Debug, Clone)]
pub struct RecordConfig {
    pub preset: EncodePreset,
    pub audio: bool,
    pub chunk_seconds: u32,
    pub chunks_dir: PathBuf,
    pub engine: CaptureEngine,
    /// AV1 where it works, with the Hardware engine.
    pub av1: bool,
}

/// Per-frame cost counters for the recording path, reset at each chunk.
#[derive(Default)]
pub struct CaptureStats {
    frames: AtomicU64,
    cb_us_sum: AtomicU64,
    cb_us_max: AtomicU64,
    wait_us_sum: AtomicU64,
    wait_us_max: AtomicU64,
    queue_sum: AtomicU64,
    queue_max: AtomicU64,
    duplicated: AtomicU64,
    dropped: AtomicU64,
}

/// Summary of `CaptureStats` (shown in the dashboard and logged per chunk).
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PerfSummary {
    pub engine: String,
    pub frames: u64,
    /// CPU time of the capture callback's recording path, per frame.
    pub cb_avg_us: u64,
    pub cb_max_us: u64,
    /// Time blocked waiting for the GPU frame copy (Standard engine only).
    pub wait_avg_us: u64,
    pub wait_max_us: u64,
    /// Frames handed to the encoder but not yet consumed.
    pub queue_avg: f32,
    pub queue_max: u64,
    /// Frames sent twice because the next one couldn't be captured in time.
    pub duplicated: u64,
    /// Captured frames that were dropped (ring full or copy too slow).
    pub dropped: u64,
}

impl CaptureStats {
    fn frame(&self, cb_us: u64, wait_us: u64, queue: u64) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.cb_us_sum.fetch_add(cb_us, Ordering::Relaxed);
        self.cb_us_max.fetch_max(cb_us, Ordering::Relaxed);
        self.wait_us_sum.fetch_add(wait_us, Ordering::Relaxed);
        self.wait_us_max.fetch_max(wait_us, Ordering::Relaxed);
        self.queue_sum.fetch_add(queue, Ordering::Relaxed);
        self.queue_max.fetch_max(queue, Ordering::Relaxed);
    }
    pub fn summary(&self, engine: &str) -> PerfSummary {
        let n = self.frames.load(Ordering::Relaxed);
        let d = n.max(1);
        PerfSummary {
            engine: engine.to_string(),
            frames: n,
            cb_avg_us: self.cb_us_sum.load(Ordering::Relaxed) / d,
            cb_max_us: self.cb_us_max.load(Ordering::Relaxed),
            wait_avg_us: self.wait_us_sum.load(Ordering::Relaxed) / d,
            wait_max_us: self.wait_us_max.load(Ordering::Relaxed),
            queue_avg: self.queue_sum.load(Ordering::Relaxed) as f32 / d as f32,
            queue_max: self.queue_max.load(Ordering::Relaxed),
            duplicated: self.duplicated.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
        }
    }
    fn reset(&self) {
        for a in [&self.frames, &self.cb_us_sum, &self.cb_us_max, &self.wait_us_sum, &self.wait_us_max, &self.queue_sum, &self.queue_max, &self.duplicated, &self.dropped] {
            a.store(0, Ordering::Relaxed);
        }
    }
}

impl PerfSummary {
    pub fn line(&self) -> String {
        format!(
            "{}: {} frames, callback {} us avg / {} max, copy wait {} us avg / {} max, queue {:.1} avg / {} max, {} duplicated, {} dropped",
            self.engine, self.frames, self.cb_avg_us, self.cb_max_us, self.wait_avg_us, self.wait_max_us, self.queue_avg, self.queue_max, self.duplicated, self.dropped
        )
    }
}

type Slot = (ID3D11Texture2D, IDirect3DSurface, crate::encoder::SlotFlag);

/// The encoder behind the active chunk.
pub enum Enc {
    Std(ChunkEncoder),
    Hw(HwEncoder),
}

impl Enc {
    pub fn cfg(&self) -> &EncoderConfig {
        match self {
            Enc::Std(e) => &e.cfg,
            Enc::Hw(e) => &e.cfg,
        }
    }
    pub fn is_hw(&self) -> bool {
        matches!(self, Enc::Hw(_))
    }
    fn is_av1(&self) -> bool {
        self.is_hw() && self.cfg().av1
    }
    pub fn name(&self) -> &'static str {
        if self.is_hw() { "hardware" } else { "standard" }
    }
    fn failed(&self) -> bool {
        match self {
            Enc::Std(e) => e.failed(),
            Enc::Hw(e) => e.failed(),
        }
    }
    fn frames_sent(&self) -> u64 {
        match self {
            Enc::Std(e) => e.frames_sent,
            Enc::Hw(e) => e.frames_sent,
        }
    }
    fn queued(&self) -> u64 {
        match self {
            Enc::Std(e) => e.queued(),
            Enc::Hw(e) => e.queued(),
        }
    }
    fn send_audio(&mut self, pcm: Vec<u8>) -> anyhow::Result<()> {
        match self {
            Enc::Std(e) => e.send_audio(pcm),
            Enc::Hw(e) => e.send_audio(pcm),
        }
    }
    fn audio_position_100ns(&self) -> i64 {
        match self {
            Enc::Std(e) => e.audio_position_100ns(),
            Enc::Hw(e) => e.audio_position_100ns(),
        }
    }
    fn send_slot(&mut self, slot: &Slot, rel: i64) -> anyhow::Result<()> {
        match self {
            Enc::Std(e) => e.send_frame(slot.1.clone(), rel, slot.2.clone()),
            Enc::Hw(e) => e.send_frame(&slot.0, rel, slot.2.clone()),
        }
    }
    fn finish(self) -> anyhow::Result<()> {
        match self {
            Enc::Std(e) => e.finish(),
            Enc::Hw(e) => e.finish(),
        }
    }
}

pub struct OcrFrame {
    pub t_ms: i64,
    pub image: Image,
    /// A crop of the game's performance overlay (overhead test), not a frame.
    pub perf: bool,
}

/// The game's performance overlay strip, top right (fractions of the frame).
pub const PERF_STRIP: [f32; 4] = [0.66, 0.0, 1.0, 0.014];

/// Explicit state machine for hardware/AV1 encoder verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CodecProbe {
    Untested = 0,
    Checking = 1,
    Verified = 2,
    Disabled = 3,
}

impl CodecProbe {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Checking,
            2 => Self::Verified,
            3 => Self::Disabled,
            _ => Self::Untested,
        }
    }
}

pub struct AtomicProbe(std::sync::atomic::AtomicU8);

impl AtomicProbe {
    pub const fn new() -> Self {
        Self(std::sync::atomic::AtomicU8::new(CodecProbe::Untested as u8))
    }

    pub fn state(&self) -> CodecProbe {
        CodecProbe::from_u8(self.0.load(Ordering::Relaxed))
    }

    pub fn is_disabled(&self) -> bool {
        self.state() == CodecProbe::Disabled
    }

    /// Transitions Untested -> Checking. Returns true only for the caller that
    /// won the right to verify the first chunk.
    pub fn begin_check(&self) -> bool {
        self.0
            .compare_exchange(
                CodecProbe::Untested as u8,
                CodecProbe::Checking as u8,
                Ordering::AcqRel,
                Ordering::Relaxed,
            )
            .is_ok()
    }

    /// Transitions Checking -> Verified.
    pub fn mark_verified(&self) {
        let _ = self.0.compare_exchange(
            CodecProbe::Checking as u8,
            CodecProbe::Verified as u8,
            Ordering::AcqRel,
            Ordering::Relaxed,
        );
    }

    /// Transitions any state -> Disabled. Returns true if it was not already Disabled.
    pub fn disable(&self) -> bool {
        self.0.swap(CodecProbe::Disabled as u8, Ordering::AcqRel) != CodecProbe::Disabled as u8
    }

    /// Resets back to Untested (e.g. when the user changes engine/codec settings).
    pub fn reset(&self) {
        self.0.store(CodecProbe::Untested as u8, Ordering::Release);
    }
}

impl Default for AtomicProbe {
    fn default() -> Self {
        Self::new()
    }
}

pub enum CaptureEvent {
    ChunkStarted { file: String, start_ms: i64 },
    ChunkFinished(ChunkRef),
    Error(String),
    Closed,
}

/// State shared between the engine and the capture callback.
pub struct Shared {
    pub want_record: AtomicBool,
    /// Overhead test stage (0 = no test); see `overhead::Stage`.
    pub test_stage: std::sync::atomic::AtomicU8,
    pub cut_request: AtomicBool,
    pub recording: AtomicBool,
    pub last_frame_ms: AtomicI64,
    pub frames_encoded: AtomicU64,
    pub frames_dropped: AtomicU64,
    pub config: Mutex<RecordConfig>,
    pub ocr_tx: Sender<OcrFrame>,
    pub audio_rx: Receiver<AudioPacket>,
    pub events: Sender<CaptureEvent>,
    pub stats: CaptureStats,
    /// Summary of the last finished chunk.
    pub last_perf: Mutex<Option<PerfSummary>>,
    /// Engine of the active chunk ("standard" / "hardware").
    pub active_engine: Mutex<String>,
    /// The graphics card and driver the Hardware engine runs on.
    pub hw_key: Mutex<Option<String>>,
    /// Explicit verification state for the Hardware H.264 engine.
    pub hw_probe: AtomicProbe,
    /// Explicit verification state for AV1 encoding.
    pub av1_probe: AtomicProbe,
}

impl Shared {
    pub fn new(config: RecordConfig, ocr_tx: Sender<OcrFrame>, audio_rx: Receiver<AudioPacket>, events: Sender<CaptureEvent>) -> Self {
        Self {
            want_record: AtomicBool::new(false),
            test_stage: std::sync::atomic::AtomicU8::new(0),
            cut_request: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            last_frame_ms: AtomicI64::new(0),
            frames_encoded: AtomicU64::new(0),
            frames_dropped: AtomicU64::new(0),
            config: Mutex::new(config),
            ocr_tx,
            audio_rx,
            events,
            stats: CaptureStats::default(),
            last_perf: Mutex::new(None),
            active_engine: Mutex::new(String::new()),
            hw_key: Mutex::new(None),
            hw_probe: AtomicProbe::new(),
            av1_probe: AtomicProbe::new(),
        }
    }

    /// Live numbers for the current chunk, or the last chunk's when idle.
    pub fn perf(&self) -> Option<PerfSummary> {
        if self.recording.load(Ordering::Relaxed) {
            let s = self.stats.summary(&self.active_engine.lock());
            if s.frames >= 30 {
                return Some(s);
            }
        }
        self.last_perf.lock().clone()
    }
}

struct Active {
    enc: Enc,
    file: String,
    t0: i64,
    last_ts: i64,
    audio_cursor: i64,
}

pub struct Capture {
    shared: Arc<Shared>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    ring: Vec<Slot>,
    ring_size: (u32, u32),
    ring_idx: usize,
    /// GPU event used to wait for each frame copy to land before encoding.
    copy_done: Option<ID3D11Query>,
    /// Ring slot of the last frame successfully handed to the encoder.
    last_slot: Option<usize>,
    active: Option<Active>,
    prepared: Option<std::sync::mpsc::Receiver<anyhow::Result<(Enc, String)>>>,
    /// Microseconds the last `wait_copy` blocked.
    last_wait_us: u64,
    next_due: i64,
    last_ocr: i64,
    last_perf: i64,
    last_peek: i64,
    fail_backoff_until: i64,
}

/// Starts capturing a window on a thread of its own.
pub fn start(hwnd: windows::Win32::Foundation::HWND, shared: Arc<Shared>) -> anyhow::Result<CaptureControl<Capture, anyhow::Error>> {
    let fps = shared.config.lock().preset.fps.max(1);
    let interval = std::time::Duration::from_micros((1_000_000 / fps as u64) * 9 / 10);
    let settings = Settings::new(
        Window::from_raw_hwnd(hwnd.0),
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(interval),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        shared,
    );
    Capture::start_free_threaded(settings).map_err(|e| anyhow::anyhow!("{e}"))
}

fn out_size(src_w: u32, src_h: u32, target_h: u32) -> (u32, u32) {
    let h = target_h.min(src_h).max(2);
    let w = ((src_w as f64 * h as f64 / src_h.max(1) as f64) / 2.0).round() as u32 * 2;
    (w.max(2), h & !1)
}

fn chunk_name() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H-%M-%S%.3f").to_string().replace('.', "-") + ".mp4"
}

fn wants_hw(shared: &Shared, cfg: &RecordConfig) -> bool {
    cfg.engine == CaptureEngine::Hardware && !shared.hw_probe.is_disabled()
}

/// Turn the Hardware engine off for this run, telling the user why.
pub fn disable_hw(shared: &Shared, why: &str) {
    if shared.hw_probe.disable() {
        log::warn!("hardware capture engine disabled, using standard: {why}");
        let _ = shared.events.send(CaptureEvent::Error(format!("Hardware capture engine unavailable, using Standard: {why}")));
    }
}

fn wants_av1(shared: &Shared, cfg: &RecordConfig) -> bool {
    cfg.av1 && wants_hw(shared, cfg) && !shared.av1_probe.is_disabled()
}

/// Goes on in H.264 for this run, telling the user why.
fn disable_av1(shared: &Shared, why: &str) {
    if shared.av1_probe.disable() {
        log::warn!("AV1 disabled, recording H.264: {why}");
        let _ = shared.events.send(CaptureEvent::Error(format!("Recording in AV1 didn't work, using H.264: {why}")));
    }
}

/// Turns off what failed: AV1 when it was that, else the Hardware engine.
fn give_up(shared: &Shared, av1: bool, why: &str) {
    if av1 { disable_av1(shared, why) } else { disable_hw(shared, why) }
}

// ---------------------------------------------------------------- hardware footage check
// Some graphics cards' encoders write files that never play (issue #1: green
// or undecodable video on an AMD RX 7900 XTX) without reporting any error.
// The first Hardware chunk of each run is decoded and looked at; if it's
// unplayable, that card and driver are remembered and Standard is used until
// the driver changes or Hardware is chosen again. AV1 is checked and
// remembered apart, with Hardware's H.264 used instead.

/// Identifies the graphics card and driver version.
fn adapter_key(device: &ID3D11Device) -> String {
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    unsafe {
        let Ok(adapter) = device.cast::<IDXGIDevice>().and_then(|d| d.GetAdapter()) else { return "unknown adapter".into() };
        let desc = adapter.GetDesc().unwrap_or_default();
        let name = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').trim().to_string();
        let ver = adapter.CheckInterfaceSupport(&IDXGIDevice::IID).map(|v| driver_version(v as u64)).unwrap_or_default();
        let video = if video_support(device) { "video support" } else { "no video support" };
        format!("{name} [{:04x}:{:04x}] driver {ver}, {video}", desc.VendorId, desc.DeviceId)
    }
}

/// The device can run Media Foundation's video processor and hardware
/// encoders (it was created with D3D11_CREATE_DEVICE_VIDEO_SUPPORT). Some
/// AMD drivers encode black or green frames from a device without it.
pub fn video_support(device: &ID3D11Device) -> bool {
    device.cast::<windows::Win32::Graphics::Direct3D11::ID3D11VideoDevice>().is_ok()
}

fn driver_version(v: u64) -> String {
    format!("{}.{}.{}.{}", v >> 48, (v >> 32) & 0xffff, (v >> 16) & 0xffff, v & 0xffff)
}

fn hw_marker_path(av1: bool) -> PathBuf {
    crate::settings::config_dir().join(if av1 { "av1_unplayable.txt" } else { "hardware_unplayable.txt" })
}

/// The card and driver in `key` wrote unplayable Hardware footage before.
pub fn hw_known_bad_in(marker: &std::path::Path, key: &str) -> bool {
    std::fs::read_to_string(marker).is_ok_and(|t| t.lines().next() == Some(key))
}

pub fn mark_hw_bad_in(marker: &std::path::Path, key: &str, why: &str) {
    if let Some(d) = marker.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(marker, format!("{key}
{why}
"));
}

/// Choosing an engine again gives Hardware a fresh try.
pub fn forget_hw_bad() {
    let _ = std::fs::remove_file(hw_marker_path(false));
}

/// Turning AV1 on again gives it a fresh try too.
pub fn forget_av1_bad() {
    let _ = std::fs::remove_file(hw_marker_path(true));
}

/// After a Hardware chunk is written: on the run's first in H.264 or AV1,
/// decode it and look.
fn check_hw_chunk(shared: &Shared, path: &std::path::Path, av1: bool) {
    let probe = if av1 { &shared.av1_probe } else { &shared.hw_probe };
    if !probe.begin_check() {
        return;
    }
    let info = crate::mp4info::inspect(path);
    match crate::health::check_picture(path) {
        Ok(()) => {
            probe.mark_verified();
            log::info!("hardware footage check passed: {}", info.summary());
        }
        Err(why) => {
            let key = shared.hw_key.lock().clone().unwrap_or_default();
            log::error!("hardware footage from {key} doesn't play back: {why}; file: {}", info.summary());
            mark_hw_bad_in(&hw_marker_path(av1), &key, &why);
            give_up(shared, av1, &format!("its footage doesn't play back on this graphics card ({why})"));
            // The chunk being written now is from the same encoder: cut it.
            shared.cut_request.store(true, Ordering::Relaxed);
        }
    }
}

fn make_encoder(shared: &Shared, device: &SendDevice, cfg: &RecordConfig, w: u32, h: u32) -> anyhow::Result<(Enc, String)> {
    let (ow, oh) = out_size(w, h, cfg.preset.height);
    let ecfg = EncoderConfig { src_width: w, src_height: h, out_width: ow, out_height: oh, fps: cfg.preset.fps, bitrate: cfg.preset.bitrate, audio: cfg.audio, av1: false };
    let key = shared
        .hw_key
        .lock()
        .get_or_insert_with(|| {
            let k = adapter_key(&device.0);
            log::info!("graphics card for capture: {k}");
            k
        })
        .clone();
    if wants_hw(shared, cfg) {
        if hw_known_bad_in(&hw_marker_path(false), &key) {
            log::warn!("hardware capture engine skipped: its footage didn't play back on {key}");
            shared.hw_probe.disable();
        }
    }
    if wants_av1(shared, cfg) {
        if hw_known_bad_in(&hw_marker_path(true), &key) {
            log::warn!("AV1 skipped: its footage didn't play back on {key}");
            shared.av1_probe.disable();
        } else if !crate::av1::can_decode() {
            disable_av1(shared, "Windows' AV1 decoder isn't installed");
        }
    }
    for av1 in [true, false] {
        if !(if av1 { wants_av1(shared, cfg) } else { wants_hw(shared, cfg) }) {
            continue;
        }
        let name = chunk_name();
        let path = cfg.chunks_dir.join(&name);
        match HwEncoder::new(&path, EncoderConfig { bitrate: cfg.preset.bitrate_in(av1), av1, ..ecfg }, &device.0) {
            Ok(enc) => return Ok((Enc::Hw(enc), name)),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                give_up(shared, av1, &format!("{e:#}"));
            }
        }
    }
    let name = chunk_name();
    let enc = ChunkEncoder::new(&cfg.chunks_dir.join(&name), ecfg)?;
    Ok((Enc::Std(enc), name))
}

/// Ends an encoder that got no footage, and deletes its file.
fn discard(enc: Enc, path: &std::path::Path) {
    let _ = enc.finish();
    let _ = std::fs::remove_file(path);
}

impl Capture {
    /// The next chunk's encoder won't be used after all: without this it
    /// leaves an empty file.
    fn drop_prepared(&mut self) {
        let Some(rx) = self.prepared.take() else { return };
        let dir = self.shared.config.lock().chunks_dir.clone();
        std::thread::spawn(move || {
            if let Ok(Ok((enc, file))) = rx.recv() {
                discard(enc, &dir.join(file));
            }
        });
    }

    /// A frame had to be dropped: send the previous frame again in its place.
    /// The MP4 is written at a constant frame rate, so skipping a frame would
    /// shorten the chunk and drift the footage against the timeline.
    fn repeat_last(&mut self, rel: i64) {
        let Some(s) = self.last_slot else { return };
        self.ring[s].2.store(clock::qpc_100ns().max(1), Ordering::Release);
        if let Some(a) = self.active.as_mut() {
            if a.enc.send_slot(&self.ring[s], rel).is_ok() {
                self.shared.stats.duplicated.fetch_add(1, Ordering::Relaxed);
            }
            a.last_ts = a.t0 + rel;
        }
    }

    /// Block until the GPU has executed everything queued so far (the frame
    /// copy). False if it takes over 25 ms.
    fn wait_copy(&mut self) -> bool {
        unsafe {
            if self.copy_done.is_none() {
                let desc = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
                let mut q = None;
                if self.device.CreateQuery(&desc, Some(&mut q)).is_err() {
                    self.context.Flush();
                    return true;
                }
                self.copy_done = q;
            }
            let Some(q) = self.copy_done.as_ref() else {
                self.context.Flush();
                return true;
            };
            self.context.End(q);
            self.context.Flush();
            let start = std::time::Instant::now();
            loop {
                let mut done = windows::core::BOOL(0);
                let ok = self.context.GetData(q, Some(&mut done as *mut _ as *mut core::ffi::c_void), std::mem::size_of::<windows::core::BOOL>() as u32, 0).is_ok();
                self.last_wait_us = start.elapsed().as_micros() as u64;
                if ok && done.as_bool() {
                    return true;
                }
                if start.elapsed() > std::time::Duration::from_millis(25) {
                    return false;
                }
                std::thread::yield_now();
            }
        }
    }

    fn ensure_ring(&mut self, w: u32, h: u32, format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT) -> windows::core::Result<()> {
        if self.ring_size == (w, h) && !self.ring.is_empty() {
            return Ok(());
        }
        self.ring.clear();
        for _ in 0..RING {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            let tex = tex.unwrap();
            let dxgi: IDXGISurface = tex.cast()?;
            let surf: IDirect3DSurface = unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi)? }.cast()?;
            self.ring.push((tex, surf, Arc::new(AtomicI64::new(0))));
        }
        self.ring_size = (w, h);
        Ok(())
    }

    fn finish_active(&mut self) {
        if let Some(a) = self.active.take() {
            let events = self.shared.events.clone();
            let start_ms = clock::qpc_to_epoch_ms(a.t0);
            let end_ms = clock::qpc_to_epoch_ms(a.last_ts);
            let path = self.shared.config.lock().chunks_dir.join(&a.file);
            let frames = a.enc.frames_sent();
            let perf = self.shared.stats.summary(a.enc.name());
            self.shared.stats.reset();
            log::info!("chunk {}: {} frames encoded, {} dropped so far this run; perf {}", a.file, frames, self.shared.frames_dropped.load(Ordering::Relaxed), perf.line());
            *self.shared.last_perf.lock() = Some(perf);
            self.shared.recording.store(false, Ordering::Relaxed);
            let (was_hw, av1) = (a.enc.is_hw(), a.enc.is_av1());
            let shared = self.shared.clone();
            std::thread::spawn(move || {
                let r = a.enc.finish();
                if was_hw && let Err(e) = &r {
                    give_up(&shared, av1, &format!("finalising chunk: {e:#}"));
                }
                if was_hw && r.is_ok() && frames > 1 {
                    check_hw_chunk(&shared, &path, av1);
                }
                match r {
                    Ok(()) if frames > 1 => {
                        let _ = events.send(CaptureEvent::ChunkFinished(ChunkRef { file: a.file, start_ms, end_ms }));
                    }
                    Ok(()) => {
                        let _ = std::fs::remove_file(&path);
                    }
                    Err(e) => {
                        let _ = events.send(CaptureEvent::Error(format!("finalising {}: {e:#}", a.file)));
                        // Keep partial files only if they have content.
                        if std::fs::metadata(&path).map(|m| m.len() < 4096).unwrap_or(true) {
                            let _ = std::fs::remove_file(&path);
                        } else {
                            let _ = events.send(CaptureEvent::ChunkFinished(ChunkRef { file: a.file, start_ms, end_ms }));
                        }
                    }
                }
            });
        }
    }

    fn feed_audio(&mut self, frame_rel_ts: i64) {
        let Some(a) = self.active.as_mut() else {
            while self.shared.audio_rx.try_recv().is_ok() {}
            return;
        };
        if !a.enc.cfg().audio {
            while self.shared.audio_rx.try_recv().is_ok() {}
            return;
        }
        while let Ok(mut p) = self.shared.audio_rx.try_recv() {
            let dur = p.duration_100ns();
            if p.qpc_100ns + dur <= a.audio_cursor {
                continue; // entirely before the chunk / already covered
            }
            if p.qpc_100ns < a.audio_cursor {
                let skip = ((a.audio_cursor - p.qpc_100ns) * AUDIO_RATE as i64 / 10_000_000) as usize * AUDIO_BLOCK as usize;
                p.pcm.drain(..skip.min(p.pcm.len()));
            } else if p.qpc_100ns > a.audio_cursor + 200_000 {
                let gap = ((p.qpc_100ns - a.audio_cursor) * AUDIO_RATE as i64 / 10_000_000) as usize;
                let _ = a.enc.send_audio(vec![0u8; gap * AUDIO_BLOCK as usize]);
            }
            let _ = a.enc.send_audio(p.pcm);
            a.audio_cursor = a.t0 + a.enc.audio_position_100ns();
        }
        // Starvation guard: never let audio fall far behind video, or the muxer stalls.
        let behind = frame_rel_ts - a.enc.audio_position_100ns();
        if behind > 5_000_000 {
            let n = ((behind - 1_000_000) * AUDIO_RATE as i64 / 10_000_000) as usize;
            let _ = a.enc.send_audio(vec![0u8; n * AUDIO_BLOCK as usize]);
            a.audio_cursor = a.t0 + a.enc.audio_position_100ns();
        }
    }
}

impl GraphicsCaptureApiHandler for Capture {
    type Flags = Arc<Shared>;
    type Error = anyhow::Error;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            shared: ctx.flags,
            device: ctx.device,
            context: ctx.device_context,
            ring: Vec::new(),
            copy_done: None,
            last_slot: None,
            ring_size: (0, 0),
            ring_idx: 0,
            active: None,
            prepared: None,
            last_wait_us: 0,
            next_due: 0,
            last_ocr: 0,
            last_perf: 0,
            last_peek: 0,
            fail_backoff_until: 0,
        })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _ctl: InternalCaptureControl) -> Result<(), Self::Error> {
        let ts = frame.timestamp()?.Duration;
        let (w, h) = (frame.width(), frame.height());
        self.shared.last_frame_ms.store(clock::qpc_to_epoch_ms(ts), Ordering::Relaxed);

        // ---- overhead test: the game's own overlay, once a second, from a
        // small crop (the same in every stage, so it doesn't skew the result)
        let stage = crate::overhead::Stage::from_u8(self.shared.test_stage.load(Ordering::Relaxed));
        if stage.is_some() && ts - self.last_perf >= 10_000_000 && !self.shared.ocr_tx.is_full() {
            self.last_perf = ts;
            let px = |f: f32, n: u32| ((f * n as f32) as u32).min(n);
            let [x0, y0, x1, y1] = PERF_STRIP;
            if let Ok(buf) = frame.buffer_crop(px(x0, w), px(y0, h), px(x1, w), px(y1, h).max(1)) {
                let mut tmp = Vec::new();
                let bytes = buf.as_nopadding_buffer(&mut tmp).to_vec();
                let img = Image { width: buf.width(), height: buf.height(), bgra: bytes };
                let _ = self.shared.ocr_tx.try_send(OcrFrame { t_ms: clock::qpc_to_epoch_ms(ts), image: img, perf: true });
            }
        }

        // ---- OCR grab (independent of recording)
        // A stage without screen reading still looks now and then, so a match
        // starting is noticed.
        let peek = stage.is_some_and(|s| !s.reads_screen()) && ts - self.last_peek >= crate::overhead::PEEK_MS * 10_000;
        let grab = peek || stage.is_none_or(|s| s.grabs_frames());
        if grab && ts - self.last_ocr >= OCR_GRAB_INTERVAL_100NS && !self.shared.ocr_tx.is_full() {
            self.last_ocr = ts;
            if let Ok(buf) = frame.buffer() {
                let mut tmp = Vec::new();
                let bytes = buf.as_nopadding_buffer(&mut tmp).to_vec();
                let img = Image { width: buf.width(), height: buf.height(), bgra: bytes };
                // Overhead test "copies" stage: the copy is the cost; drop it.
                if peek {
                    self.last_peek = ts;
                }
                if peek || stage.is_none_or(|s| s.reads_screen()) {
                    match self.shared.ocr_tx.try_send(OcrFrame { t_ms: clock::qpc_to_epoch_ms(ts), image: img, perf: false }) {
                        Ok(()) | Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Disconnected(_)) => {}
                    }
                }
            }
        }

        // ---- recording
        let t_cb = std::time::Instant::now();
        let recorded = self.record(frame, ts, w, h);
        if let Ok(true) = recorded {
            // Queue depth excluding the frame just handed over.
            let q = self.active.as_ref().map(|a| a.enc.queued().saturating_sub(1)).unwrap_or(0);
            let wait = std::mem::take(&mut self.last_wait_us);
            self.shared.stats.frame(t_cb.elapsed().as_micros() as u64, wait, q);
        }
        recorded.map(|_| ())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.finish_active();
        self.drop_prepared();
        let _ = self.shared.events.send(CaptureEvent::Closed);
        Ok(())
    }
}

impl Capture {
    /// The recording path of a frame. Ok(true) if the frame was handled by an
    /// active chunk (encoded, duplicated over or dropped), for the stats.
    fn record(&mut self, frame: &mut Frame, ts: i64, w: u32, h: u32) -> anyhow::Result<bool> {
        if !self.shared.want_record.load(Ordering::Relaxed) {
            if self.active.is_some() {
                self.finish_active();
            }
            self.drop_prepared();
            while self.shared.audio_rx.try_recv().is_ok() {}
            return Ok(false);
        }

        let cfg = self.shared.config.lock().clone();
        let interval = 10_000_000 / cfg.preset.fps.max(1) as i64;
        if ts < self.next_due - interval / 4 {
            self.feed_audio(self.active.as_ref().map(|a| ts - a.t0).unwrap_or(0));
            return Ok(false);
        }
        self.next_due = if self.next_due + interval < ts - interval { ts + interval } else { self.next_due + interval };

        // Rotate / restart conditions
        let cut = self.shared.cut_request.swap(false, Ordering::Relaxed);
        if let Some(a) = &self.active {
            let too_long = ts - a.t0 >= cfg.chunk_seconds as i64 * 10_000_000;
            let ec = a.enc.cfg();
            let resized = ec.src_width != w || ec.src_height != h;
            let codec_changed = a.enc.is_hw() && ec.av1 != wants_av1(&self.shared, &cfg);
            let settings_changed = ec.fps != cfg.preset.fps || ec.bitrate != cfg.preset.bitrate_in(ec.av1) || ec.audio != cfg.audio || codec_changed;
            let a_failed = a.enc.failed();
            if too_long || resized || cut || settings_changed || a_failed {
                if a_failed {
                    if let Enc::Hw(e) = &a.enc {
                        give_up(&self.shared, e.cfg.av1, &format!("failed mid-chunk: {}", e.fail_reason().unwrap_or_default()));
                    }
                    let _ = self.shared.events.send(CaptureEvent::Error("encoder failed; restarting chunk".into()));
                }
                if a_failed || resized || settings_changed {
                    self.drop_prepared();
                }
                self.finish_active();
            } else if self.prepared.is_none() && ts - a.t0 >= (cfg.chunk_seconds as i64 - 6) * 10_000_000 {
                // Prepare the next chunk's encoder off-thread so rotation is seamless.
                let (tx, rx) = std::sync::mpsc::channel();
                let c2 = cfg.clone();
                let sh = self.shared.clone();
                let dev = SendDevice(self.device.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(make_encoder(&sh, &dev, &c2, w, h));
                });
                self.prepared = Some(rx);
            }
        }

        if self.active.is_none() {
            let now = clock::qpc_100ns();
            if now < self.fail_backoff_until {
                return Ok(false);
            }
            // A prepared encoder of the wrong kind (setting changed, or AV1 or
            // the Hardware engine was disabled meanwhile) is discarded.
            let want = (wants_hw(&self.shared, &cfg), wants_av1(&self.shared, &cfg));
            let dev = SendDevice(self.device.clone());
            let made = match self.prepared.take().and_then(|rx| rx.try_recv().ok()) {
                Some(Ok((enc, file))) if (enc.is_hw(), enc.is_av1()) != want => {
                    let path = cfg.chunks_dir.join(&file);
                    std::thread::spawn(move || discard(enc, &path));
                    make_encoder(&self.shared, &dev, &cfg, w, h)
                }
                Some(r) => r,
                None => make_encoder(&self.shared, &dev, &cfg, w, h),
            };
            match made {
                Ok((enc, file)) => {
                    log::info!("chunk {file}: {} engine, {}", enc.name(), if enc.is_av1() { "AV1" } else { "H.264" });
                    *self.shared.active_engine.lock() = enc.name().to_string();
                    self.shared.stats.reset();
                    let _ = self.shared.events.send(CaptureEvent::ChunkStarted { file: file.clone(), start_ms: clock::qpc_to_epoch_ms(ts) });
                    self.active = Some(Active { enc, file, t0: ts, last_ts: ts, audio_cursor: ts });
                    self.shared.recording.store(true, Ordering::Relaxed);
                }
                Err(e) => {
                    self.fail_backoff_until = now + 50_000_000;
                    let _ = self.shared.events.send(CaptureEvent::Error(format!("could not start encoder: {e:#}")));
                    return Ok(false);
                }
            }
        }

        self.ensure_ring(w, h, frame.desc().Format)?;
        // Find a slot the encoder has finished with. If it's fallen behind and
        // every slot is still queued, drop this frame: overwriting a queued one
        // would put later footage at an earlier timestamp.
        let now = clock::qpc_100ns();
        let free = (0..RING).map(|k| (self.ring_idx + k) % RING).find(|&i| crate::encoder::slot_free(self.ring[i].2.load(Ordering::Acquire), now));
        let a_rel = ts - self.active.as_ref().unwrap().t0;
        let Some(slot) = free else {
            self.shared.frames_dropped.fetch_add(1, Ordering::Relaxed);
            self.shared.stats.dropped.fetch_add(1, Ordering::Relaxed);
            self.repeat_last(a_rel);
            self.feed_audio(a_rel);
            return Ok(true);
        };
        self.ring_idx = slot + 1;
        self.ring[slot].2.store(now.max(1), Ordering::Release);
        unsafe {
            self.context.CopyResource(&self.ring[slot].0, frame.as_raw_texture());
        }
        // The encoder reads the texture on its own schedule. Under game load
        // the copy can still be queued on the GPU when it does, and it then
        // encodes whatever the slot held before (footage replaying a third of
        // a second). Wait for the copy to finish; drop the frame if it's slow.
        // The Hardware engine reads it on the same device context, after the
        // copy in GPU order, so it needs no wait.
        let hw = self.active.as_ref().is_some_and(|a| a.enc.is_hw());
        if !hw && !self.wait_copy() {
            self.ring[slot].2.store(0, Ordering::Release);
            self.shared.frames_dropped.fetch_add(1, Ordering::Relaxed);
            self.shared.stats.dropped.fetch_add(1, Ordering::Relaxed);
            self.repeat_last(a_rel);
            self.feed_audio(a_rel);
            return Ok(true);
        }
        self.last_slot = Some(slot);
        let a = self.active.as_mut().unwrap();
        let rel = ts - a.t0;
        a.last_ts = ts;
        if let Err(e) = a.enc.send_slot(&self.ring[slot], rel) {
            let _ = self.shared.events.send(CaptureEvent::Error(format!("send frame: {e:#}")));
            self.finish_active();
            return Ok(false);
        }
        self.shared.frames_encoded.fetch_add(1, Ordering::Relaxed);
        self.feed_audio(rel);
        Ok(true)
    }

}

// SAFETY: the handler is created on and only used from the capture thread; the
// D3D11 device/context and WinRT surfaces it holds are free-threaded.
unsafe impl Send for Capture {}

impl Drop for Capture {
    fn drop(&mut self) {
        self.finish_active();
        self.drop_prepared();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card/driver is remembered as bad only for that exact card and
    /// driver: a driver update tries Hardware again.
    #[test]
    fn remembers_unplayable_hardware_per_driver() {
        let m = std::env::temp_dir().join(format!("fr-hw-marker-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&m);
        let key = "AMD Radeon RX 7900 XTX [1002:744c] driver 32.0.12033.1030";
        assert!(!hw_known_bad_in(&m, key));
        mark_hw_bad_in(&m, key, "the picture is solid green");
        assert!(hw_known_bad_in(&m, key));
        assert!(!hw_known_bad_in(&m, "AMD Radeon RX 7900 XTX [1002:744c] driver 32.0.13000.1"));
        let _ = std::fs::remove_file(&m);
        assert_eq!(driver_version(0x0020_0000_2F01_0406), "32.0.12033.1030");
    }

    #[test]
    fn capture_device_has_video_support() {
        // The patched windows-capture (app/vendor) creates its device with
        // video support whenever the graphics card can do video.
        let (device, _) = windows_capture::d3d11::create_d3d_device().expect("a D3D11 device");
        assert!(video_support(&device), "{}", adapter_key(&device));
        assert!(adapter_key(&device).ends_with(", video support"));
    }

    #[test]
    fn output_size_keeps_aspect() {
        assert_eq!(out_size(1920, 1080, 720), (1280, 720));
        assert_eq!(out_size(2560, 1080, 720), (1706, 720));
        assert_eq!(out_size(1280, 720, 1080), (1280, 720));
    }

    #[test]
    fn codec_probe_transitions_are_explicit_and_idempotent() {
        let p = AtomicProbe::new();
        assert_eq!(p.state(), CodecProbe::Untested);
        assert!(!p.is_disabled());
        assert!(p.begin_check());
        assert_eq!(p.state(), CodecProbe::Checking);
        assert!(!p.begin_check());
        p.mark_verified();
        assert_eq!(p.state(), CodecProbe::Verified);
        assert!(!p.begin_check());
        assert!(p.disable());
        assert!(!p.disable());
        assert!(p.is_disabled());
        p.mark_verified();
        assert_eq!(p.state(), CodecProbe::Disabled);
        p.reset();
        assert_eq!(p.state(), CodecProbe::Untested);
        assert!(!p.is_disabled());
    }
}