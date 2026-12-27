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

/// Which one shows with the footage at `t`.
pub fn at(all: &[Caption], t: i64) -> Option<&Caption> {
    // The latest: an end that's a little late gives way.
    all.iter().filter(|c| c.from <= t && t < c.to).max_by_key(|c| c.from)
}

/// Letters a line holds. That's two short rows in a vertical video.
const MOST: usize = 32;
/// A pause this long starts a new line.
const PAUSE: i64 = 600;
/// A line stays for this long after its last word if nothing follows, and
/// shows for this long at least.
const LINGER: i64 = 400;
const LEAST: i64 = 900;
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
            None => out.push(Line { from: w.from, to, text: w.text.trim_start().to_string() }),
        }
        ended = w.text.trim_end().ends_with(['.', '!', '?', '…', '。', '！', '？']);
    }
    for i in 0..out.len() {
        let next = out.get(i + 1).map_or(i64::MAX, |l| l.from);
        let l = &mut out[i];
        l.text = l.text.trim().to_string();
        l.to = (l.to + LINGER).max(l.from + LEAST).min(next).max(l.from + 1);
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
        let l = lines(&say(&[(0, 300, " Push"), (300, 600, " left."), (700, 900, " Two"), (900, 1_200, " down"), (3_000, 3_400, " nice")]));
        assert_eq!(l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Push left.", "Two down", "nice"]);
        // One gives way to the next, and doesn't stay on through a pause.
        assert_eq!((l[0].to, l[1].from, l[1].to), (700, 700, 1_600));
        // A short one can still be read.
        assert_eq!((l[2].from, l[2].to), (3_000, 3_900));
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
        assert_eq!(l, [Line { from: 0, to: 2_400, text: "左に行け".into() }]);
        assert!(lines(&[]).is_empty());
    }

    #[test]
    fn one_shows_at_a_time() {
        let c = |from, to, index| Caption { from, to, index, place: Rect::FULL };
        let all = [c(0, 100, 0), c(90, 200, 1), c(300, 400, 2)];
        let shown = |t| at(&all, t).map(|c| c.index);
        assert_eq!([0, 95, 199, 200, 300, 400].map(shown), [Some(0), Some(1), Some(1), None, Some(2), None]);
    }
}
