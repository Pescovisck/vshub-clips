//! Cutting a clip out of a game's footage: which part of which chunk to copy,
//! and where each compressed sample lands in the clip. Pure logic; `export`
//! does the reading and writing.
//!
//! Nothing is re-encoded, so a clip has to start on a keyframe: it starts at
//! the last one at or before the chosen moment (they're about 2 s apart) and
//! never later than asked.

/// Media Foundation's time unit, 100 ns, per millisecond.
pub const TICKS_PER_MS: i64 = 10_000;

/// Shorter than this isn't a clip.
pub const MIN_CLIP_MS: i64 = 500;

/// A stretch of one chunk, in ms from the chunk's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// Index into the chunks given to `pieces`.
    pub chunk: usize,
    pub from_ms: i64,
    pub to_ms: i64,
}

/// The stretches of footage between `a` and `b`. `chunks` are (start, end)
/// times in order; time no chunk covers is left out.
pub fn pieces(chunks: &[(i64, i64)], a: i64, b: i64) -> Vec<Piece> {
    chunks
        .iter()
        .enumerate()
        .filter_map(|(chunk, &(start, end))| {
            let (from, to) = (a.max(start), b.min(end));
            (to > from).then(|| Piece { chunk, from_ms: from - start, to_ms: to - start })
        })
        .collect()
}

/// What to do with a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Put {
    /// Write it at this time in the output.
    Write(i64),
    Skip,
    /// Sound read before the first picture: ask again once there is one.
    Hold,
}

/// Places one piece's samples in the output. Times are in 100 ns units;
/// `start` (the keyframe to begin on) and `to` are in the piece's own file,
/// `offset` is what's already written.
#[derive(Debug)]
pub struct Cutter {
    start: i64,
    to: i64,
    offset: i64,
    base: Option<i64>,
    end: i64,
    video_done: bool,
    audio_done: bool,
}

impl Cutter {
    pub fn new(start: i64, to: i64, offset: i64, has_audio: bool) -> Self {
        Self { start, to, offset, base: None, end: offset, video_done: false, audio_done: !has_audio }
    }

    fn write(&mut self, base: i64, ts: i64, dur: i64) -> Put {
        let t = ts - base + self.offset;
        self.end = self.end.max(t + dur);
        Put::Write(t)
    }

    /// Samples come in decode order. Everything from the first one at or past
    /// the end is dropped, so nothing written depends on a dropped sample.
    pub fn video(&mut self, ts: i64, dur: i64, key: bool) -> Put {
        self.video_done |= ts >= self.to;
        if self.video_done {
            return Put::Skip;
        }
        if self.base.is_none() && key && ts >= self.start {
            self.base = Some(ts);
        }
        match self.base {
            Some(base) if ts >= base => self.write(base, ts, dur),
            _ => Put::Skip,
        }
    }

    pub fn audio(&mut self, ts: i64, dur: i64) -> Put {
        if ts >= self.to {
            self.audio_done = true;
            return Put::Skip;
        }
        match self.base {
            None => Put::Hold,
            Some(base) if ts < base => Put::Skip,
            Some(base) => self.write(base, ts, dur),
        }
    }

    /// Both streams have reached the end of the piece.
    pub fn done(&self) -> bool {
        self.video_done && self.audio_done
    }

    /// Where the next piece starts.
    pub fn end(&self) -> i64 {
        self.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_can_span_chunks_and_skips_gaps() {
        // Two chunks back to back, then a pause in the menus, then another.
        let c = [(1_000, 121_000), (121_000, 241_000), (300_000, 420_000)];
        assert_eq!(pieces(&c, 11_000, 31_000), [Piece { chunk: 0, from_ms: 10_000, to_ms: 30_000 }]);
        assert_eq!(
            pieces(&c, 111_000, 131_000),
            [Piece { chunk: 0, from_ms: 110_000, to_ms: 120_000 }, Piece { chunk: 1, from_ms: 0, to_ms: 10_000 }]
        );
        assert_eq!(
            pieces(&c, 231_000, 310_000),
            [Piece { chunk: 1, from_ms: 110_000, to_ms: 120_000 }, Piece { chunk: 2, from_ms: 0, to_ms: 10_000 }]
        );
        assert!(pieces(&c, 250_000, 290_000).is_empty());
        assert!(pieces(&c, 121_000, 121_000).is_empty());
    }

    #[test]
    fn a_piece_starts_on_a_keyframe_with_its_sound_in_step() {
        let mut c = Cutter::new(0, 100, 0, true);
        assert_eq!(c.audio(38, 5), Put::Hold);
        assert_eq!(c.video(30, 10, false), Put::Skip);
        assert_eq!(c.video(40, 10, true), Put::Write(0));
        assert_eq!(c.audio(38, 5), Put::Skip); // from before the first picture
        assert_eq!(c.audio(43, 5), Put::Write(3));
        assert_eq!(c.video(50, 10, false), Put::Write(10));
        assert_eq!(c.end(), 20);
    }

    /// Reading starts a little before the keyframe, so that all its sound is
    /// there: the picture before it is left out, an earlier keyframe too.
    #[test]
    fn what_comes_before_the_starting_keyframe_is_left_out() {
        let mut c = Cutter::new(40, 100, 0, true);
        assert_eq!(c.video(20, 10, true), Put::Skip);
        assert_eq!(c.audio(38, 4), Put::Hold);
        assert_eq!(c.audio(42, 4), Put::Hold);
        assert_eq!(c.video(30, 10, false), Put::Skip);
        assert_eq!(c.video(40, 10, true), Put::Write(0));
        assert_eq!(c.audio(38, 4), Put::Skip);
        assert_eq!(c.audio(42, 4), Put::Write(2));
    }

    #[test]
    fn a_piece_ends_once_both_streams_pass_its_end() {
        let mut c = Cutter::new(0, 60, 0, true);
        c.video(40, 10, true);
        assert_eq!(c.video(60, 10, false), Put::Skip);
        // Reordered frames after the cut would lean on a dropped one.
        assert_eq!(c.video(55, 5, false), Put::Skip);
        assert!(!c.done());
        assert_eq!(c.audio(58, 5), Put::Write(18));
        assert_eq!(c.audio(63, 5), Put::Skip);
        assert!(c.done());
        // Without sound, the picture alone decides.
        let mut c = Cutter::new(0, 60, 0, false);
        c.video(60, 10, true);
        assert!(c.done());
    }

    #[test]
    fn the_next_piece_follows_on() {
        let mut c = Cutter::new(0, i64::MAX, 120, true);
        assert_eq!(c.video(7, 10, true), Put::Write(120));
        assert_eq!(c.audio(7, 12), Put::Write(120));
        assert_eq!(c.end(), 132);
    }
}
