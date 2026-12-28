//! Reads text with PaddleOCR's models on the graphics card, through ONNX
//! Runtime and DirectML. It reads small or faint names over a busy picture far
//! better than Windows' own reader does, but only a fast card keeps up.
//!
//! One model finds where text is, the other reads each piece. Both belong to a
//! single thread: two of them running at once on DirectML crash. Whoever wants
//! something read does everything else, and that thread only gives the card
//! whatever is waiting, together.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};
use crossbeam_channel::{Receiver, Sender, bounded};
use ort::session::{Session, builder::GraphOptimizationLevel};
use ort::value::Tensor;

use crate::ocr::Image;
use crate::types::{OcrLine, OcrWord};

/// Made by devtest/make_textnet.py.
const FIND: &str = "find.onnx";
const READ: &str = "read.onnx";

/// The finder's picture sides are multiples of this.
const STEP: u32 = 32;
/// A pixel this likely is text; a piece this likely on average is kept.
const PIXEL: f32 = 0.3;
const PIECE: f32 = 0.5;
/// How much a found piece grows: the finder marks only the letters' core.
const GROW: f32 = 1.6;
/// Smaller ones are specks.
const LEAST: usize = 3;
/// The reader's picture height, and the widths it is given: a graphics card
/// sets itself up anew for every new size.
const READ_H: u32 = 48;
const READ_W: [u32; 3] = [192, 320, 800];
/// How many go at once. For every size and number there's a copy of the model
/// made for just that: DirectML sets itself up anew for each change.
const FIND_N: [usize; 2] = [1, 8];
const READ_N: [usize; 2] = [4, 16];
/// Letters further apart than this many steps (of 8 pixels, at the reader's
/// height) aren't of one word: a weapon's icon is between them.
const APART: usize = 7;
/// A piece read with less certainty is left out.
const SURE: f32 = 0.5;

/// A piece of text: where it is (left, top, right, bottom in pixels), and each
/// word's text, left and right.
#[derive(Debug, Clone)]
pub struct Piece {
    pub at: [f32; 4],
    pub words: Vec<(String, f32, f32)>,
}

/// Something for the card: numbers for one picture, and who wants the answer.
struct Ask {
    kind: Kind,
    x: Vec<f32>,
    answer: Sender<Result<Answer>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    /// A picture this wide and high.
    Find(u32, u32),
    /// A piece of this width.
    Read(u32),
}

enum Answer {
    /// How likely each pixel is text.
    Map(Vec<f32>),
    /// The words, with the steps they start and end at, and all the steps.
    Words(Vec<(String, f32, f32)>, usize),
}

struct Net {
    models: PathBuf,
    card: Option<i32>,
    made: HashMap<(Kind, usize), Session>,
    /// The letters the reader may answer with: their place in its answer.
    letters: Vec<(usize, char)>,
}

/// Loads ONNX Runtime from `dll`, once.
fn runtime(dll: &Path) -> Result<()> {
    static DONE: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    DONE.get_or_init(|| ort::init_from(dll).map(|b| { b.commit(); }).map_err(|e| e.to_string())).clone().map_err(|e| anyhow!("ONNX Runtime: {e}"))
}

/// A model on the processor, with ONNX Runtime from `dir`, where `fetch` put it.
pub fn on_the_processor(dir: &Path, model: &Path) -> Result<Session> {
    // Windows has an older DirectML of its own, which would be taken instead.
    let _ = ort::util::preload_dylib(dir.join("DirectML.dll"));
    runtime(&dir.join("onnxruntime.dll"))?;
    session(model, None, &[])
}

