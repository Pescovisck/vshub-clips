//! Notices that a video was played under a name the app doesn't know.
//!
//! "ELIMINATED <name>" in the middle of the screen is only ever shown to who
//! did it, whatever they're called. The kill feed has that elim in the same
//! moment, with their name on the left.

use crate::session::{EventKind, Session};
use crate::text::name_similarity;
use crate::types::{Observation, OcrWord, Source};

/// The row comes up this long before or after the popup is read.
const BEFORE_MS: i64 = 1_500;
const AFTER_MS: i64 = 2_500;
const SAME: f32 = 0.7;
/// So many elims have to say so, and this share of them.
const LEAST: usize = 3;
const SHARE: f32 = 0.6;

/// The name on the left of the row that has `other` on the right.
fn left_of(o: &Observation, other: &str) -> Option<String> {
    let middle = |w: &OcrWord| w.y + w.h / 2.0;
    let words = || o.lines.iter().flat_map(|l| &l.words);
    let right = words().filter(|w| w.x + w.w > 0.93 && name_similarity(&w.text, other) >= SAME).min_by(|a, b| a.x.total_cmp(&b.x))?;
    // Between the two is the weapon; a club's tag is shorter and further left.
    words()
        .filter(|w| (middle(w) - middle(right)).abs() < 0.012 && w.x + w.w < right.x - 0.018 && w.text.chars().filter(|c| c.is_alphanumeric()).count() >= 4)
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .map(|w| w.text.clone())
}

/// The name this was played under, when it's none of `known`. `found` is what
/// was made of `reads` with a known name.
pub fn other_name(reads: &[Observation], found: &[Session], known: &[&str]) -> Option<String> {
    let mut said: Vec<String> = Vec::new();
    let popups = found.iter().flat_map(|s| &s.matches).flat_map(|m| &m.events).filter(|e| e.kind == EventKind::Elim && matches!(e.source, Source::Popup | Source::Merged));
    let mut n = 0;
    for e in popups {
        let Some(who) = e.raw_detail.as_deref().or(e.detail.as_deref()) else { continue };
        let near = reads.iter().filter(|o| o.region == "killfeed" && (e.t_ms - BEFORE_MS..=e.t_ms + AFTER_MS).contains(&o.t_ms));
        // One vote for an elim: the way its row was read most.
        let names: Vec<String> = near.filter_map(|o| left_of(o, who)).collect();
        n += usize::from(!names.is_empty());
        said.extend(most(&names));
    }
    let best = most(&said)?;
    let votes = said.iter().filter(|s| name_similarity(s, &best) >= SAME).count();
    (votes >= LEAST && votes as f32 >= SHARE * n as f32 && !known.iter().any(|k| name_similarity(k, &best) >= 0.55)).then_some(best)
}

/// The one most of the others are like, as it was read most often.
fn most(names: &[String]) -> Option<String> {
    let like = |a: &String| names.iter().filter(|b| name_similarity(a, b) >= SAME).count();
    let same = |a: &String| names.iter().filter(|b| *b == a).count();
    names.iter().max_by_key(|a| (like(a), same(a))).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrLine;

    fn row(t_ms: i64, left: &str, right: &str) -> Observation {
        let word = |text: &str, x: f32, w: f32| OcrWord { text: text.into(), x, y: 0.03, w, h: 0.016, rgb: None };
        Observation { t_ms, region: "killfeed".into(), lines: vec![OcrLine::from_words(vec![word("ABC", 0.77, 0.02), word(left, 0.80, 0.05), word(right, 0.92, 0.05)])], icons: Vec::new() }
    }

    fn played(elims: &[(i64, &str)]) -> Vec<Session> {
        let mut s = Session::new(0, "Lanternfish");
        let mut m = crate::import::blank(0, 60_000);
        m.events = elims.iter().map(|(t, who)| serde_json::from_value(serde_json::json!({ "id": 1, "t_ms": t, "kind": "elim", "detail": who, "source": "popup", "confidence": 0.8, "status": "confirmed" })).unwrap()).collect();
        s.matches.push(m);
        vec![s]
    }

    #[test]
    fn a_name_beside_your_popups_is_yours() {
        let reads = [row(1_000, "Marigold", "Copperhead"), row(9_000, "Mar1gold", "Juniper"), row(20_000, "Marigold", "Thistle"), row(30_000, "Foxglove", "Bramble")];
        let found = played(&[(1_200, "COPPERHEAD"), (8_500, "JUNIPER"), (20_400, "THISTLE")]);
        assert_eq!(other_name(&reads, &found, &["Lanternfish"]).as_deref(), Some("Marigold"));
        assert_eq!(other_name(&reads, &found, &["Lanternfish", "Marigold"]), None);
        // Twice could be chance.
        assert_eq!(other_name(&reads, &played(&[(1_200, "COPPERHEAD"), (8_500, "JUNIPER")]), &["Lanternfish"]), None);
    }
}
