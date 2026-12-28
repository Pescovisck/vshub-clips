//! Hears the words in a clip, on this PC: whisper.cpp, built into the app, with
//! OpenAI's Whisper model. The sound goes nowhere. The model is 190 MB, so it's
//! downloaded when somebody turns captions on, and not before.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use whisper_rs::{DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::captions::Word;
use crate::voice::RATE;

/// Where it's kept, in the app's own folder.
pub const FOLDER: &str = "captions";
/// "Small", rounded to 5 bits: the smallest one that does well in more than
/// English, and still quicker than the clip on a processor.
const MODEL: &str = "ggml-small-q5_1.bin";
/// A version that never changes: whisper.cpp's own copy of it.
const FROM: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin";
pub const SIZE: u64 = 190_085_487;
const SHA256: &str = "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb";

/// The message of a download or a hearing that was stopped.
pub const CANCELLED: &str = "cancelled";

/// Languages that can be chosen, by Whisper's codes. It knows more; these are
/// the ones it's good at.
pub const LANGUAGES: [&str; 20] = ["en", "pt", "es", "fr", "de", "it", "nl", "pl", "ru", "uk", "tr", "sv", "cs", "ro", "hu", "ja", "ko", "zh", "id", "vi"];

pub fn file(dir: &Path) -> PathBuf {
    dir.join(MODEL)
}

/// Is the model here?
pub fn ready(dir: &Path) -> bool {
    std::fs::metadata(file(dir)).is_ok_and(|m| m.len() == SIZE)
}

/// Takes the model off the PC again.
pub fn remove(dir: &Path) {
    for p in [file(dir), file(dir).with_extension("part")] {
        let _ = std::fs::remove_file(p);
    }
}

/// Downloads the model, once. `progress` gets 0..1.
pub fn fetch(dir: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    if ready(dir) { Ok(()) } else { download(FROM, &file(dir), SIZE, SHA256, progress, cancel) }
}

/// Downloads a file that has to be exactly this one.
pub fn download(from: &str, to: &Path, size: u64, sha256: &str, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    std::fs::create_dir_all(to.parent().context("no folder")?)?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let web = reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(20)).timeout(Duration::from_secs(3_600)).build()?;
    let half = to.with_extension("part");
    let res = web.get(from).send().and_then(|r| r.error_for_status()).context("The download didn't start. Check your connection and try again.").and_then(|r| {
        let mut out = std::fs::File::create(&half).context("There's no room to save it.")?;
        take(r, &mut out, size, sha256, progress, cancel)
    });
    let res = res.and_then(|()| std::fs::rename(&half, to).context("It couldn't be saved."));
    if res.is_err() {
        let _ = std::fs::remove_file(&half);
    }
    res
}

/// Copies a download that has to be exactly this.
fn take(mut from: impl Read, to: &mut impl Write, size: u64, sha256: &str, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    use sha2::{Digest, Sha256};
    let (mut sum, mut got, mut buf) = (Sha256::new(), 0u64, vec![0u8; 1 << 18]);
    loop {
        if cancel() {
            bail!(CANCELLED);
        }
        let n = from.read(&mut buf).context("The download broke off. Try again.")?;
        if n == 0 {
            break;
        }
        got += n as u64;
        if got > size {
            break;
        }
        sum.update(&buf[..n]);
        to.write_all(&buf[..n]).context("There's no room to save it.")?;
        progress(got as f32 / size as f32);
    }
    to.flush()?;
    let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != size || sum != sha256 {
        bail!("The download isn't the file it should be. Try again.");
    }
    Ok(())
}

/// What was heard.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    /// The language it was heard in, by its code. None without any words.
    pub language: Option<String>,
    /// In ms from the start of the sound.
    pub words: Vec<Word>,
}

/// The processor has what whisper.cpp was built for (see .cargo/config.toml).
fn able() -> bool {
    #[cfg(target_arch = "x86_64")]
    return is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c") && is_x86_feature_detected!("bmi2");
    #[cfg(not(target_arch = "x86_64"))]
    true
}

/// How sure it is that a piece has no words, and how sure of the words it then
/// has to be all the same.
const NOTHING: f32 = 0.6;
const SURE: f32 = 0.5;

/// Silence between two stretches of talk, and before the first.
const GAP: usize = RATE * 3 / 5;
/// Kept around a stretch, for its first and last sounds.
const ROOM: usize = RATE / 10;

/// Where a stretch of the sound went: from there, to there, how long.
type Place = (usize, usize, usize);

/// Only the talk, with short silences between: the model goes through a long
/// silence as slowly as through words, and makes some up for it.
fn pack(sound: &[f32], talk: &[(usize, usize)]) -> (Vec<f32>, Vec<Place>) {
    let (mut out, mut places) = (vec![0f32; GAP / 2], Vec::new());
    let mut last = 0;
    for (a, b) in talk {
        let (from, to) = (a.saturating_sub(ROOM).max(last), (b + ROOM).min(sound.len()));
        if from < to {
            places.push((from, out.len(), to - from));
            out.extend(&sound[from..to]);
            out.resize(out.len() + GAP, 0.0);
            last = to;
        }
    }
    out.resize(out.len().max(RATE * 3 / 2), 0.0);
    (out, places)
}