/// The model for one size: `sizes` are the numbers it leaves open.
fn session(path: &Path, card: Option<i32>, sizes: &[usize]) -> Result<Session> {
    let e = |e: String| anyhow!("{}: {e}", path.display());
    let mut b = Session::builder().map_err(|x| e(x.to_string()))?.with_optimization_level(GraphOptimizationLevel::Level3).map_err(|x| e(x.to_string()))?;
    for (i, n) in sizes.iter().enumerate() {
        b = b.with_dimension_override(format!("DynamicDimension.{i}"), *n as i64).map_err(|x| e(x.to_string()))?;
    }
    if let Some(id) = card {
        // DirectML takes neither of the two.
        b = b.with_memory_pattern(false).map_err(|x| e(x.to_string()))?.with_parallel_execution(false).map_err(|x| e(x.to_string()))?;
        b = b.with_execution_providers([ort::ep::DirectML::default().with_device_id(id).build().error_on_failure()]).map_err(|x| e(x.to_string()))?;
    }
    b.commit_from_file(path).map_err(|x| e(x.to_string()))
}

impl Net {
    /// `card`: the graphics card's number; None: the processor.
    fn load(dll: &Path, models: &Path, card: Option<i32>) -> Result<Self> {
        runtime(dll)?;
        let mut net = Self { models: models.to_path_buf(), card, made: HashMap::new(), letters: Vec::new() };
        let first = (Kind::Read(READ_W[1]), READ_N[1]);
        let all = net.model(first)?.metadata().map_err(|e| anyhow!("{e}"))?.custom("letters").context("the text model has no letters")?;
        // Its first answer is "nothing".
        net.letters = all.chars().enumerate().map(|(i, c)| (i + 1, c)).collect();
        Ok(net)
    }

    fn model(&mut self, (kind, n): (Kind, usize)) -> Result<&mut Session> {
        use std::collections::hash_map::Entry;
        Ok(match self.made.entry((kind, n)) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(match kind {
                Kind::Find(w, h) => session(&self.models.join(FIND), self.card, &[n, h as usize, w as usize])?,
                Kind::Read(w) => session(&self.models.join(READ), self.card, &[n, w as usize])?,
            }),
        })
    }

    /// Up to as many of one kind as the biggest model takes.
    fn run(&mut self, kind: Kind, group: &[Ask]) -> Result<Vec<Answer>> {
        let (sizes, w, h) = match kind {
            Kind::Find(w, h) => (FIND_N, w as usize, h as usize),
            Kind::Read(w) => (READ_N, w as usize, READ_H as usize),
        };
        let n = sizes.into_iter().find(|n| *n >= group.len()).unwrap_or(sizes[1]);
        let mut x = Vec::with_capacity(n * 3 * w * h);
        group.iter().for_each(|a| x.extend_from_slice(&a.x));
        x.resize(n * 3 * w * h, 0.0);
        let input = Tensor::from_array(([n, 3, h, w], x)).map_err(|e| anyhow!("{e}"))?;
        // Taken along: `model` holds on to all of this.
        let letters = std::mem::take(&mut self.letters);
        let out = self.model((kind, n)).and_then(|m| {
            let got = m.run(ort::inputs![input]).map_err(|e| anyhow!("{e}"))?;
            let (shape, p) = got[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
            Ok(match kind {
                Kind::Find(..) => p.chunks_exact(w * h).take(group.len()).map(|m| Answer::Map(m.to_vec())).collect(),
                Kind::Read(_) => {
                    let (steps, all) = (shape[1] as usize, shape[2] as usize);
                    p.chunks_exact(steps * all).take(group.len()).map(|p| Answer::Words(words(p, all, &letters), steps)).collect()
                }
            })
        });
        self.letters = letters;
        out
    }
}

/// `rect` of the picture (in pixels) drawn `w` by `h` into a plane `stride`
/// wide for each color, blue first, from -1 to 1.
fn fill(pic: &Image, rect: [f32; 4], w: u32, h: u32, stride: u32, to: &mut [f32]) {
    let (pw, ph) = (pic.width as f32, pic.height as f32);
    let part = pic.resample([rect[0] / pw, rect[1] / ph, (rect[2] - rect[0]) / pw, (rect[3] - rect[1]) / ph], w, h, false);
    let plane = (stride * h) as usize;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let p = &part.bgra[(y * w as usize + x) * 4..][..3];
            for c in 0..3 {
                to[c * plane + y * stride as usize + x] = p[c] as f32 / 127.5 - 1.0;
            }
        }
    }
}

