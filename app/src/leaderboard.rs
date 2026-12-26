//! Your score on Embark's public leaderboard, saved over time.
//!
//! The leaderboard lists the top 10,000 players of a season with one score
//! each and no history, so the app keeps what it saw each time the page
//! compared the player with it (`top500` in ui/app.js; the whole board is
//! downloaded and the player found in it here, so their name isn't sent).
//! The scores are exact, where the ones read off the screen can be wrong or
//! missing. Kept in `leaderboard.json`, next to the ranked history.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 86_400_000;

/// The player's place and score at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub at_ms: i64,
    pub season: u32,
    pub place: u32,
    pub score: i32,
}

/// Adds what the board says now. The same score within a day stays one
/// point, with the newer place.
pub fn add(points: &mut Vec<Point>, p: Point) {
    match points.last_mut() {
        Some(l) if l.season == p.season && l.score == p.score && p.at_ms - l.at_ms < DAY_MS => l.place = p.place,
        Some(l) if p.at_ms < l.at_ms => {} // the clock was set back
        _ => points.push(p),
    }
}

/// By Embark name, so changing it in Settings mixes nothing up.
type File = HashMap<String, Vec<Point>>;

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

pub struct Leaderboard {
    path: PathBuf,
}

impl Leaderboard {
    pub fn new(recordings: &Path) -> Self {
        Self { path: recordings.join("leaderboard.json") }
    }

    fn load(&self) -> File {
        std::fs::read_to_string(&self.path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// Oldest first.
    pub fn points(&self, name: &str) -> Vec<Point> {
        self.load().remove(&key(name)).unwrap_or_default()
    }

    pub fn save(&self, name: &str, p: Point) -> anyhow::Result<Vec<Point>> {
        let mut f = self.load();
        let points = f.entry(key(name)).or_default();
        add(points, p);
        let points = points.clone();
        crate::store::write_atomic(&self.path, &serde_json::to_vec_pretty(&f)?)?;
        Ok(points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(at_ms: i64, place: u32, score: i32) -> Point {
        Point { at_ms, season: 12, place, score }
    }

    #[test]
    fn a_score_is_one_point_until_it_changes() {
        let mut v = Vec::new();
        add(&mut v, at(0, 900, 48_000));
        add(&mut v, at(DAY_MS / 2, 905, 48_000));
        assert_eq!(v, [at(0, 905, 48_000)]);
        add(&mut v, at(DAY_MS / 2 + 1, 880, 48_300));
        // The same score a day later says it held.
        add(&mut v, at(DAY_MS * 2, 890, 48_300));
        assert_eq!(v.len(), 3);
        add(&mut v, Point { season: 13, ..at(DAY_MS * 2 + 1, 890, 48_300) });
        assert_eq!(v.len(), 4, "a new season is a new point");
        add(&mut v, at(5, 1, 60_000));
        assert_eq!(v.len(), 4, "never out of order");
    }

    #[test]
    fn each_name_has_its_own_history() {
        let dir = std::env::temp_dir().join(format!("vshub-leaderboard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let b = Leaderboard::new(&dir);
        assert!(b.points("Ranger#1234").is_empty());
        b.save("Ranger#1234", at(1, 900, 48_000)).unwrap();
        b.save("Other#0001", at(2, 10, 70_000)).unwrap();
        assert_eq!(b.save(" ranger#1234", at(3, 850, 48_900)).unwrap().len(), 2);
        assert_eq!(b.points("Other#0001"), [at(2, 10, 70_000)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