/// Puts a word back where it was said. None if it was heard in a silence.
fn unpack(w: Word, places: &[Place]) -> Option<Word> {
    let ms = |n: usize| (n * 1000 / RATE) as i64;
    // Times are a little off. The silence after a stretch still belongs to it.
    let p = places.iter().rev().find(|p| ms(p.1) <= w.from + 80).or(places.first())?;
    if w.from > ms(p.1 + p.2 + GAP) || w.to < ms(p.1) - ms(GAP / 2) {
        return None;
    }
    let back = |t: i64| t.clamp(ms(p.1), ms(p.1 + p.2)) - ms(p.1) + ms(p.0);
    Some(Word { from: back(w.from), to: back(w.to), text: w.text })
}

/// Hears `sound` (at `RATE`). `talk` are the stretches with somebody talking, in
/// samples: the model makes words up for the rest, so that's left out. `language` is a code, or None to find out.
pub fn hear(model: &Path, sound: &[f32], talk: &[(usize, usize)], language: Option<&str>, threads: usize, cancel: &'static AtomicBool) -> Result<Said> {
    if talk.is_empty() {
        return Ok(Said::default());
    }
    if !able() {
        bail!("This PC's processor is too old for captions.");
    }
    whisper_rs::install_logging_hooks();
    let (packed, places) = pack(sound, talk);
    let open = WhisperContextParameters {
        dtw_parameters: DtwParameters { mode: DtwMode::ModelPreset { model_preset: DtwModelPreset::Small }, ..Default::default() },
        ..Default::default()
    };
    let ctx = WhisperContext::new_with_params(model, open).map_err(|e| anyhow!("the captions model can't be opened: {e}"))?;
    let mut state = ctx.create_state().map_err(|e| anyhow!("the captions model can't be started: {e}"))?;
    let mut p = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 });
    p.set_n_threads(threads.max(1) as _);
    p.set_language(Some(language.unwrap_or("auto")));
    p.set_no_context(true);
    p.set_suppress_nst(true);
    p.set_token_timestamps(true);
    p.set_print_special(false);
    p.set_print_progress(false);
    p.set_print_realtime(false);
    p.set_print_timestamps(false);
    unsafe extern "C" fn stop(flag: *mut std::ffi::c_void) -> bool {
        // The one given below, which lives as long as the app.
        unsafe { &*(flag as *const AtomicBool) }.load(Ordering::Relaxed)
    }
    unsafe {
        p.set_abort_callback(Some(stop));
        p.set_abort_callback_user_data(cancel as *const AtomicBool as *mut _);
    }
    let done = state.full(p, &packed);
    if cancel.load(Ordering::Relaxed) {
        bail!(CANCELLED);
    }
    done.map_err(|e| anyhow!("the words couldn't be heard: {e}"))?;
    let mut words = Vec::new();
    for s in state.as_iter() {
        let tokens: Vec<Token> = (0..s.n_tokens())
            .filter_map(|i| s.get_token(i))
            .filter(|t| t.token_id() < ctx.token_eot())
            .filter_map(|t| {
                let d = t.token_data();
                let at = if d.t_dtw >= 0 { d.t_dtw } else { d.t0 };
                Some(Token { bytes: t.to_bytes().ok()?.to_vec(), at: at * 10, end: d.t1 * 10, sure: d.p })
            })
            .collect();
        let sure = tokens.iter().map(|t| t.sure).sum::<f32>() / tokens.len().max(1) as f32;
        if s.no_speech_probability() > NOTHING && sure < SURE {
            continue;
        }
        words.extend(join(&tokens, s.end_timestamp() * 10));
    }
    let words: Vec<Word> = words.into_iter().filter_map(|w| unpack(w, &places)).collect();
    let language = (!words.is_empty()).then(|| whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_string)).flatten();
    Ok(Said { language, words })
}

/// A piece of a word, as the model writes. It can even be part of a letter.
struct Token {
    bytes: Vec<u8>,
    at: i64,
    end: i64,
    sure: f32,
}

