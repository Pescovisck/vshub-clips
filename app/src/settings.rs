//! User settings, persisted as JSON in %APPDATA%\FinalsReplay.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Low,
    Medium,
    High,
    /// Up to 1440p at 120 fps: big files, and the extra encoding can cost
    /// in-game FPS on a busy machine.
    Max,
}

/// Which games are recorded.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecordFilter {
    #[default]
    All,
    Ranked,
    /// The modes in `Settings::record_modes`.
    Custom,
}

/// Game modes as the game's playlist menu lists them (named as `detector`
/// stores them: Ranked Cashout is "Ranked").
pub const GAME_MODES: [&str; 12] = ["Ranked", "Cashout", "Cashout (Bots)", "Quick Cash (Bots)", "Quick Cash", "Solo Showdown", "Point Break", "Power Shift", "Team Deathmatch", "Practice Range", "Private Match", crate::modes::ANY_LIMITED];

/// Which capture/encode pipeline records footage.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureEngine {
    /// Windows.Media.Transcoding (MediaTranscoder fed by a MediaStreamSource).
    Standard,
    /// IMFSinkWriter sharing the capture's D3D11 device, frames stay on the
    /// GPU end to end. Falls back to Standard on any failure.
    #[default]
    Hardware,
}

#[derive(Debug, Clone, Copy)]
pub struct EncodePreset {
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

impl EncodePreset {
    /// Bits per second for H.264, or for AV1, which needs fewer to look the
    /// same.
    pub fn bitrate_in(&self, av1: bool) -> u32 {
        if av1 { (self.bitrate as f64 * AV1_SIZE).round() as u32 } else { self.bitrate }
    }
}

/// How big an AV1 recording is next to an H.264 one that looks as good,
/// measured on an RTX 4070 with `hud-replay codecs` (the interface has the same
/// number, in app.js).
pub const AV1_SIZE: f64 = 0.7;

impl Quality {
    pub fn preset(self) -> EncodePreset {
        match self {
            // ~1.1 GB per hour: plenty to read the killfeed and see fights.
            Quality::Low => EncodePreset { height: 720, fps: 30, bitrate: 2_500_000 },
            // ~2.3 GB per hour
            Quality::Medium => EncodePreset { height: 900, fps: 30, bitrate: 5_000_000 },
            // ~4.5 GB per hour
            Quality::High => EncodePreset { height: 1080, fps: 60, bitrate: 10_000_000 },
            // ~18 GB per hour. Never above the game window's own size.
            Quality::Max => EncodePreset { height: 1440, fps: 120, bitrate: 40_000_000 },
        }
    }
    pub fn gb_per_hour(self) -> f32 {
        let p = self.preset();
        (p.bitrate as f32 + 160_000.0) / 8.0 * 3600.0 / 1e9
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// In-game name (Embark ID); the "#1234" suffix is optional.
    pub player_name: String,
    pub quality: Quality,
    pub record_audio: bool,
    /// Mix a microphone into the recording's audio (with `record_audio`).
    pub record_mic: bool,
    /// The microphone's device id; empty for the default device.
    pub mic_device: String,
    /// Its name when chosen, to show while it's unplugged.
    pub mic_device_name: String,
    /// Microphone volume in the recording, in percent (up to 200).
    #[serde(default = "full_volume")]
    pub mic_volume: u32,
    /// Listen to that microphone for laughter and shouting, to suggest those
    /// moments.
    #[serde(default = "yes")]
    pub voice_highlights: bool,
    /// Keep that microphone apart from the game as well, so that captions are
    /// of the player's own words (see `ownvoice`).
    pub captions: bool,
    /// Keep what friends say on Discord as well, for captions. Only with those.
    pub captions_friends: bool,
    pub recordings_dir: PathBuf,
    /// Footage of the oldest games is deleted beyond this (stats are kept).
    pub storage_cap_gb: f32,
    /// The footage of matches older than this many days is deleted too; 0 is
    /// never.
    pub clear_after_days: u32,
    /// Executable name of the game.
    pub game_process: String,
    /// Save periodic screenshots + OCR logs for tuning detection.
    pub diagnostics: bool,
    pub diagnostics_cap_gb: f32,
    pub chunk_seconds: u32,
    pub close_to_tray: bool,
    /// In Diamond 1, compare your RS with the public leaderboard to show your
    /// Top 500 position, and save your own score from it (no personal data is
    /// sent).
    pub top500: bool,
    /// Jumping to an event (feed, timeline, Prev/Next) starts playback this
    /// many seconds before it.
    pub lead_in_s: f32,
    /// Capture/encode pipeline; applies from the next chunk.
    pub capture_engine: CaptureEngine,
    /// Record in AV1, for smaller files, where the graphics card can
    /// (Hardware engine only; H.264 takes over when it fails).
    pub av1: bool,
    /// Version of the engine default applied (1: Hardware became the
    /// default; settings saved before it move to Hardware once).
    #[serde(default)]
    pub engine_default: u32,
    /// Which games are recorded (footage and report).
    pub record_filter: RecordFilter,
    /// The modes recorded with `RecordFilter::Custom`.
    pub record_modes: Vec<String>,
    /// Launch hidden in the tray when Windows starts. On for new installs;
    /// settings saved before it existed stay off until chosen.
    #[serde(default)]
    pub start_with_windows: bool,
    /// The first-run setup has been shown (or skipped). Settings saved
    /// before it existed count as set up.
    #[serde(default = "yes")]
    pub setup_done: bool,
    /// When the game closes, make a video of the best moments of the matches
    /// played (see ui/night.js).
    pub reel_of_night: bool,
    /// How much of the PC importing videos may take.
    pub import_level: crate::crew::Level,
    /// Look for a newer release on GitHub now and then.
    #[serde(default = "yes")]
    pub check_updates: bool,
    /// Opt-in sharing of anonymized match summaries for community views (#22).
    #[serde(default)]
    pub share_data: bool,
    /// Show the lightweight non-activating corner popup after each finished public match.
    #[serde(default = "yes")]
    pub post_match_popup: bool,
    /// Place the post-match rating popup on a secondary monitor when available.
    #[serde(default)]
    pub popup_secondary_monitor: bool,
    /// Optional user-resettable random UUID for within-player anonymized analytics.
    #[serde(default)]
    pub community_cohort_id: Option<String>,
    /// Interface language preference (`None` = English, or `en`, `es`, `pt-BR`).
    #[serde(default)]
    pub language: Option<String>,
}

fn yes() -> bool {
    true
}

fn full_volume() -> u32 {
    100
}

impl Settings {
    /// The microphone to mix in, for `audio::spawn`: none unless both audio
    /// and the mic are on; an empty id is the default device.
    pub fn mic_choice(&self) -> Option<crate::audio::MicSetup> {
        (self.record_audio && self.record_mic)
            .then(|| crate::audio::MicSetup { device: self.mic_device.clone(), volume: self.mic_volume })
    }