/// Boxes around the text in the finder's map: left, top, right and bottom.
fn boxes(map: &[f32], w: usize, h: usize) -> Vec<[f32; 4]> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut todo = Vec::new();
    for start in 0..w * h {
        if seen[start] || map[start] <= PIXEL {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        let (mut sum, mut n) = (0.0, 0usize);
        seen[start] = true;
        todo.push(start);
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            sum += map[i];
            n += 1;
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = yy * w + xx;
                    if !seen[j] && map[j] > PIXEL {
                        seen[j] = true;
                        todo.push(j);
                    }
                }
            }
        }
        let (bw, bh) = (x1 - x0, y1 - y0);
        if bw.min(bh) < LEAST || sum / (n as f32) < PIECE {
            continue;
        }
        let grow = (bw * bh) as f32 * GROW / (2 * (bw + bh)) as f32;
        out.push([(x0 as f32 - grow).max(0.0), (y0 as f32 - grow).max(0.0), (x1 as f32 + grow).min(w as f32), (y1 as f32 + grow).min(h as f32)]);
    }
    out
}

/// The words in the reader's answer for one piece, each with the steps it
/// starts and ends at. Nothing when it isn't sure enough.
fn words(p: &[f32], all: usize, letters: &[(usize, char)]) -> Vec<(String, f32, f32)> {
    let mut out: Vec<(String, f32, f32)> = Vec::new();
    let (mut last, mut open, mut sure, mut n) = (0usize, false, 0.0, 0usize);
    let mut letter = 0;
    for (t, step) in p.chunks_exact(all).enumerate() {
        let (i, c) = letters.iter().copied().max_by(|a, b| step[a.0].total_cmp(&step[b.0])).unwrap_or((0, ' '));
        let i = if step[0] >= step[i] { 0 } else { i };
        if i != 0 && i != last {
            sure += step[i];
            n += 1;
            if c == ' ' {
                open = false;
            } else if open && t - letter <= APART && let Some(w) = out.last_mut() {
                w.0.push(c);
                w.2 = t as f32 + 1.0;
            } else {
                out.push((c.to_string(), t as f32, t as f32 + 1.0));
                open = true;
            }
            letter = t;
        } else if i != 0 && i == last && open && let Some(w) = out.last_mut() {
            w.2 = t as f32 + 1.0;
        }
        last = i;
    }
    if n == 0 || sure / (n as f32) < SURE { Vec::new() } else { out }
}

/// Where the models are, next to the app, and what's downloaded for them, in
/// the app's own folder.
pub const FOLDER: &str = "textnet";

fn models() -> PathBuf {
    let here = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(FOLDER)));
    here.filter(|d| d.join(FIND).exists()).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(FOLDER))
}

/// One of the files: a part of a package on PyPI, where Microsoft publishes
/// ONNX Runtime with DirectML. The installer doesn't bring them: they're of no
/// use without a fast card.
struct Part {
    name: &'static str,
    from: &'static str,
    /// Where in the package it is, packed, and how long.
    at: u64,
    long: u64,
    size: u64,
    sha256: &'static str,
}

const RUNTIME: &str = "https://files.pythonhosted.org/packages/88/ea/33814eb0ec96775eda4c1d30b0d86e91d7d2cd0d84c66d3915aef0e06fa3/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl";
const PARTS: [Part; 2] = [
    Part { name: "DirectML.dll", from: RUNTIME, at: 42_715, long: 9_332_752, size: 18_527_776, sha256: "b73972115320e906a49602f2027a3266622881b0d325ba685e0f165a9482a8d7" },
    Part { name: "onnxruntime.dll", from: RUNTIME, at: 9_377_518, long: 6_706_812, size: 21_111_832, sha256: "302c69f9779d63ef4ab90316e59444c4acbaca7fe3455020d79d10bcfcb00715" },
];

/// How much `fetch` downloads.
pub const DOWNLOAD: u64 = PARTS[0].long + PARTS[1].long;