/// Puts the pieces together into words. What's in brackets isn't said: "[music]",
/// "(laughs)", "*sighs*".
fn join(tokens: &[Token], end: i64) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut held: Vec<u8> = Vec::new();
    let mut from = 0;
    for t in tokens {
        if held.is_empty() {
            from = t.at;
        }
        held.extend(&t.bytes);
        // Wait for the rest of the letter.
        let Ok(text) = std::str::from_utf8(&held) else { continue };
        // A space starts a word, and so does every letter of a script that has none.
        let starts = text.starts_with(' ') || out.is_empty() || text.chars().next().is_some_and(spaceless);
        match out.last_mut().filter(|_| !starts) {
            Some(w) => {
                w.text.push_str(text);
                w.to = w.to.max(t.end);
            }
            None => out.push(Word { from, to: t.end.max(from), text: text.to_string() }),
        }
        held.clear();
    }
    // Where a word starts is known well, where it ends isn't.
    for i in 0..out.len() {
        let next = out.get(i + 1).map_or(end, |w| w.from);
        out[i].to = out[i].to.min(next).max(out[i].from);
    }
    let mut inside = None;
    out.retain(|w| {
        let t = w.text.trim();
        let close = |c: char| match c { '[' => ']', '(' => ')', c => c };
        if inside.is_none() {
            inside = t.chars().next().filter(|c| "[(*♪".contains(*c)).map(close);
            if inside.is_none() {
                return true;
            }
            if t.chars().count() == 1 {
                return false;
            }
        }
        if t.trim_end_matches(['.', ',', '!', '?']).ends_with(inside.unwrap_or(' ')) {
            inside = None;
        }
        false
    });
    out
}

/// Chinese and Japanese, which don't put spaces between words.
fn spaceless(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_come_back_where_they_were_said() {
        let sound: Vec<f32> = (0..RATE * 60).map(|i| i as f32).collect();
        let (s, p) = pack(&sound, &[(RATE * 10, RATE * 12), (RATE * 50, RATE * 51)]);
        assert!(s.len() < RATE * 6);
        // The first at 0.3 s, less the room before it; the second after the gap.
        assert_eq!((p[0], p[1].1), ((158_400, 4_800, 35_200), 49_600));
        let w = |from, to| unpack(Word { from, to, text: "x".into() }, &p).map(|w| (w.from, w.to));
        assert_eq!(w(400, 900), Some((10_000, 10_500)));
        assert_eq!(w(3_200, 3_300), Some((50_000, 50_100)));
        // A little outside, and nowhere near.
        assert_eq!(w(200, 300), Some((9_900, 9_900)));
        assert_eq!(w(2_600, 3_150), Some((12_100, 12_100)));
        assert_eq!(w(9_000, 9_500), None);
        assert_eq!(pack(&sound, &[]).0.len(), RATE * 3 / 2);
    }

    fn tokens(all: &[(&[u8], i64)]) -> Vec<Token> {
        all.iter().map(|(b, at)| Token { bytes: b.to_vec(), at: *at, end: *at + 150, sure: 0.9 }).collect()
    }

    #[test]
    fn pieces_become_words() {
        // "não" split in the middle of its second letter.
        let w = join(&tokens(&[(b" n", 100), (b"\xc3", 200), (b"\xa3o", 220), (b",", 300), (b" vai", 600)]), 2_000);
        assert_eq!(w, [Word { from: 100, to: 450, text: " não,".into() }, Word { from: 600, to: 750, text: " vai".into() }]);
        let w = join(&tokens(&[("左".as_bytes(), 0), ("に".as_bytes(), 100), (b"!", 200)]), 300);
        assert_eq!(w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["左", "に!"]);
        // One never runs into the next.
        assert_eq!(w[0].to, 100);
        assert!(join(&[], 0).is_empty());
    }

    #[test]
    fn sounds_in_brackets_are_not_words() {
        let left = |all: &[&str]| {
            let t: Vec<(&[u8], i64)> = all.iter().enumerate().map(|(i, s)| (s.as_bytes(), i as i64 * 200)).collect();
            join(&tokens(&t), 10_000).iter().map(|w| w.text.trim().to_string()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(left(&[" [", "Music", "]", " go", " go"]), "go go");
        assert_eq!(left(&[" (la", "ughs", " loudly", ").", " got", " him"]), "got him");
        assert_eq!(left(&[" *", "sighs", "*", " okay"]), "okay");
        assert_eq!(left(&[" one", " (", "two", ")"]), "one");
    }

    #[test]
    fn a_download_has_to_be_the_whole_file() {
        // The sum of "abc".
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let get = |from: &[u8], size, sum, stop: bool| {
            let (mut out, mut last) = (Vec::new(), 0.0);
            take(from, &mut out, size, sum, &mut |p| last = p, &|| stop).map(|()| (out, last)).map_err(|e| e.to_string())
        };
        assert_eq!(get(b"abc", 3, ABC, false), Ok((b"abc".to_vec(), 1.0)));
        assert!(get(b"ab", 3, ABC, false).is_err() && get(b"abd", 3, ABC, false).is_err() && get(b"abcd", 3, ABC, false).is_err());
        assert_eq!(get(b"abc", 3, ABC, true), Err(CANCELLED.to_string()));
    }

    #[test]
    fn silence_has_no_words() {
        static NO: AtomicBool = AtomicBool::new(false);
        // Without even opening the model.
        assert_eq!(hear(Path::new("none"), &[0.0; RATE], &[], None, 1, &NO).unwrap(), Said::default());
    }
}
