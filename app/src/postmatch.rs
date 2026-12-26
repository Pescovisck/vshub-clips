//! Work done on a game's footage after it ends, never mid-game: line deaths up
//! with the death banner (see `align`), keep the map's colour for the games
//! list, and read a ranked game's results screens again when
//! the live reads missed them. Runs once per report (versioned), in the background
//! while you're in menus, or when you open a game page that hasn't had it.

use crate::align::{ALIGN_VERSION, FrameView, Reader, align_deaths};
use crate::session::{EventKind, Session};
use crate::types::Signal;
use crate::store::Store;
use anyhow::Result;
use std::collections::HashMap;
use std::path::PathBuf;

/// Bump when the loading-screen grab changes, so older reports are re-checked.
pub const ART_VERSION: u32 = 2;
/// The loading screen shows for a while before the match timer appears.
const ART_LOOK_BACK_MS: i64 = 110_000;
const ART_STEP_MS: i64 = 2_000;

/// The loading screen: a solid block of the map's colour across the top
/// third (red for Fangwai City, lilac for Nozomi Citadel...), the map name on
/// its left, and the map's promo picture below. Returns the block colour.
fn loading_screen_colour(f: &FrameView) -> Option<[u8; 3]> {
    block_colour(f.w, f.h, |x, y| f.rgb(x, y))
}

fn block_colour(w: usize, h: usize, rgb: impl Fn(usize, usize) -> Option<(f32, f32, f32)>) -> Option<[u8; 3]> {
    // A menu: places are of the 16:9 reference, in the game's menu box.
    let g = menu_geometry(w, h);
    let row = |fy: f32, x0: f32, x1: f32| -> Vec<(f32, f32, f32)> {
        let (p, q) = (g.point([x0, fy], None), g.point([x1, fy], None));
        let y = ((h as f32 * p[1]) as usize).min(h.saturating_sub(1));
        let (a, b) = ((w as f32 * p[0]).max(0.0) as usize, ((w as f32 * q[0]) as usize).min(w));
        (a..b).step_by(6).filter_map(|x| rgb(x, y)).collect()
    };
    // Above and below the map's title (long names like LAS VEGAS STADIUM
    // run across most of the block), clear of the logo and the info line.
    let mut block = row(0.04, 0.30, 0.85);
    block.extend(row(0.315, 0.45, 0.90));
    let below = row(0.50, 0.35, 0.90);
    if block.is_empty() || below.is_empty() {
        return None;
    }
    let n = block.len() as f32;
    let mean = block.iter().fold((0.0, 0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n, a.2 + p.2 / n));
    let dist = |p: &(f32, f32, f32)| ((p.0 - mean.0).powi(2) + (p.1 - mean.1).powi(2) + (p.2 - mean.2).powi(2)).sqrt();
    let uniform = block.iter().filter(|p| dist(p) < 28.0).count() as f32 / n;
    let (mx, mn) = (mean.0.max(mean.1).max(mean.2), mean.0.min(mean.1).min(mean.2));
    let saturated = mx > 90.0 && (mx - mn) / mx > 0.3;
    let differs = below.iter().filter(|p| dist(p) > 60.0).count() as f32 / below.len() as f32;
    if std::env::var("FR_ART_DEBUG").is_ok() {
        eprintln!("ART uniform={uniform:.2} differs={differs:.2} mean={:.0},{:.0},{:.0}", mean.0, mean.1, mean.2);
    }
    (uniform > 0.92 && saturated && differs > 0.7).then(|| [mean.0, mean.1, mean.2].map(|c| c.round().clamp(0.0, 255.0) as u8))
}

/// Loading screens seen live. Recording pauses in the menus and can start
/// again after the loading screen has gone, so the footage may not have it.
#[derive(Default)]
pub struct Stills(Vec<Still>);

struct Still {
    first_ms: i64,
    last_ms: i64,
    rgb: [u8; 3],
}