/// Is it all here?
pub fn fetched(dir: &Path) -> bool {
    PARTS.iter().all(|p| std::fs::metadata(dir.join(p.name)).is_ok_and(|m| m.len() == p.size))
}

/// Downloads what's missing in `dir`, about 16 MB in all, once. Every file has
/// to be exactly the one this was made with.
pub fn fetch(dir: &Path) -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    std::fs::create_dir_all(dir)?;
    let missing: Vec<&Part> = PARTS.iter().filter(|p| std::fs::metadata(dir.join(p.name)).map_or(true, |m| m.len() != p.size)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let web = reqwest::blocking::Client::builder().connect_timeout(std::time::Duration::from_secs(20)).timeout(std::time::Duration::from_secs(600)).build()?;
    for p in missing {
        let packed = web.get(p.from).header("Range", format!("bytes={}-{}", p.at, p.at + p.long - 1)).send()?.error_for_status()?;
        if packed.status().as_u16() != 206 {
            return Err(anyhow!("{}: the server sent all of the package", p.name));
        }
        let mut file = Vec::with_capacity(p.size as usize);
        flate2::read::DeflateDecoder::new(packed.take(p.long)).take(p.size + 1).read_to_end(&mut file).with_context(|| format!("downloading {}", p.name))?;
        let sum: String = Sha256::digest(&file).iter().map(|b| format!("{b:02x}")).collect();
        if sum != p.sha256 {
            return Err(anyhow!("{} isn't the file it should be", p.name));
        }
        let half = dir.join(format!("{}.part", p.name));
        std::fs::write(&half, &file)?;
        std::fs::rename(&half, dir.join(p.name))?;
        log::info!("downloaded {}", p.name);
    }
    Ok(())
}

/// Slower than this for one kill feed picture, Windows' own reader on all the
/// processor's cores is the better one.
const SLOW_MS: f32 = 15.0;

/// A card with less memory of its own shares the processor's, and is far too
/// slow.
const LEAST_MEMORY: usize = 3 << 30;

/// The graphics card with the most memory of its own, if it has enough.
#[cfg(windows)]
fn best_card() -> Option<i32> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let cards = (0..).map_while(|i| f.EnumAdapters1(i).ok()?.GetDesc1().ok().map(|d| (i as i32, d)));
        cards.filter(|(_, d)| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 && d.DedicatedVideoMemory >= LEAST_MEMORY).max_by_key(|(_, d)| d.DedicatedVideoMemory).map(|c| c.0)
    }
}
#[cfg(not(windows))]
fn best_card() -> Option<i32> {
    None
}

/// The reader on this PC's best graphics card, if that's fast enough. Its
/// files are downloaded to `dir` first if they aren't there; an error when that
/// can't be done now.
pub fn on_the_card(dir: &Path) -> Result<Option<NetReader>> {
    let Some(card) = best_card() else { return Ok(None) };
    fetch(dir)?;
    // Windows has an older DirectML of its own, which would be taken instead.
    let _ = ort::util::preload_dylib(dir.join("DirectML.dll"));
    let started = std::time::Instant::now();
    let net = NetReader::start(dir.join("onnxruntime.dll"), models(), Some(card)).and_then(|net| {
        let ms = net.pace()?;
        log::info!("text on graphics card {card}: {ms:.1} ms a picture, ready in {:.1} s", started.elapsed().as_secs_f32());
        Ok((net, ms))
    });
    Ok(match net {
        Ok((net, ms)) if ms <= SLOW_MS => Some(net),
        Ok(_) => None,
        Err(e) => {
            log::warn!("no text reading on the graphics card: {e:#}");
            None
        }
    })
}

/// The graphics card reader, for any number of threads.
#[derive(Clone)]
pub struct NetReader {
    ask: Sender<Ask>,
}

