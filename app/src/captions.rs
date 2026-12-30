//! What's said in a clip as lines to read, and which of them shows when. Pure
//! logic: `speech` hears the words and `render` draws the lines, which arrive
//! as pictures like everything else on a video.

use serde::{Deserialize, Serialize};

use crate::scene::Rect;

/// A word (with the marks around it), in ms.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub from: i64,
    pub to: i64,
    pub text: String,
}

/// What shows at once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub from: i64,
    pub to: i64,
    pub text: String,
    /// Who says it: 0 is the player, friends count from 1. None when it's
    /// from a sound with everything in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<u32>,
}

/// A line on a video: one of the pictures, and when it shows, in ticks of the
/// clip's own file. So it stays with what's said, however slow that plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub from: i64,
    pub to: i64,
    pub index: usize,
    pub place: Rect,
}

/// Which ones show with the footage at `t`: several people can talk at once.
pub fn at(all: &[Caption], t: i64) -> impl Iterator<Item = &Caption> {
    all.iter().filter(move |c| c.from <= t && t < c.to)
}

/// Letters a line holds. That's two short rows in a vertical video.
const MOST: usize = 32;
/// A pause this long starts a new line.
const PAUSE: i64 = 600;
/// A line stays for this long after its last word if nothing follows, and
/// shows for this long at least.
const LINGER: i64 = 400;
const LEAST: i64 = 900;
/// It may come this much early or late for that.
const GIVE: i64 = 500;
/// Nobody holds a word for longer than this: the rest is a pause the model
/// didn't tell apart.
const LONGEST_WORD: i64 = 1_500;

/// The words as lines, broken where somebody would.
pub fn lines(words: &[Word]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut ended = true;
    for w in words.iter().filter(|w| w.text.chars().any(char::is_alphanumeric)) {
        let to = w.to.clamp(w.from, w.from + LONGEST_WORD);
        // Languages without spaces between words come without them here too.
        let joined = |l: &Line| format!("{}{}", l.text, w.text);
        match out.last_mut().filter(|l| !ended && w.from - l.to < PAUSE && joined(l).trim().chars().count() <= MOST) {
            Some(l) => {
                l.text = joined(l);
                l.to = to.max(l.to);
            }
            None => out.push(Line { from: w.from, to, text: w.text.clone(), who: None }),
        }
        ended = w.text.trim_end().ends_with(['.', '!', '?', '…', '。', '！', '？']);
    }
    // Too short to read before the next one comes: together, if they fit.
    out.dedup_by(|next, l| {
        let both = format!("{}{}", l.text, next.text);
        let join = next.from - l.from < LEAST && next.from - l.to < PAUSE && both.trim().chars().count() <= MOST;
        if join {
            l.text = both;
            l.to = next.to.max(l.to);
        }
        join
    });
    // Otherwise it comes a little early, or the next one a little late.
    let mut free = 0;
    for i in 0..out.len() {
        let next = out.get(i + 1).map_or(i64::MAX, |l| l.from);
        let l = &mut out[i];
        l.text = l.text.trim().to_string();
        if next - l.from < LEAST {
            l.from = (next - LEAST).max(l.from - GIVE).max(free).min(l.from);
        }
        let next = next.max((l.from + LEAST).min(next.saturating_add(GIVE)));
        l.to = (l.to + LINGER).max(l.from + LEAST).min(next).max(l.from + 1);
        free = l.to;
        if let Some(n) = out.get_mut(i + 1) {
            n.from = next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(all: &[(i64, i64, &str)]) -> Vec<Word> {
        all.iter().map(|(from, to, t)| Word { from: *from, to: *to, text: t.to_string() }).collect()
    }

    #[test]
    fn lines_break_at_sentences_and_pauses() {
        let l = lines(&say(&[(0, 300, " Push"), (300, 600, " left."), (1_000, 1_200, " Two"), (1_200, 1_500, " down"), (3_000, 3_400, " nice")]));
        assert_eq!(l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Push left.", "Two down", "nice"]);
        // One gives way to the next, and doesn't stay on through a pause.
        assert_eq!((l[0].to, l[1].from, l[1].to), (1_000, 1_000, 1_900));
        // A short one can still be read.
        assert_eq!((l[2].from, l[2].to), (3_000, 3_900));
    }

    #[test]
    fn every_line_can_be_read() {
        // Short ones that fit go together.
        let l = lines(&say(&[(0, 400, " Nice."), (500, 900, " Got him.")]));
        assert_eq!(l, [Line { from: 0, to: 1_300, text: "Nice. Got him.".into(), who: None }]);
        // This one has no time of its own, and doesn't fit with the next.
        let l = lines(&say(&[(0, 500, " Hey there."), (2_000, 2_000, " Behind the big building."), (2_000, 4_000, " They are all coming.")]));
        assert_eq!((l[1].from, l[1].to, l[2].from), (1_500, 2_400, 2_400));
        // Not even when they come one right after the other.
        let words: Vec<Word> = (0..8).map(|i| Word { from: 5_000 + i * 700, to: 5_600 + i * 700, text: " Everybody on the point now.".into() }).collect();
        assert!(lines(&words).iter().all(|l| l.to - l.from >= 500));
    }

    #[test]
    fn lines_are_short_and_keep_every_word() {
        let words: Vec<Word> = (0..40).map(|i| Word { from: i * 250, to: i * 250 + 250, text: format!(" word{i}") }).collect();
        let l = lines(&words);
        assert!(l.iter().all(|l| l.text.chars().count() <= MOST) && l.len() > 5);
        assert_eq!(l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" "), words.iter().map(|w| w.text.trim()).collect::<Vec<_>>().join(" "));
        assert!(l.windows(2).all(|w| w[0].to <= w[1].from && w[0].from < w[0].to));
    }

    #[test]
    fn other_scripts_and_odd_words() {
        // No spaces, a word of only marks, and one that seems to last forever.
        let l = lines(&say(&[(0, 200, "左"), (200, 400, "に"), (400, 500, " ♪"), (500, 9_000, "行け")]));
        assert_eq!(l, [Line { from: 0, to: 2_400, text: "左に行け".into(), who: None }]);
        assert!(lines(&[]).is_empty());
    }

    #[test]
    fn two_can_talk_at_once() {
        let c = |from, to, index| Caption { from, to, index, place: Rect::FULL };
        let all = [c(0, 100, 0), c(90, 200, 1), c(300, 400, 2)];
        let shown = |t| at(&all, t).map(|c| c.index).collect::<Vec<_>>();
        assert_eq!([0, 95, 199, 200, 300, 400].map(shown), [vec![0], vec![0, 1], vec![1], vec![], vec![2], vec![]]);
    }
}