/// Frames this close together show the same loading screen.
const SAME_SCREEN_MS: i64 = 15_000;
/// It has faded in fully by now.
const FADED_IN_MS: i64 = 2_500;
/// More rounds than a tournament has.
const MAX_STILLS: usize = 6;

impl Stills {
    /// Keeps the frame if it is a loading screen that hasn't been kept yet.
    pub fn look(&mut self, t_ms: i64, img: &crate::ocr::Image) {
        let (w, h) = (img.width as usize, img.height as usize);
        let at = |x: usize, y: usize| {
            let o = (y * w + x) * 4;
            img.bgra.get(o..o + 3).map(|p| (p[2] as f32, p[1] as f32, p[0] as f32))
        };
        let Some(rgb) = block_colour(w, h, at) else { return };
        if let Some(s) = self.0.last_mut().filter(|s| t_ms - s.last_ms < SAME_SCREEN_MS) {
            s.last_ms = t_ms;
            // Until it has faded in, a later frame is a better one.
            if t_ms - s.first_ms <= FADED_IN_MS + 1_500 {
                s.rgb = rgb;
            }
            return;
        }
        if self.0.len() == MAX_STILLS {
            self.0.remove(0);
        }
        self.0.push(Still { first_ms: t_ms, last_ms: t_ms, rgb });
    }

    /// The loading screen of each map in this game, one per map.
    fn of(&self, s: &Session) -> Vec<(String, &Still)> {
        let mut out: Vec<(String, &Still)> = Vec::new();
        let mut prev_end = i64::MIN;
        for m in &s.matches {
            let from = (m.started_ms - ART_LOOK_BACK_MS).max(prev_end);
            prev_end = m.ended_ms.unwrap_or(m.started_ms);
            let Some(map) = m.map.clone().or_else(|| s.map.clone()) else { continue };
            if out.iter().any(|(x, _)| *x == map) {
                continue;
            }
            if let Some(still) = self.0.iter().rev().find(|x| (from..m.started_ms).contains(&x.first_ms)) {
                out.push((map, still));
            }
        }
        out
    }

    /// Saves the colours of this game's maps.
    pub fn save(&mut self, store: &Store, s: &Session) {
        for (map, x) in self.of(s) {
            match save_colour(store, &map, x.rgb) {
                Ok(()) => log::info!("map colour: {map} seen live ({:?})", x.rgb),
                Err(e) => log::warn!("map colour: {e:#}"),
            }
        }
        self.forget(s);
    }

    /// Drops this game's stills. One seen after its last round began belongs
    /// to the next game, whose loading screen can come up first.
    pub fn forget(&mut self, s: &Session) {
        let last = s.matches.last().map_or(s.started_ms, |m| m.started_ms);
        self.0.retain(|x| x.first_ms > last);
    }
}

fn menu_geometry(w: usize, h: usize) -> crate::layout::Geometry {
    crate::layout::Geometry::new(&crate::layout::for_frame(crate::layout::current(), w as u32, h as u32), w as u32, h as u32)
}

/// Folder name for a map ("SYS$HORIZON" keeps its $; path separators go).
pub fn map_dir_name(map: &str) -> String {
    map.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect::<String>().trim().to_string()
}