impl NetReader {
    pub fn start(dll: PathBuf, models: PathBuf, card: Option<i32>) -> Result<Self> {
        let (ask, asked) = bounded::<Ask>(1024);
        let (up, started) = bounded(1);
        std::thread::Builder::new().name("text-net".into()).spawn(move || match Net::load(&dll, &models, card) {
            Ok(net) => {
                let _ = up.send(Ok(()));
                serve(net, asked);
            }
            Err(e) => drop(up.send(Err(e))),
        })?;
        started.recv().context("the text reader stopped")??;
        Ok(Self { ask })
    }

    /// How long a kill feed picture takes with many readers at it, in
    /// milliseconds.
    fn pace(&self) -> Result<f32> {
        // Bars about as long as names, so there is something to read.
        let (w, h) = (1459u32, 336u32);
        let mut pic = Image { width: w, height: h, bgra: vec![40; (w * h * 4) as usize] };
        for (x, y) in [(500, 40), (1100, 40), (500, 110), (1100, 110), (500, 180), (1100, 180)] {
            for yy in y..y + 26 {
                for xx in (x..x + 160).filter(|xx| xx % 16 < 9) {
                    pic.bgra[((yy * w + xx) * 4) as usize..][..3].fill(230);
                }
            }
        }
        // An idle card runs at a fraction of its speed, and takes a moment to
        // wake up: the best round counts.
        const EACH: usize = 3;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let mut best = f32::MAX;
        for round in 0..8 {
            let t = std::time::Instant::now();
            std::thread::scope(|s| {
                let all: Vec<_> = (0..threads).map(|_| s.spawn(|| (0..EACH).try_for_each(|_| self.read(&pic).map(drop)))).collect();
                all.into_iter().try_for_each(|h| h.join().map_err(|_| anyhow!("the text reader stopped"))?)
            })?;
            let ms = t.elapsed().as_secs_f32() * 1000.0 / (threads * EACH) as f32;
            log::info!("graphics card, round {round}: {ms:.1} ms a picture");
            best = best.min(ms);
        }
        Ok(best)
    }

    fn give(&self, kind: Kind, x: Vec<f32>) -> Result<Receiver<Result<Answer>>> {
        let (answer, rx) = bounded(1);
        self.ask.send(Ask { kind, x, answer }).map_err(|_| anyhow!("the text reader stopped"))?;
        Ok(rx)
    }

    /// The text in a picture.
    pub fn read(&self, pic: &Image) -> Result<Vec<Piece>> {
        let (pw, ph) = (pic.width as f32, pic.height as f32);
        // Big pictures were enlarged for reading; finding needs less.
        let shrink = (1088.0 / pw).min(1.0);
        let side = |v: f32| ((v * shrink / STEP as f32).round() as u32).max(1) * STEP;
        let (w, h) = (side(pw), side(ph));
        let mut x = vec![0f32; 3 * (w * h) as usize];
        fill(pic, [0.0, 0.0, pw, ph], w, h, w, &mut x);
        let Answer::Map(map) = self.give(Kind::Find(w, h), x)?.recv().context("the text reader stopped")?? else { return Ok(Vec::new()) };
        let (sx, sy) = (pw / w as f32, ph / h as f32);
        let mut asked = Vec::new();
        for b in boxes(&map, w as usize, h as usize) {
            let at = [b[0] * sx, b[1] * sy, (b[2] * sx).min(pw), (b[3] * sy).min(ph)];
            let wide = ((at[2] - at[0]) / (at[3] - at[1]) * READ_H as f32).ceil() as u32;
            let width = READ_W.into_iter().find(|w| *w >= wide).unwrap_or(READ_W[READ_W.len() - 1]);
            let wide = wide.clamp(8, width);
            let mut x = vec![0f32; (3 * READ_H * width) as usize];
            fill(pic, at, wide, READ_H, width, &mut x);
            asked.push((at, width as f32 / wide as f32, self.give(Kind::Read(width), x)?));
        }
        let mut out = Vec::new();
        for (at, part, rx) in asked {
            let Answer::Words(words, steps) = rx.recv().context("the text reader stopped")?? else { continue };
            // One step is this much of the picture.
            let step = part / steps as f32 * (at[2] - at[0]);
            if !words.is_empty() {
                out.push(Piece { at, words: words.into_iter().map(|(t, a, z)| (t, at[0] + a * step, (at[0] + z * step).min(at[2]))).collect() });
            }
        }
        out.sort_by(|a, b| (a.at[1], a.at[0]).partial_cmp(&(b.at[1], b.at[0])).unwrap_or(std::cmp::Ordering::Equal));
        Ok(out)
    }