    /// Whether to listen for reactions: only to a microphone that's recorded.
    pub fn listens(&self) -> bool {
        self.voice_highlights && self.mic_choice().is_some()
    }

    /// Whether to keep the voice by itself, for captions.
    pub fn keeps_voice(&self) -> bool {
        self.captions && self.mic_choice().is_some()
    }

    /// Whether to keep what's said on Discord, for captions.
    pub fn keeps_friends(&self) -> bool {
        self.captions && self.captions_friends && self.record_audio
    }

    /// Whether a game of this mode is recorded. An unknown mode is (the mode
    /// is often only read partway through; footage is kept until then).
    /// Private matches (scrims) go by "Private Match" whatever their ruleset,
    /// and are never ranked.
    pub fn wants_mode(&self, mode: Option<&str>, private: bool) -> bool {
        if private {
            return match self.record_filter {
                RecordFilter::All => true,
                RecordFilter::Ranked => false,
                RecordFilter::Custom => self.record_modes.iter().any(|m| m.eq_ignore_ascii_case(crate::session::PRIVATE_MATCH)),
            };
        }
        let Some(mode) = mode else { return true };
        let ranked = mode.to_ascii_lowercase().contains("rank");
        match self.record_filter {
            RecordFilter::All => true,
            RecordFilter::Ranked => ranked,
            RecordFilter::Custom => self.record_modes.iter().any(|m| m.eq_ignore_ascii_case(mode) || (ranked && m.eq_ignore_ascii_case("Ranked")) || (m.eq_ignore_ascii_case(crate::modes::ANY_LIMITED) && crate::modes::is_limited(mode))),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let videos = std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Videos"))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            player_name: String::new(),
            quality: Quality::Low,
            record_audio: true,
            record_mic: false,
            mic_device: String::new(),
            mic_device_name: String::new(),
            mic_volume: 100,
            voice_highlights: true,
            captions: false,
            captions_friends: false,
            recordings_dir: videos.join("Finals Replay"),
            storage_cap_gb: 40.0,
            clear_after_days: 0,
            game_process: DEFAULT_GAME_PROCESS.into(),
            diagnostics: true,
            diagnostics_cap_gb: 3.0,
            chunk_seconds: 120,
            close_to_tray: true,
            top500: true,
            lead_in_s: 5.0,
            capture_engine: CaptureEngine::Hardware,
            av1: false,
            engine_default: ENGINE_DEFAULT,
            record_filter: RecordFilter::All,
            record_modes: vec!["Ranked".into(), "Cashout".into()],
            start_with_windows: true,
            setup_done: false,
            reel_of_night: false,
            import_level: Default::default(),
            check_updates: true,
            share_data: false,
            post_match_popup: true,
            popup_secondary_monitor: false,
            community_cohort_id: None,
            language: None,
        }
    }
}

/// See `Settings::engine_default`.
pub const ENGINE_DEFAULT: u32 = 1;

/// THE FINALS runs as Discovery-d.exe (allow variants).
pub const DEFAULT_GAME_PROCESS: &str = "Discovery*.exe";

pub fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("VSHUB Clips")
}

/// Finals Replay's settings, the app VSHUB Clips grew out of.
fn finals_replay_settings() -> PathBuf {
    config_dir().with_file_name("FinalsReplay").join("settings.json")
}

impl Settings {
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    /// Our own settings; before there are any, a copy of Finals Replay's, so
    /// its recordings folder and player name carry over. Its file is only read.
    pub fn load() -> Self {
        Self::load_first(&[Self::path(), finals_replay_settings()])
    }