/// The loading screen's block colour for each map of the game.
fn grab_colours(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &dyn Fn() -> bool) -> Result<Vec<(String, [u8; 3])>> {
    let chunks: Vec<_> = s.chunks.iter().map(|c| (c.clone(), chunk_path(&c.file))).filter(|(_, p)| p.exists()).collect();
    let mut out: Vec<(String, [u8; 3])> = Vec::new();
    let mut prev_end = i64::MIN;
    for m in &s.matches {
        let Some(map) = m.map.clone().or_else(|| s.map.clone()) else { continue };
        let (from, to) = ((m.started_ms - ART_LOOK_BACK_MS).max(prev_end), m.started_ms);
        prev_end = m.ended_ms.unwrap_or(m.started_ms);
        if out.iter().any(|(mm, ..)| *mm == map) {
            continue; // one per map per game
        }
        // Sample every couple of seconds for the red block.
        let mut hits: Vec<i64> = Vec::new();
        let mut t = from;
        while t < to {
            if stop() {
                anyhow::bail!("stopped: a game started");
            }
            if let Some((c, p)) = chunks.iter().find(|(c, _)| c.start_ms <= t && c.end_ms > t) {
                if let Ok(r) = Reader::open(p) {
                    // One reader per chunk visit: walk this chunk's part of the window.
                    let mut tt = t;
                    while tt < to.min(c.end_ms) {
                        if stop() {
                            anyhow::bail!("stopped: a game started");
                        }
                        if let Some(Some(_)) = frame_at(&r, tt - c.start_ms, |f| loading_screen_colour(f)) {
                            hits.push(tt);
                        }
                        tt += ART_STEP_MS;
                    }
                    t = tt;
                    continue;
                }
            }
            t += ART_STEP_MS;
        }
        let (Some(&first), Some(&last)) = (hits.first(), hits.last()) else { continue };
        // A couple of seconds in, once it has faded in fully.
        let at = (first + 2_500).min(last);
        let Some((c, p)) = chunks.iter().find(|(c, _)| c.start_ms <= at && c.end_ms > at) else { continue };
        let Ok(r) = Reader::open(p) else { continue };
        if let Some(Some(rgb)) = frame_at(&r, at - c.start_ms, loading_screen_colour) {
            log::info!("map colour: {map} from {} ({rgb:?})", s.id);
            out.push((map, rgb));
        }
    }
    Ok(out)
}

/// What `look` makes of the first frame at or after `rel_ms` in this file.
fn frame_at<R>(r: &Reader, rel_ms: i64, look: impl Fn(&FrameView) -> R) -> Option<R> {
    r.seek(rel_ms - 50).ok()?;
    for _ in 0..400 {
        match r.next_with(|f| f.w) {
            Ok(Some((ts, _))) if ts + 20 < rel_ms => continue,
            Ok(Some(_)) => break,
            _ => return None,
        }
    }
    // The frame just passed the target; read the next one with `look`.
    match r.next_with(&look) {
        Ok(Some((_, v))) => v,
        _ => None,
    }
}

/// Keeps a map's own colour, for the games list. The loading screen itself
/// isn't kept: it has the game's interface on it.
fn save_colour(store: &Store, map: &str, rgb: [u8; 3]) -> Result<()> {
    let dir = store.maps_dir().join(map_dir_name(map));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("colour.json"), serde_json::to_vec(&rgb)?)?;
    Ok(())
}

/// Is the game's footage all on disk (the chunk after the end is written)?
fn footage_ready(store: &Store, s: &Session) -> bool {
    let end = s.ended_ms.unwrap_or(i64::MAX);
    let last_death = s.matches.iter().flat_map(|m| m.events.iter()).filter(|e| e.kind == EventKind::Death).map(|e| e.t_ms).max().unwrap_or(0);
    let footage_end = s.chunks.iter().filter(|c| store.chunk_path(&c.file).exists()).map(|c| c.end_ms).max().unwrap_or(0);
    footage_end >= last_death + 3_000 && (footage_end >= end || crate::clock::now_ms() - end > 10 * 60_000)
}

/// Does this report still need post-match work?
pub fn pending(s: &Session) -> bool {
    !s.footage_deleted && !s.chunks.is_empty() && s.ended_ms.is_some() && (s.aligned < ALIGN_VERSION || s.art < ART_VERSION || (s.results < RESULTS_VERSION && results_missing(s)))
}

/// Bump when the footage read of the results screens changes.
pub const RESULTS_VERSION: u32 = 1;
/// The results screens follow the last round's end; a frame a second.
const RESULTS_STEP_MS: i64 = 1_000;
const RESULTS_SPAN_MS: i64 = 3 * 60_000;
const RESULTS_LOOK_BACK_MS: i64 = 3 * 60_000;