    /// Reads a crop of the frame at `rect` (fractions of it), as lines of
    /// words placed on the frame.
    pub fn lines(&self, crop: Image, rect: [f32; 4]) -> Result<Vec<OcrLine>> {
        let (w, h) = (crop.width as f32, crop.height as f32);
        let pieces = self.read(&crop)?;
        Ok(pieces
            .into_iter()
            .map(|p| {
                let (y, high) = (p.at[1], p.at[3] - p.at[1]);
                let word = |(text, a, b): (String, f32, f32)| OcrWord {
                    text,
                    x: rect[0] + a / w * rect[2],
                    y: rect[1] + y / h * rect[3],
                    w: (b - a) / w * rect[2],
                    h: high / h * rect[3],
                    rgb: crate::ocr::word_colour(&crop, a, y, b - a, high),
                };
                OcrLine::from_words(p.words.into_iter().map(word).collect())
            })
            .collect())
    }
}

fn serve(mut net: Net, asked: Receiver<Ask>) {
    let mut waiting: Vec<Ask> = Vec::new();
    loop {
        if waiting.is_empty() {
            let Ok(a) = asked.recv() else { return };
            waiting.push(a);
        }
        waiting.extend(asked.try_iter());
        // What most are waiting for; of the same number, who came first.
        let count = |k: Kind| waiting.iter().filter(|a| a.kind == k).count();
        let kind = waiting.iter().rev().map(|a| a.kind).max_by_key(|k| count(*k)).unwrap_or(waiting[0].kind);
        let most = if matches!(kind, Kind::Find(..)) { FIND_N[1] } else { READ_N[1] };
        let mut now: Vec<Ask> = Vec::new();
        let mut later: Vec<Ask> = Vec::new();
        for a in waiting {
            if a.kind == kind && now.len() < most { now.push(a) } else { later.push(a) }
        }
        waiting = later;
        match net.run(kind, &now) {
            Ok(all) => now.into_iter().zip(all).for_each(|(a, p)| drop(a.answer.send(Ok(p)))),
            Err(e) => now.into_iter().for_each(|a| drop(a.answer.send(Err(anyhow!("{e:#}"))))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_the_map_gets_a_box_with_room_around_it() {
        let (w, h) = (64, 32);
        let mut map = vec![0.0; w * h];
        for y in 10..16 {
            for x in 20..50 {
                map[y * w + x] = 0.9;
            }
        }
        map[2 * w + 2] = 0.9;
        let b = boxes(&map, w, h);
        assert_eq!(b.len(), 1);
        assert!(b[0][0] < 18.0 && b[0][1] < 8.0 && b[0][2] > 52.0 && b[0][3] > 18.0, "{:?}", b[0]);
    }

    #[test]
    fn an_answer_becomes_words_with_places() {
        // "nothing", a, b, a space.
        let letters = [(1, 'a'), (2, 'b'), (3, ' ')];
        let say = |s: &[usize]| s.iter().flat_map(|i| (0..4).map(move |k| if k == *i { 0.9 } else { 0.0 })).collect::<Vec<f32>>();
        let w = words(&say(&[0, 1, 1, 0, 1, 2, 3, 0, 2]), 4, &letters);
        assert_eq!(w, [("aab".to_string(), 1.0, 6.0), ("b".to_string(), 8.0, 9.0)]);
        // An icon between two names.
        let w = words(&say(&[1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]), 4, &letters);
        assert_eq!(w, [("ab".to_string(), 0.0, 2.0), ("a".to_string(), 11.0, 12.0)]);
        assert!(words(&say(&[0, 0, 0]), 4, &letters).is_empty());
    }
}