    fn load_first(paths: &[PathBuf]) -> Self {
        paths.iter().find(|p| p.exists()).map(|p| Self::load_from(p)).unwrap_or_default()
    }

    pub fn load_from(p: &Path) -> Self {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .map(|s| s.sanitized())
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let p = Self::path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::store::write_atomic(&p, serde_json::to_string_pretty(self)?.as_bytes())?;
        Ok(())
    }

    pub fn sanitized(mut self) -> Self {
        self.storage_cap_gb = self.storage_cap_gb.clamp(2.0, 10_000.0);
        self.clear_after_days = self.clear_after_days.min(3650);
        self.diagnostics_cap_gb = self.diagnostics_cap_gb.clamp(0.2, 100.0);
        self.chunk_seconds = self.chunk_seconds.clamp(30, 600);
        self.mic_volume = self.mic_volume.min(crate::audio_mix::MAX_MIC_VOLUME);
        // World Tour is now called Cashout.
        for m in &mut self.record_modes {
            if m.eq_ignore_ascii_case("World Tour") {
                *m = "Cashout".into();
            }
        }
        let mut seen = std::collections::HashSet::new();
        self.record_modes.retain(|m| seen.insert(m.to_ascii_lowercase()));
        if self.engine_default < ENGINE_DEFAULT {
            self.capture_engine = CaptureEngine::Hardware;
            self.engine_default = ENGINE_DEFAULT;
        }
        self.lead_in_s = if self.lead_in_s.is_finite() { self.lead_in_s.clamp(0.0, 30.0) } else { 5.0 };
        // v0.1 defaulted to "Discovery.exe", but the game runs as Discovery-d.exe.
        if self.game_process.trim().is_empty() || self.game_process.trim().eq_ignore_ascii_case("Discovery.exe") {
            self.game_process = DEFAULT_GAME_PROCESS.into();
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Max stays within H.264 level 5.2 (1440p120 is 1.73M macroblocks/s of
    /// its 2.07M; the encoder picks the level) and the per-hour estimate
    /// matches the UI's.
    #[test]
    fn max_quality_preset() {
        let p = Quality::Max.preset();
        assert_eq!((p.height, p.fps), (1440, 120));
        let mbs = (2560 / 16) * (1440 / 16) * p.fps;
        assert!(mbs <= 2_073_600);
        assert!((Quality::Max.gb_per_hour() - 18.1).abs() < 0.1);
        let q: Quality = serde_json::from_str("\"max\"").unwrap();
        assert_eq!(q, Quality::Max);
    }

    /// Our settings win; without any, Finals Replay's are used; without
    /// either, the defaults.
    #[test]
    fn settings_carry_over_from_finals_replay() {
        let d = std::env::temp_dir().join(format!("vshub-settings-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (ours, theirs) = (d.join("ours.json"), d.join("theirs.json"));
        let paths = [ours.clone(), theirs.clone()];
        assert_eq!(Settings::load_first(&paths).player_name, "");
        std::fs::write(&theirs, r#"{"player_name":"Old","quality":"high"}"#).unwrap();
        assert_eq!(Settings::load_first(&paths).player_name, "Old");
        std::fs::write(&ours, r#"{"player_name":"New","quality":"high"}"#).unwrap();
        assert_eq!(Settings::load_first(&paths).player_name, "New");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Nobody loses footage by updating: clearing by age starts off.
    #[test]
    fn clearing_by_age_starts_off() {
        let old: Settings = serde_json::from_str(r#"{"player_name":"Ranger","storage_cap_gb":60}"#).unwrap();
        assert_eq!((Settings::default().clear_after_days, old.sanitized().clear_after_days), (0, 0));
    }

    /// A new install shows setup and starts with Windows; settings saved
    /// before either existed skip setup and don't opt in to autostart.
    #[test]
    fn first_run_and_autostart_defaults() {
        let fresh = Settings::default();
        assert!(!fresh.setup_done);
        assert!(fresh.start_with_windows);
        let old: Settings = serde_json::from_str(r#"{"player_name":"X","quality":"low"}"#).unwrap();
        assert!(old.setup_done);
        assert!(!old.start_with_windows);
        let round: Settings = serde_json::from_str(&serde_json::to_string(&fresh).unwrap()).unwrap();
        assert!(!round.setup_done && round.start_with_windows);
        assert!(fresh.check_updates && old.check_updates);
        assert!(!fresh.reel_of_night && !old.reel_of_night, "off until it's turned on");
        assert!(!fresh.captions && !old.captions && !fresh.captions_friends && !old.captions_friends, "nothing is kept or downloaded until it's turned on");
        assert!(!Settings { captions_friends: true, ..Settings::default() }.keeps_friends() && Settings { captions: true, captions_friends: true, ..Settings::default() }.keeps_friends());
        let on = Settings { captions: true, record_mic: true, ..Settings::default() };
        assert!(on.keeps_voice() && !Settings { record_mic: false, ..on.clone() }.keeps_voice() && !Settings { record_audio: false, ..on }.keeps_voice());
    }

    /// Hardware is the default; settings saved while Standard was move to
    /// it once, and a later choice of Standard stays.
    #[test]
    fn hardware_is_the_default_engine() {
        assert_eq!(Settings::default().capture_engine, CaptureEngine::Hardware);
        let old: Settings = serde_json::from_str(r#"{"capture_engine":"standard"}"#).unwrap();
        assert_eq!(old.sanitized().capture_engine, CaptureEngine::Hardware);
        let chosen: Settings = serde_json::from_str(r#"{"capture_engine":"standard","engine_default":1}"#).unwrap();
        assert_eq!(chosen.sanitized().capture_engine, CaptureEngine::Standard);
    }

    /// AV1 is off until it's turned on, and takes less room.
    #[test]
    fn av1_is_a_choice() {
        assert!(!Settings::default().av1);
        let old: Settings = serde_json::from_str(r#"{"quality":"high"}"#).unwrap();
        assert!(!old.av1);
        let p = Quality::High.preset();
        assert_eq!((p.bitrate_in(false), p.bitrate_in(true)), (10_000_000, 7_000_000));
    }

    /// The mic is off by default (and for settings saved before it), and
    /// only records along with system audio.
    #[test]
    fn mic_follows_audio() {
        let mut s = Settings::default();
        assert!(!s.record_mic && s.mic_choice().is_none());
        let old: Settings = serde_json::from_str(r#"{"record_audio":true}"#).unwrap();
        assert!(!old.record_mic && old.mic_device.is_empty() && old.mic_volume == 100);
        s.record_mic = true;
        let dev = |s: &Settings| s.mic_choice().map(|m| m.device);
        assert_eq!(dev(&s).as_deref(), Some(""));
        s.mic_device = "{0.0.1.00000000}.{abc}".into();
        assert_eq!(dev(&s).as_deref(), Some("{0.0.1.00000000}.{abc}"));
        s.mic_volume = 500;
        let s2 = s.clone().sanitized();
        assert_eq!(s2.mic_choice().map(|m| m.volume), Some(200), "volume capped");
        s.record_audio = false;
        assert!(s.mic_choice().is_none());
    }

    #[test]
    fn record_filter_picks_modes() {
        let mut s = Settings::default();
        assert!(s.wants_mode(Some("Quick Cash"), false) && s.wants_mode(None, false) && s.wants_mode(Some("Ranked"), true));
        s.record_filter = RecordFilter::Ranked;
        assert!(s.wants_mode(Some("Ranked"), false) && !s.wants_mode(Some("Quick Cash"), false));
        assert!(s.wants_mode(None, false), "unknown mode: keep recording until it's read");
        assert!(!s.wants_mode(Some("Ranked"), true), "a scrim on the ranked ruleset isn't ranked");
        s.record_filter = RecordFilter::Custom;
        s.record_modes = vec!["Quick Cash".into()];
        assert!(s.wants_mode(Some("Quick Cash"), false) && !s.wants_mode(Some("Ranked"), false) && !s.wants_mode(Some("Bank It"), false));
        assert!(!s.wants_mode(Some("Quick Cash"), true), "private matches go by Private Match");
        s.record_modes = vec![crate::modes::ANY_LIMITED.into()];
        assert!(s.wants_mode(Some("Blast Off"), false) && !s.wants_mode(Some("Quick Cash"), false));
        s.record_modes = vec!["Private Match".into()];
        assert!(s.wants_mode(Some("Ranked"), true) && s.wants_mode(None, true) && !s.wants_mode(Some("Ranked"), false));
    }

    /// Settings saved when Cashout was World Tour pick Cashout.
    #[test]
    fn world_tour_is_cashout() {
        let s = Settings { record_modes: vec!["World Tour".into(), "Cashout".into(), "Ranked".into()], ..Settings::default() }.sanitized();
        assert_eq!(s.record_modes, vec!["Cashout", "Ranked"]);
        assert!(crate::settings::GAME_MODES.contains(&"Cashout") && !crate::settings::GAME_MODES.contains(&"World Tour"));
    }
}