/// A ranked game with no placement or RS update read: they're on the
/// results screens at the end of the footage.
fn results_missing(s: &Session) -> bool {
    s.ranked.as_ref().is_some_and(|r| r.placement_read.is_none() || (r.rs_after_read.is_none() && r.base_read.is_none()))
}

/// Read the results screens off the footage: from the last round's end to
/// the end of the footage, the full frame as the live reader does.
pub fn read_results(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let chunks: Vec<_> = s.chunks.iter().map(|c| (c.clone(), chunk_path(&c.file))).filter(|(_, p)| p.exists()).collect();
    // The round's end is sometimes only caught on a later summary screen, so
    // start a while before it (never before the last round began).
    let end = s.matches.last().and_then(|m| m.ended_ms).into_iter().chain(s.ended_ms).max().unwrap_or(s.started_ms);
    let from = (end - RESULTS_LOOK_BACK_MS).max(s.matches.last().map(|m| m.started_ms).unwrap_or(s.started_ms));
    let to = chunks.iter().map(|(c, _)| c.end_ms).max().unwrap_or(from).min(end + RESULTS_SPAN_MS);
    let prof = crate::hud::HudProfile::default_profile();
    let ocr = crate::ocr::Ocr::new()?;
    let (name, def) = crate::ocr::region_order(&prof).into_iter().find(|(n, _)| n == "full").ok_or_else(|| anyhow::anyhow!("no full region"))?;
    let mut det = crate::detector::Detector::new(prof.clone(), &s.player_name);
    let mut out = Vec::new();
    let mut t = from;
    while t < to {
        let Some((c, p)) = chunks.iter().find(|(c, _)| c.start_ms <= t && c.end_ms > t) else {
            t += RESULTS_STEP_MS;
            continue;
        };
        let Ok(r) = Reader::open(p) else {
            t = c.end_ms;
            continue;
        };
        while t < to.min(c.end_ms) {
            if stop() {
                anyhow::bail!("stopped: a game started");
            }
            if let Some(Some((px, w, h))) = frame_at(&r, t - c.start_ms, |f| Some((f.to_bgra(), f.w, f.h))) {
                // Read as the live reader does: the reference 16:9 1080p frame.
                let raw = std::sync::Arc::new(crate::ocr::Image { width: w as u32, height: h as u32, bgra: px });
                let img = crate::ocr::prepare(&raw, &crate::layout::current());
                let lines = crate::ocr::recognize_region(&ocr, &prof, &name, &def, &img)?;
                let sigs = det.feed(&crate::types::Observation { t_ms: t, region: name.clone(), lines, icons: Vec::new() });
                out.extend(sigs.into_iter().filter(|s| matches!(s, Signal::Placement { .. } | Signal::RsUpdate { .. } | Signal::FinalStats { .. })));
            }
            t += RESULTS_STEP_MS;
        }
    }
    out.extend(det.flush(i64::MAX).into_iter().filter(|s| matches!(s, Signal::Placement { .. } | Signal::RsUpdate { .. } | Signal::FinalStats { .. })));
    Ok(out)
}

/// What the results screens said, onto the report.
fn apply_results(s: &mut Session, sigs: &[Signal]) -> bool {
    let before = s.ranked.clone();
    for sig in sigs {
        match sig {
            Signal::Placement { place, .. } if s.ranked.as_ref().is_some_and(|r| r.placement_read.is_none()) => crate::session::apply_placement(s, *place),
            Signal::RsUpdate { .. } => {
                crate::session::apply_rs_update(s, sig);
            }
            Signal::FinalStats { .. } if !s.matches.iter().any(|m| m.scoreboards.iter().any(|x| x.final_screen)) => {
                crate::session::apply_final(s, sig);
            }
            _ => {}
        }
    }
    s.ranked != before
}

