//! Core library for Finals Replay.
//!
//! OCR is only the input. Everything it reads is a claim, and the logic layers
//! decide what actually happened; each layer can overrule what reached it.
//!
//! 1. **Where** (`detector::in_zone`): each kind of claim (a result, the death
//!    screen, an elim popup, the team-wipe bar, the match clock) only counts
//!    from the place and size it really appears at, measured from captures.
//!    The same words on a poster, in a tip or in rules text mean nothing.
//! 2. **Repeats** (`detector`): a claim must hold across reads where one frame
//!    can lie (a second identical killfeed row must show twice; self-elims
//!    must stay killer-less; the respawn countdown separates deaths).
//! 3. **Game state** (`session::SessionManager`): claims must fit the game.
//!    The match clock (`ClockTrack`) is ground truth: one countdown is one
//!    game, and a result followed by the HUD or a still-running clock was a
//!    misread, so the round reopens and play held meanwhile is replayed.
//!    Popups after a result are results screens, not a new game. Map and
//!    mode come from votes and from where they were read.
//! 4. **Cross-checks** (`calibrate`, `lobby`, `session::reconcile_with_killfeed`):
//!    every rebuild weighs the scoreboard (final say on counts), the killfeed
//!    (exact times and names) and screen reads against each other: one event
//!    read twice counts once, but only down to what the scoreboard shows.
//!    Derived marks are recomputed from raw reads every time, never stored.
//! 5. **Healing** (`store::upgrade_sessions`): at startup and after every save,
//!    reports made by older logic are rebuilt (`session::LOGIC_VERSION`), and
//!    mistakes that span reports are undone: a results-screen echo is folded
//!    back, a game split by a misread result is joined (clock first, then the
//!    scoreboard carrying on).
//!
//! Pure logic (testable without the game): `types`, `hud`, `text`, `detector`,
//! `session`, `calibrate`, `lobby`, `ranked`, `settings`, `store`,
//! `audio_mix`, `captions`, `card`, `clip`, `costs`, `highlights`, `idents`, `leaderboard`, `music`, `ownvoice`, `speech`, `voice`, `youtube`.
//! Windows plumbing: `av1`, `clipboard`, `clock`, `ocr`, `encoder`, `audio`, `mic`, `ears`, `capture`, `check`,
//! `game`, `diagnostics`, `engine`, `explorer`, `import`, `share`, `vod`.

pub mod accent;
pub mod align;
pub mod audio;
pub mod audio_mix;
pub mod autostart;
pub mod av1;
pub mod bucket;
pub mod browser;
pub mod calibrate;
pub mod captions;
pub mod capture;
pub mod card;
pub mod check;
pub mod cleanup;
pub mod clip;
pub mod clipboard;
pub mod clips;
pub mod clock;
pub mod community;
pub mod company;
pub mod confirm;
pub mod costs;
pub mod crew;
pub mod detector;
pub mod discord;
pub mod diagnostics;
pub mod ears;
pub mod encoder;
pub mod encoder_hw;
pub mod health;
pub mod engine;
pub mod explorer;
pub mod export;
pub mod game;
pub mod highlights;
pub mod hud;
pub mod icons;
pub mod idents;
pub mod import;
pub mod layout;
pub mod leaderboard;
pub mod loadout;
pub mod lobby;
pub mod mic;
pub mod mic_test;
pub mod logging;
pub mod modes;
pub mod mp4info;
pub mod music;
pub mod netread;
pub mod ocr;
pub mod oldfeed;
pub mod overhead;
pub mod othername;
pub mod ownrows;
pub mod ownvoice;
pub mod patches;
pub mod postmatch;
pub mod ranked;
pub mod render;
pub mod scene;
pub mod rewatch;
pub mod session;
pub mod settings;
pub mod share;
pub mod sink_tap;
pub mod speech;
pub mod store;
pub mod taught;
pub mod text;
pub mod transition;
pub mod types;
pub mod updates;
pub mod vault;
pub mod video;
pub mod vod;
pub mod voice;
pub mod weapon;
pub mod who;
pub mod youtube;
