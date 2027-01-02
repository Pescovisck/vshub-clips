//! Shared data types passed between OCR, detector, session manager and UI.

use serde::{Deserialize, Serialize};

/// A recognised word. Coordinates are fractions (0..1) of the full game frame,
/// so rules are resolution independent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Dominant text colour (saturated, bright pixels) if the word is coloured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgb: Option<[u8; 3]>,
}

impl OcrWord {
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub words: Vec<OcrWord>,
}

impl OcrLine {
    pub fn from_words(words: Vec<OcrWord>) -> Self {
        let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        Self { text, words }
    }
    pub fn bbox(&self) -> (f32, f32, f32, f32) {
        let mut x0 = f32::MAX;
        let mut y0 = f32::MAX;
        let mut x1 = f32::MIN;
        let mut y1 = f32::MIN;
        for w in &self.words {
            x0 = x0.min(w.x);
            y0 = y0.min(w.y);
            x1 = x1.max(w.x + w.w);
            y1 = y1.max(w.y + w.h);
        }
        if self.words.is_empty() {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            (x0, y0, x1 - x0, y1 - y0)
        }
    }
    pub fn cy(&self) -> f32 {
        let (_, y, _, h) = self.bbox();
        y + h / 2.0
    }
}

/// One OCR pass over one HUD region at one instant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Observation {
    /// Wall-clock time of the frame, unix epoch milliseconds.
    pub t_ms: i64,
    pub region: String,
    pub lines: Vec<OcrLine>,
    /// The weapon icons of the kill feed's rows (that region only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub icons: Vec<crate::weapon::IconRead>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Centre-screen elimination / death popup.
    Popup,
    /// Kill feed line containing the player's name.
    Killfeed,
    /// Death / respawn screen.
    DeathScreen,
    /// Multiple sources agreed.
    Merged,
    /// Inferred from a scoreboard delta (no exact timestamp).
    Scoreboard,
    /// Added by the user.
    Manual,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndKind {
    /// Won the match / tournament final.
    Victory,
    /// Knocked out of the tournament (or lost a single match).
    Out,
    /// Advanced to the next tournament round.
    Advance,
    /// A match ended but the outcome text wasn't recognised.
    Generic,
}

/// Values read from the player's scoreboard row.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScoreRow {
    pub elims: Option<i64>,
    pub assists: Option<i64>,
    pub deaths: Option<i64>,
    pub revives: Option<i64>,
    pub combat: Option<i64>,
    pub support: Option<i64>,
    pub objective: Option<i64>,
    pub team_cash: Option<i64>,
}

impl ScoreRow {
    pub fn get(&self, stat: &str) -> Option<i64> {
        match stat {
            "elims" => self.elims,
            "assists" => self.assists,
            "deaths" => self.deaths,
            "revives" => self.revives,
            "combat" => self.combat,
            "support" => self.support,
            "objective" => self.objective,
            "team_cash" => self.team_cash,
            _ => None,
        }
    }
    pub fn set(&mut self, stat: &str, v: i64) {
        match stat {
            "elims" => self.elims = Some(v),
            "assists" => self.assists = Some(v),
            "deaths" => self.deaths = Some(v),
            "revives" => self.revives = Some(v),
            "combat" => self.combat = Some(v),
            "support" => self.support = Some(v),
            "objective" => self.objective = Some(v),
            "team_cash" => self.team_cash = Some(v),
            _ => {}
        }
    }
    /// Number of the core K/A/D/R fields present.
    pub fn core_count(&self) -> usize {
        [self.elims, self.assists, self.deaths, self.revives].iter().filter(|v| v.is_some()).count()
    }
}

/// Objective flow events read from center-screen banners.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CashoutEventKind {
    Started,
    Stolen,
    Completed,
    Doubled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CashoutEvent {
    pub t_ms: i64,
    pub kind: CashoutEventKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

/// One attacker's damage line from the death recap card ("<dmg> by <name>").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DamageSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    pub damage: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

/// Aggregated damage breakdown for one death screen.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeathRecap {
    pub t_ms: i64,
    pub total_damage: i32,
    pub attackers: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<DamageSource>,
}