/// Reports being worked on right now. The background pass and a game page
/// opened right after the match both ask for the work; one of them does it.
static BUSY: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Holds one report's place in `BUSY`.
pub(crate) struct Claim(String);

impl Claim {
    pub(crate) fn take(id: &str) -> Option<Claim> {
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if busy.iter().any(|b| b == id) {
            return None;
        }
        busy.push(id.to_string());
        Some(Claim(id.to_string()))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        BUSY.lock().unwrap_or_else(|e| e.into_inner()).retain(|b| *b != self.0);
    }
}

/// Do the post-match work for one report. Returns the updated report when
/// event times changed (so an open page can refresh), None otherwise, also
/// while someone else is already doing it.
pub fn run(store: &Store, id: &str, stop: &dyn Fn() -> bool) -> Result<Option<Session>> {
    let Some(_claim) = Claim::take(id) else { return Ok(None) };
    let s = store.load_session(id)?;
    if !pending(&s) || !footage_ready(store, &s) {
        return Ok(None);
    }
    let chunk_path = |f: &str| store.chunk_path(f);
    let mut moves: HashMap<u32, (i64, i64)> = HashMap::new();
    let mut aligned = s.aligned;
    if s.aligned < ALIGN_VERSION {
        let mut work = s.clone();
        let n = align_deaths(&mut work, &chunk_path, stop)?;
        let before: HashMap<u32, i64> = s.matches.iter().flat_map(|m| m.events.iter()).map(|e| (e.id, e.t_ms)).collect();
        for e in work.matches.iter().flat_map(|m| m.events.iter()) {
            if let Some(&t0) = before.get(&e.id) {
                if t0 != e.t_ms {
                    moves.insert(e.id, (t0, e.t_ms));
                }
            }
        }
        log::info!("post-match {id}: {n} deaths aligned");
        aligned = ALIGN_VERSION;
    }
    let mut results: Option<Vec<Signal>> = None;
    if s.results < RESULTS_VERSION && results_missing(&s) {
        let sigs = read_results(&s, &chunk_path, stop)?;
        log::info!("post-match {id}: {} results-screen reads from the footage", sigs.len());
        results = Some(sigs);
    }
    let mut art = s.art;
    if s.art < ART_VERSION {
        for (map, rgb) in grab_colours(&s, &chunk_path, stop)? {
            if let Err(e) = save_colour(store, &map, rgb) {
                log::warn!("map colour: {e:#}");
            }
        }
        art = ART_VERSION;
    }
    // Apply to the report as it is now (it may have been edited meanwhile).
    let mut cur = store.load_session(id)?;
    for m in &mut cur.matches {
        for e in &mut m.events {
            if let Some(&(t0, t1)) = moves.get(&e.id) {
                if e.t_ms == t0 {
                    e.t_ms = t1;
                }
            }
        }
        m.events.sort_by_key(|e| e.t_ms);
    }
    cur.aligned = aligned;
    cur.art = art;
    let mut changed = !moves.is_empty();
    if let Some(sigs) = results {
        cur.results = RESULTS_VERSION;
        changed |= apply_results(&mut cur, &sigs);
    }
    if changed {
        cur.recompute();
    }
    store.save_session(&cur)?;
    if changed && cur.ranked.is_some() {
        store.heal_ranked();
        cur = store.load_session(id)?;
    }
    Ok(changed.then_some(cur))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::Image;
    use crate::session::Stats;

    #[test]
    fn one_pass_per_report_at_a_time() {
        let first = Claim::take("2026-12-25_test").expect("free");
        assert!(Claim::take("2026-12-25_test").is_none(), "already being worked on");
        assert!(Claim::take("2026-12-25_other").is_some(), "another report can go on");
        drop(first);
        assert!(Claim::take("2026-12-25_test").is_some(), "free again");
    }

    /// A 1080p frame: a red block over a picture, or a plain dark menu.
    fn frame(loading: bool, shade: u8) -> Image {
        let (w, h) = (1920usize, 1080usize);
        let mut bgra = vec![20u8; w * h * 4];
        if loading {
            for px in bgra[..w * 400 * 4].chunks_exact_mut(4) {
                px.copy_from_slice(&[68, 23, shade, 255]);
            }
        }
        Image { width: w as u32, height: h as u32, bgra }
    }

    fn game(rounds: &[(i64, &str)]) -> Session {
        let mut s = Session::new(0, "P");
        for &(started_ms, map) in rounds {
            let m = serde_json::json!({ "index": 1, "label": "Round", "started_ms": started_ms, "ended_ms": started_ms + 60_000, "end_kind": null, "end_text": null, "events": [], "scoreboards": [], "stats": Stats::default(), "map": map });
            s.matches.push(serde_json::from_value(m).unwrap());
        }
        s
    }

    #[test]
    fn loading_screens_are_kept_for_their_map() {
        let mut k = Stills::default();
        k.look(10_000, &frame(false, 0));
        assert!(k.0.is_empty());
        // Fading in, faded in, and much later: the second is kept.
        for (t, shade) in [(20_000, 150), (23_000, 186), (30_000, 200)] {
            k.look(t, &frame(true, shade));
        }
        k.look(130_000, &frame(true, 210)); // round 2
        k.look(260_000, &frame(true, 220)); // the next game's
        let s = game(&[(40_000, "Seoul"), (150_000, "Bernal")]);
        let got: Vec<_> = k.of(&s).into_iter().map(|(m, x)| (m, x.rgb[0])).collect();
        assert_eq!(got, [("Seoul".to_string(), 186), ("Bernal".to_string(), 210)]);
        // Same map again: one picture is enough. No map read: none.
        assert_eq!(k.of(&game(&[(40_000, "Seoul"), (150_000, "Seoul")])).len(), 1);
        k.forget(&s);
        assert_eq!(k.0.iter().map(|x| x.first_ms).collect::<Vec<_>>(), [260_000]);
    }

    #[test]
    fn a_map_keeps_its_colour_and_only_shows_clean_pictures() {
        let root = std::env::temp_dir().join(format!("vshub-art-{}", std::process::id()));
        let store = Store::new(&root).unwrap();
        let mut k = Stills::default();
        k.look(20_000, &frame(true, 186));
        k.save(&store, &game(&[(40_000, "Seoul")]));
        let dir = store.maps_dir().join("Seoul");
        // A loading screen kept by an earlier version.
        std::fs::write(dir.join("2026-12-24_19-00-00.jpg"), b"x").unwrap();
        let art = store.map_art();
        assert_eq!((art["Seoul"].images.len(), art["Seoul"].colour), (0, Some([186, 23, 68])));
        std::fs::create_dir_all(dir.join("pictures")).unwrap();
        for f in ["day.png", "night.JPG", "sources.txt"] {
            std::fs::write(dir.join("pictures").join(f), b"x").unwrap();
        }
        assert_eq!(store.map_art()["Seoul"].images.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The app comes with a picture of every map it can recognise.
    #[test]
    fn every_map_comes_with_a_picture() {
        let profile: serde_json::Value = serde_json::from_str(include_str!("../assets/hud_profile.json")).unwrap();
        let ui = include_str!("../../ui/app.js");
        let pictures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/img/maps");
        let maps = profile["rules"]["maps"].as_array().unwrap();
        assert!(!maps.is_empty());
        for map in maps.iter().map(|m| m.as_str().unwrap()) {
            let file = ui.split_once(&format!("\"{map}\": \"img/maps/")).unwrap_or_else(|| panic!("{map} has no picture in app.js")).1.split('"').next().unwrap();
            assert!(pictures.join(file).is_file(), "{map}: {file} is missing");
        }
    }
}
