//! What a video from outside this app is: a full match, which goes with your
//! other matches and into your stats, or a clip, which is only for highlights.

use serde::{Deserialize, Serialize};

use crate::import::CLIP_MS;
use crate::session::{EventKind, EventStatus, Session};
use crate::types::EndKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bucket {
    Match,
    Clip,
}

/// What it was told by, for the player to see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sign {
    /// How the match ended.
    Result,
    Scoreboard,
    /// The match clock, running on for minutes.
    Clock,
    /// Too short for a match.
    Short,
    /// Nothing of a whole match in it.
    NoMatch,
    /// The clock jumps about: pieces put together.
    Pieces,
}

/// This much of the match clock is play, not a glimpse of it.
const CLOCK_MS: i64 = 120_000;
/// A tournament starts its clock again a few times. Pieces do it all the time.
const JUMPS: usize = 4;
const JUMP_EVERY_MS: i64 = 120_000;
/// Rows of your own in the kill feed, over what the scoreboard said: that many
/// aren't misread, the scoreboard lost a digit (19 read as 9).
const LOST_DIGIT: i64 = 4;

/// What says that this is a match, seen for long enough to be one.
fn signs(s: &Session) -> Vec<Sign> {
    let long = s.ended_ms.is_some_and(|e| e - s.started_ms > CLIP_MS);
    let marks = &s.clock_marks;
    let mut out = Vec::new();
    if !long || pieces(s) {
        return out;
    }
    if s.result.is_some_and(|r| r != EndKind::Generic) {
        out.push(Sign::Result);
    }
    if s.matches.iter().any(|m| !m.scoreboards.is_empty()) {
        out.push(Sign::Scoreboard);
    }
    if marks.last().zip(marks.first()).is_some_and(|(b, a)| b.0 - a.0 >= CLOCK_MS) {
        out.push(Sign::Clock);
    }
    out
}

fn pieces(s: &Session) -> bool {
    let up = s.clock_marks.windows(2).filter(|w| w[1].1 > w[0].1 + 5).count();
    let ran = s.clock_marks.last().zip(s.clock_marks.first()).map_or(0, |(b, a)| b.0 - a.0);
    up >= JUMPS && up as i64 * JUMP_EVERY_MS > ran
}

pub fn is_match(s: &Session) -> bool {
    !signs(s).is_empty()
}

/// Where a video of this length goes, with these reports read from it.
pub fn sort(length_ms: i64, found: &[Session]) -> (Bucket, Vec<Sign>) {
    if length_ms <= CLIP_MS {
        return (Bucket::Clip, vec![Sign::Short]);
    }
    match found.iter().map(signs).max_by_key(Vec::len) {
        Some(v) if !v.is_empty() => (Bucket::Match, v),
        _ if found.iter().any(pieces) => (Bucket::Clip, vec![Sign::Pieces]),
        _ => (Bucket::Clip, vec![Sign::NoMatch]),
    }
}

/// What the player said about a match read from a video.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<End>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Won,
    Lost,
    /// The video stops before the end, or starts late: it's no measure of you.
    Cut,
}

impl Said {
    /// Puts it in the report.
    pub fn apply(&self, s: &mut Session) {
        if let Some(m) = &self.mode {
            s.mode = Some(m.clone());
            s.tournament = crate::modes::is_tournament(m);
        }
        // An event's only map is surer than what was read off the screen.
        let only = self.mode.as_deref().and_then(crate::modes::only_map).map(String::from);
        if let Some(map) = self.map.as_ref().or(only.as_ref()) {
            // A tournament can go on somewhere else.
            let was = std::mem::replace(&mut s.map, Some(map.clone()));
            for m in s.matches.iter_mut().filter(|m| m.map.is_none() || m.map == was) {
                m.map = Some(map.clone());
            }
        }
        match self.end {
            Some(End::Won) => s.result = Some(EndKind::Victory),
            Some(End::Lost) => s.result = Some(EndKind::Out),
            Some(End::Cut) => s.result = None,
            None => {}
        }
        if let (Some(End::Won | End::Lost | End::Cut), Some(m)) = (self.end, s.matches.last_mut()) {
            m.end_kind = s.result;
            m.end_text = None;
        }
    }
}

/// Counts your elims and deaths again where the scoreboard didn't say, or lost
/// a digit. Elsewhere its numbers stand.
pub fn tally(s: &mut Session) {
    for m in &mut s.matches {
        let count = |kind| m.events.iter().filter(|e| e.kind == kind && matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified)).count() as i64;
        let (elims, deaths) = (count(EventKind::Elim), count(EventKind::Death));
        let sure = m.events.iter().filter(|e| e.kind == EventKind::Elim && e.status == EventStatus::Confirmed).count() as i64;
        let was = (m.stats.elims, m.stats.deaths);
        if !m.stats.calibrated {
            (m.stats.elims, m.stats.deaths) = (elims, deaths);
        } else if s.settled && sure >= m.stats.elims + LOST_DIGIT {
            m.stats.elims = sure;
        }
        s.totals.elims += m.stats.elims - was.0;
        s.totals.deaths += m.stats.deaths - was.1;
    }
}