/// What the detector concluded from the screen.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Signal {
    /// The in-match HUD (match timer) is visible.
    /// `clock`: the match clock in seconds, when it read at its own place.
    InMatch {
        t: i64,
        #[serde(default)]
        clock: Option<u32>,
    },
    RoundBanner { t: i64, label: String, number: Option<u8> },
    Mode { t: i64, name: String, tournament: bool },
    /// The mode named by the in-match scoreboard's heading, the game's own
    /// name for it (event modes too: "JINGLE BLAST"). Weaker than `Mode`:
    /// it only names a game no other screen named.
    ModeHeading { t: i64, name: String },
    /// The mode on the button to play again, after a match.
    ModeAgain { t: i64, name: String },
    Elim { t: i64, victim: Option<String>, source: Source, confidence: f32 },
    Death { t: i64, killer: Option<String>, source: Source, confidence: f32 },
    /// `spectating`: read while you were dead, so it may be a teammate's.
    Assist { t: i64, spectating: bool },
    Revive { t: i64 },
    Scoreboard { t: i64, row: ScoreRow },
    MatchEnd { t: i64, kind: EndKind, text: String },
    Menu { t: i64 },
    /// Any killfeed entry (all players), first time it is seen.
    /// `second`: an identical row appeared while the first was still on
    /// screen (the same player eliminated again after an instant revive).
    Kill {
        t: i64,
        killer: String,
        victim: String,
        killer_rgb: Option<[u8; 3]>,
        victim_rgb: Option<[u8; 3]>,
        #[serde(default)]
        second: bool,
    },
    /// The weapon of a `Kill` sent earlier, by its time and names: a row's
    /// icon takes several reads to be sure of. None takes it back.
    Weapon { t: i64, killer: String, victim: String, weapon: Option<String> },
    /// Where the row of a `Kill` sent earlier was on screen (left edge and
    /// middle, as fractions of the frame) a moment later, once it had left the feed.
    /// `icon`: what its icon looked like, when the app couldn't name it
    /// (`weapon::Cut` as text).
    Row { t: i64, killer: String, victim: String, at: i64, x: f32, y: f32, icon: Option<String> },
    /// Every player row read from a scoreboard.
    Roster { t: i64, rows: Vec<crate::lobby::RosterRow>, teams: Vec<crate::lobby::RosterTeam> },
    /// A player left or joined (chat box).
    Chat { t: i64, kind: crate::lobby::ChatKind, name: String },
    /// "TEAM RESPAWN IN": your whole team is down.
    OwnTeamWiped { t: i64 },
    /// The map, from the intro card or the post-match "WINNERS <MODE> / <MAP>" line.
    Map { t: i64, name: String },
    /// Final tournament placement ("2ND PLACE IN THE TOURNAMENT").
    Placement { t: i64, place: u8 },
    /// Ranked round-intro table: RS change by final placement (index 0 = 1st;
    /// None for a row that wasn't read).
    RankedTable { t: i64, table: Vec<Option<i32>>, skill: Option<String> },
    /// The post-tournament "RANK SCORE UPDATE": RS for the finishing
    /// position, the performance bonus, and the new RS (read once settled).
    RsUpdate { t: i64, base: Option<i32>, perf: Option<i32>, rs: Option<i32> },
    /// Your RS, read off your scoreboard row (ranked).
    PlayerRs { t: i64, rs: i32 },
    /// The menu's "RANK SCORE n / 2,499": RS within the current division.
    MenuRs { t: i64, within: i32 },
    /// The post-match "PERSONAL PERFORMANCE" overview: your final
    /// eliminations, revives, support and objective, and deaths worked out
    /// from its K/D where only one count fits.
    FinalStats { t: i64, row: ScoreRow },
    /// The post-match scoreboard tab: every player's final row (yours marked
    /// own), read cell by cell.
    FinalBoard { t: i64, rows: Vec<crate::lobby::RosterRow> },
    /// Map variant ("Suspended Structures", "Moving Platforms") and weather ("Fog", "Sandstorm").
    MapModifier { t: i64, variant: Option<String>, weather: Option<String> },
    /// Cashout objective banner ("CASHOUT STARTED", "CASHOUT STOLEN", etc.).
    Cashout { t: i64, kind: CashoutEventKind, team: Option<String> },
    /// Active world event banner ("LOW GRAVITY", "METEOR SHOWERS", etc.).
    WorldEvent { t: i64, name: String },
    /// Weapon read directly from the player's HUD/loadout (eliminates 0-elim round bias).
    EquippedWeapon { t: i64, weapon: String },
    /// Full loadout observed on pre-match, respawn, or reserve loadout screens (EN/PT-BR/ES).
    Loadout { t: i64, weapon: Option<String>, specialization: Option<String>, gadgets: Vec<String> },
    /// Parsed damage lines from the death recap card.
    DeathRecap { t: i64, total_damage: i32, attackers: u8, sources: Vec<DamageSource> },
    /// Headshot marker detected on a `Kill` row sent earlier.
    Headshot { t: i64, killer: String, victim: String },
}

impl Signal {
    pub fn t(&self) -> i64 {
        match self {
            Signal::InMatch { t, .. }
            | Signal::RoundBanner { t, .. }
            | Signal::Mode { t, .. }
            | Signal::ModeHeading { t, .. }
            | Signal::ModeAgain { t, .. }
            | Signal::Elim { t, .. }
            | Signal::Death { t, .. }
            | Signal::Assist { t, .. }
            | Signal::Revive { t }
            | Signal::Scoreboard { t, .. }
            | Signal::MatchEnd { t, .. }
            | Signal::Menu { t }
            | Signal::Kill { t, .. }
            | Signal::Weapon { t, .. }
            | Signal::Row { t, .. }
            | Signal::Roster { t, .. }
            | Signal::Chat { t, .. }
            | Signal::OwnTeamWiped { t }
            | Signal::Map { t, .. }
            | Signal::Placement { t, .. }
            | Signal::RankedTable { t, .. }
            | Signal::RsUpdate { t, .. }
            | Signal::PlayerRs { t, .. }
            | Signal::MenuRs { t, .. }
            | Signal::FinalStats { t, .. }
            | Signal::FinalBoard { t, .. }
            | Signal::MapModifier { t, .. }
            | Signal::Cashout { t, .. }
            | Signal::WorldEvent { t, .. }
            | Signal::EquippedWeapon { t, .. }
            | Signal::Loadout { t, .. }
            | Signal::DeathRecap { t, .. }
            | Signal::Headshot { t, .. } => *t,
        }
    }
}