/// Two times are of the same match: most of the shorter one is in the other.
pub fn same_time(a: (i64, i64), b: (i64, i64)) -> bool {
    let both = a.1.min(b.1) - a.0.max(b.0);
    both * 2 > (a.1 - a.0).min(b.1 - b.0).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::blank;

    const MIN: i64 = 60_000;

    fn game(minutes: i64, result: Option<EndKind>, clock: &[(i64, u32)]) -> Session {
        let mut s = Session::new(0, "ME");
        s.ended_ms = Some(minutes * MIN);
        s.result = result;
        s.clock_marks = clock.to_vec();
        s.matches.push(blank(0, minutes * MIN));
        s
    }

    #[test]
    fn a_match_shows_that_it_is_one() {
        let clock = [(0, 600), (MIN, 540), (5 * MIN, 300)];
        assert_eq!(sort(11 * MIN, &[game(10, Some(EndKind::Victory), &clock)]), (Bucket::Match, vec![Sign::Result, Sign::Clock]));
        // Cut off before the end, it still is.
        assert_eq!(sort(11 * MIN, &[game(10, None, &clock)]), (Bucket::Match, vec![Sign::Clock]));
        // Up to three minutes it's a clip, whatever it shows.
        assert_eq!(sort(CLIP_MS, &[game(3, Some(EndKind::Victory), &clock)]).0, Bucket::Clip);
        // A long video of something else.
        assert_eq!(sort(20 * MIN, &[]), (Bucket::Clip, vec![Sign::NoMatch]));
        assert_eq!(sort(20 * MIN, &[game(20, None, &[(0, 30)])]), (Bucket::Clip, vec![Sign::NoMatch]));
        // One end screen at the end of a long video isn't a match.
        assert_eq!(sort(20 * MIN, &[game(1, Some(EndKind::Victory), &[])]).0, Bucket::Clip);
    }

    #[test]
    fn clips_put_together_are_no_match() {
        let jumps: Vec<(i64, u32)> = (0..12).map(|i| (i * 30_000, if i % 2 == 0 { 100 } else { 400 })).collect();
        assert_eq!(sort(6 * MIN, &[game(6, Some(EndKind::Victory), &jumps)]), (Bucket::Clip, vec![Sign::Pieces]));
        // Two rounds of a tournament, with their intros: 4 in 18.5 minutes.
        let rounds: Vec<(i64, u32)> = (0..38).map(|i| (i * 30_000, if i % 9 == 0 { 700 } else { 600 - i as u32 })).collect();
        assert_eq!(sort(19 * MIN, &[game(19, Some(EndKind::Out), &rounds)]).0, Bucket::Match);
    }

    #[test]
    fn what_the_player_says_wins() {
        let mut s = game(10, None, &[]);
        Said { mode: Some("Power Shift".into()), map: Some("Seoul".into()), end: Some(End::Won) }.apply(&mut s);
        assert_eq!((s.mode.as_deref(), s.map.as_deref(), s.result), (Some("Power Shift"), Some("Seoul"), Some(EndKind::Victory)));
        assert_eq!((s.matches[0].map.as_deref(), s.matches[0].end_kind), (Some("Seoul"), Some(EndKind::Victory)));
        Said { mode: Some("Heavy Hitters".into()), ..Default::default() }.apply(&mut s);
        assert_eq!((s.map.as_deref(), s.matches[0].map.as_deref()), (Some("Pop Drop Stadium"), Some("Pop Drop Stadium")), "it was only ever on one map");
        Said { end: Some(End::Cut), ..Default::default() }.apply(&mut s);
        assert_eq!((s.mode.as_deref(), s.result), (Some("Heavy Hitters"), None));
    }

    #[test]
    fn the_scoreboard_counts_unless_it_lost_a_digit() {
        let with = |board: Option<i64>, n: usize| {
            let mut s = game(10, None, &[]);
            s.settled = true;
            let e = serde_json::json!({"id": 1, "t_ms": 5, "kind": "elim", "detail": null, "source": "killfeed", "confidence": 1.0, "status": "confirmed"});
            s.matches[0].events = vec![serde_json::from_value(e).unwrap(); n];
            (s.matches[0].stats.calibrated, s.matches[0].stats.elims) = (board.is_some(), board.unwrap_or(1));
            s.totals.elims = s.matches[0].stats.elims;
            tally(&mut s);
            assert_eq!(s.totals.elims, s.matches[0].stats.elims);
            s.totals.elims
        };
        assert_eq!((with(Some(20), 21), with(Some(20), 14), with(Some(9), 18), with(None, 6)), (20, 20, 18, 6));
    }

    #[test]
    fn the_same_match_twice() {
        assert!(same_time((0, 600), (50, 640)));
        assert!(same_time((0, 600), (200, 400)));
        assert!(!same_time((0, 600), (500, 1100)));
        assert!(!same_time((0, 600), (700, 900)));
    }
}
