//! Developer tool for testing and tuning detection without the full app.
//!
//!   hud-replay ocr <image.jpg|png> [--player NAME] [--profile hud_profile.json]
//!       OCR every HUD region of a screenshot and print lines + detected signals.
//!   hud-replay replay <diagnostics_dir> [--player NAME] [--profile FILE] [--reocr]
//!       Re-run the detector and session grouping over a diagnostics capture
//!       (observations.jsonl, or the saved frames with --reocr).
//!   hud-replay vod <video.mp4> --player NAME [--from T] [--to T] [--hud-scale X]
//!                [--layout layout.json] [--out <recordings dir>] [--quiet]
//!                [--reads <dir>]
//!       Analyse a video file (stream VOD, clip) as if it were played live.
//!   hud-replay capture-test <process.exe> <seconds> <out_dir> [--quality low|medium|high]
//!                [--engine standard|hardware] [--av1] [--chunk SECS] [--no-audio] [--mic[=ID]]
//!       Record a window through the real capture/encode/audio path, printing
//!       per-chunk capture/encode cost and the process's CPU use.
//!   hud-replay check <process.exe> <out_dir> [--mic[=ID]] [--engine standard|hardware] [--keep]
//!       The app's recording check on a window, with its report. A copy of the
//!       test recording stays in <out_dir> with --keep.
//!   hud-replay edit <video.mp4> <from ms> <to ms> <edit.json> <out.mp4>
//!       Make an edited clip the way the editor does (devtest/edit-quick-cash.json).
//!   hud-replay old <test recordings dir> <folder> --player NAME [--most N]
//!       Read a folder of old recordings as the app does; the videos are only read.
//!   hud-replay youtube [video.mp4]
//!       Connect a real YouTube channel and upload one video as private, the way
//!       the app does it (run it through tools/youtube-trial.ps1).
//!   hud-replay codecs <video.mp4> <out_dir> [--from S] [--secs N]
//!       Records a stretch of a good video again with the Hardware engine, in
//!       H.264 and in AV1 at a few sizes, and says how close each stays to it.
//!   hud-replay health <chunks_dir|file.mp4> [--json]
//!       Footage health check: timestamps, gaps, keyframes, A/V drift.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use finals_core::overhead::{Now, OverheadTest, PEEK_MS};
use finals_core::capture::{Capture, CaptureEvent, OcrFrame, RecordConfig, Shared};
use finals_core::detector::Detector;
use finals_core::hud::HudProfile;
use finals_core::ocr::{Image, Ocr};
use finals_core::oldfeed::Feed;
use finals_core::vod::{self, Analysis};
use finals_core::settings::{CaptureEngine, Quality};
use finals_core::types::{Observation, Signal};
use finals_core::{audio, game};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, ExifOrientationMode, ColorManagementMode, BitmapTransform};
use windows::Storage::{FileAccessMode, StorageFile};
use windows::core::HSTRING;
use windows_capture::capture::GraphicsCaptureApiHandler;
use windows_capture::settings::*;
use windows_capture::window::Window;

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn load_profile(args: &[String]) -> Result<HudProfile> {
    match arg_value(args, "--profile") {
        Some(p) => HudProfile::from_json(&std::fs::read_to_string(p)?),
        None => Ok(HudProfile::default_profile()),
    }
}

fn load_image(path: &Path) -> Result<Image> {
    let abs = std::path::absolute(path)?;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(abs.as_os_str()))?.join()?;
    let stream = file.OpenAsync(FileAccessMode::Read)?.join()?;
    let dec = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (w, h) = (dec.PixelWidth()?, dec.PixelHeight()?);
    let pd = dec
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &BitmapTransform::new()?,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?;
    let bytes = pd.DetachPixelData()?.to_vec();
    // Frames are saved as captured, with the game's layout beside them
    // (diagnostics/<run>/layout.json): read them as the live reader did.
    let layout = [path.parent(), path.parent().and_then(|p| p.parent())]
        .into_iter()
        .flatten()
        .find_map(|d| std::fs::read_to_string(d.join("layout.json")).ok())
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default();
    let raw = std::sync::Arc::new(Image { width: w, height: h, bgra: bytes });
    let img = finals_core::ocr::prepare(&raw, &layout);
    Ok(std::sync::Arc::try_unwrap(img).unwrap_or_else(|a| (*a).clone()))
}

fn ocr_all_regions(ocr: &Ocr, prof: &HudProfile, img: &Image, t: i64) -> Result<Vec<Observation>> {
    let mut out = Vec::new();
    for (name, r) in finals_core::ocr::region_order(prof) {
        out.push(finals_core::ocr::observe(ocr, prof, &name, &r, img, t)?);
    }
    Ok(out)
}

fn cmd_check(args: &[String]) -> Result<()> {
    use finals_core::check::{Check, Step};
    let exe = args.get(2).context("process name")?;
    let out = PathBuf::from(args.get(3).context("folder")?);
    std::fs::create_dir_all(&out)?;
    let mic = args.iter().find_map(|a| a.strip_prefix("--mic").map(|m| m.trim_start_matches('=').to_string()));
    let settings = finals_core::settings::Settings {
        game_process: exe.clone(),
        recordings_dir: out.clone(),
        record_mic: mic.is_some(),
        mic_device: mic.unwrap_or_default(),
        capture_engine: if arg_value(args, "--engine").as_deref() == Some("standard") { CaptureEngine::Standard } else { CaptureEngine::Hardware },
        ..Default::default()
    };
    if game::find_game_window(exe).is_none() && game::find_minimized_window(exe).is_none() {
        return Err(anyhow!("{exe} has no window"));
    }
    let started = Instant::now();
    let check = Check::start(settings, 0);
    let (mut step, mut sound, mut voice) = (None, 0.0f32, 0.0f32);
    loop {
        let p = check.progress();
        (sound, voice) = (sound.max(p.sound), voice.max(p.mic));
        if step != Some(p.step) {
            println!("{:5.1}s {:?}", started.elapsed().as_secs_f32(), p.step);
            step = Some(p.step);
        }
        if p.step == Step::Done {
            println!("loudest: sound {sound:.2}, microphone {voice:.2}");
            let report = p.report.context("no report")?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if let Some(path) = report.path.filter(|_| args.iter().any(|a| a == "--keep")) {
                std::fs::copy(&path, out.join("check.mp4"))?;
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One real upload, always private and only after a yes. Without a file it
/// takes the newest saved clip. The connection is kept nowhere and cancelled
/// at the end; the app and its settings aren't touched.
fn cmd_youtube(args: &[String]) -> Result<()> {
    use finals_core::youtube::{Config, Post, Progress, Vault, Visibility, connect, disconnect, publish, video_url};
    #[derive(Default)]
    struct Here(std::sync::Mutex<Option<String>>);
    impl Vault for Here {
        fn load(&self) -> Option<String> {
            self.0.lock().ok()?.clone()
        }
        fn save(&self, token: &str) -> Result<(), String> {
            *self.0.lock().map_err(|e| e.to_string())? = Some(token.into());
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            *self.0.lock().map_err(|e| e.to_string())? = None;
            Ok(())
        }
    }
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.trim().is_empty()).with_context(|| format!("{n} isn't set: run tools/youtube-trial.ps1"));
    let config = Config::for_trial(&var("VSHUB_YOUTUBE_CLIENT_ID")?, &var("VSHUB_YOUTUBE_CLIENT_SECRET")?);
    let (file, title) = match args.get(2) {
        Some(f) => (PathBuf::from(f), Path::new(f).file_stem().unwrap_or_default().to_string_lossy().into_owned()),
        None => {
            let root = finals_core::settings::Settings::load().recordings_dir;
            let clip = finals_core::clips::list(&root).into_iter().find(|c| c.length_ms.is_some()).context("There's no saved clip to try it with.")?;
            (clip.path, clip.title)
        }
    };
    let mb = std::fs::metadata(&file).with_context(|| format!("can't read {}", file.display()))?.len() as f64 / 1e6;
    println!("This connects your YouTube channel and uploads one video, as private:\n  {} ({mb:.0} MB)\nType yes to go on.", file.display());
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !answer.trim().eq_ignore_ascii_case("yes") {
        println!("Nothing was done.");
        return Ok(());
    }
    let vault = Here::default();
    println!("Finish signing in in your browser...");
    connect(&config, &vault, &finals_core::browser::open_page, &|| false).map_err(|e| anyhow!("{e}"))?;
    println!("Connected. Uploading...");
    let title: String = title.chars().filter(|c| !"<>".contains(*c)).take(50).collect();
    let post = Post { title, description: "Test upload".into(), visibility: Visibility::Private, made_for_kids: false };
    let mut last = -1;
    let done = publish(&config, &vault, &post, &file, &mut |p| match p {
        Progress::Sending(p) if (p * 10.0) as i32 != last => {
            last = (p * 10.0) as i32;
            println!("  {:.0}%", p * 100.0);
        }
        Progress::Waiting(_) => println!("  no connection, trying again"),
        _ => {}
    }, Default::default());
    let told = disconnect(&config, &vault);
    let video = done.map_err(|e| anyhow!("{e}"))?;
    println!("\nIt worked. {} on {}: {}", video.visibility, video.channel, video_url(&video.id).unwrap_or_default());
    println!("{}", if told == Ok(true) { "The connection is cancelled again. Delete the video in YouTube Studio when you've seen it." } else { "Google couldn't be told to cancel the connection: remove it on your Google account's security page." });
    Ok(())
}

fn cmd_ocr(args: &[String]) -> Result<()> {
    let path = PathBuf::from(args.get(2).context("image path required")?);
    let prof = load_profile(args)?;
    let player = arg_value(args, "--player").unwrap_or_default();
    let ocr = Ocr::new()?;
    let img = load_image(&path)?;
    println!("image {}x{}", img.width, img.height);
    let mut det = Detector::new(prof.clone(), &player);
    let t0 = Instant::now();
    let obs = ocr_all_regions(&ocr, &prof, &img, 1_000)?;
    println!("OCR of all regions took {:.0} ms", t0.elapsed().as_secs_f32() * 1000.0);
    let mut sigs = Vec::new();
    for o in &obs {
        println!("\n== region {} ({} lines)", o.region, o.lines.len());
        for l in &o.lines {
            let (x, y, w, h) = l.bbox();
            println!("  [{x:.3},{y:.3} {w:.3}x{h:.3}] {}", l.text);
            if o.region == "sb_rows" {
                println!("      {}", l.words.iter().map(|w| format!("{}@{:.3}", w.text, w.x)).collect::<Vec<_>>().join("  "));
            }
        }
        sigs.extend(det.feed(o));
    }
    // A second identical pass confirms scoreboard reads (they need 2 agreeing reads).
    for o in &obs {
        let mut o2 = o.clone();
        o2.t_ms += 340;
        sigs.extend(det.feed(&o2));
    }
    sigs.extend(det.flush(i64::MAX));
    println!("\n== signals");
    for s in sigs {
        println!("  {}", serde_json::to_string(&s)?);
    }
    Ok(())
}

fn clock(t: i64, t_first: i64) -> String {
    let s = (t - t_first) / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Detection and game grouping, printing the signals (shared by `replay` and `vod`).
fn analysis<'a>(prof: HudProfile, player: &str, t_first: i64) -> Analysis<'a> {
    let has = |k: &str| std::env::args().any(|a| a == k);
    let (show_kills, show_rosters, quiet) = (has("--kills"), has("--rosters"), has("--quiet"));
    Analysis::new(prof, player).watched(move |s| {
        if !quiet && (!matches!(s, Signal::InMatch { .. } | Signal::Kill { .. } | Signal::Roster { .. } | Signal::Menu { .. }) || (show_kills && matches!(s, Signal::Kill { .. })) || (show_rosters && matches!(s, Signal::Roster { .. }))) {
            println!("{}  {}", clock(s.t(), t_first), serde_json::to_string(s).unwrap());
        }
    })
}

fn print_sessions(sessions: &[finals_core::session::Session], t_first: i64) {
    let fmt = |t: i64| clock(t, t_first);
    println!("\n== {} session(s)", sessions.len());
    for s in sessions {
        println!(
            "session {}  mode={:?} map={:?} tournament={} result={:?}  elims={} deaths={} assists={} revives={} cash={:?} calibrated={}",
            s.id, s.mode, s.map, s.tournament, s.result, s.totals.elims, s.totals.deaths, s.totals.assists, s.totals.revives, s.totals.team_cash, s.totals.calibrated
        );
        for m in &s.matches {
            println!(
                "   {:<12} {} -> {}  end={:?}  E{} D{} A{} R{}  (ocr E{} D{}, {} scoreboard reads)",
                m.label,
                fmt(m.started_ms),
                m.ended_ms.map(fmt).unwrap_or_default(),
                m.end_kind,
                m.stats.elims,
                m.stats.deaths,
                m.stats.assists,
                m.stats.revives,
                m.stats.ocr_elims,
                m.stats.ocr_deaths,
                m.stats.scoreboard_reads
            );
            println!("     lobby: {} teams, {} kills seen ({} involving your team), {} roster reads", m.lobby.teams.len(), m.kills.len(), m.kills.iter().filter(|k| k.team_involved).count(), m.roster_reads.len());
            for t in &m.lobby.teams {
                println!("       {:<7} {:?} {:?} cash={:?} kills={} deaths={} wipes={}  players={:?}", t.slot, t.rgb, t.name, t.cash, t.kills, t.deaths, t.wipes, t.players);
            }
            for p in &m.lobby.players {
                println!("       player {:<18} team={:?} confirmed={} aliases={:?}", p.name, p.team, p.confirmed, p.aliases);
            }
            for e in &m.lobby.events {
                println!("       {} {:?} team={:?} player={:?} by={:?} ({})", fmt(e.t_ms), e.kind, e.team, e.player, e.by_team, e.source);
            }
            for k in m.kills.iter().filter(|k| k.team_involved) {
                println!("       {} {}{:?} {} {}{:?} {}", fmt(k.t_ms), k.killer.clone().unwrap_or_default(), k.killer_team, if k.revive { "revived" } else { ">" }, k.victim.clone().unwrap_or_default(), k.victim_team, k.weapon.as_deref().unwrap_or(""));
            }
            for e in m.events.iter().filter(|e| matches!(e.kind, finals_core::session::EventKind::Elim | finals_core::session::EventKind::Death)) {
                println!("       mine {} {:?} {:?} team={:?} ({:?})", fmt(e.t_ms), e.kind, e.detail, e.team, e.status);
            }
        }
    }
}

fn cmd_replay(args: &[String]) -> Result<()> {
    let dir = PathBuf::from(args.get(2).context("diagnostics dir required")?);
    let prof = load_profile(args)?;
    let player = arg_value(args, "--player").unwrap_or_default();
    let mut observations: Vec<Observation> = Vec::new();

    if args.iter().any(|a| a == "--reocr") {
        let ocr = Ocr::new()?;
        let mut frames: Vec<PathBuf> = std::fs::read_dir(dir.join("frames"))?.flatten().map(|e| e.path()).collect();
        frames.sort();
        eprintln!("re-OCR of {} frames...", frames.len());
        for f in frames {
            let t: i64 = f.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).unwrap_or(0);
            let img = load_image(&f)?;
            observations.extend(ocr_all_regions(&ocr, &prof, &img, t)?);
        }
    } else {
        // --hybrid: the live observations, plus the scoreboard helper crops
        // (sb_*) re-read from the saved frames (they postdate the capture).
        // --ink: the killfeed of the saved frames read again from its team
        // colours (the live reads alternate; older captures had none).
        let hybrid = args.iter().any(|a| a == "--hybrid");
        let ink = args.iter().any(|a| a == "--ink");
        let (from, to) = (arg_value(args, "--from").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0), arg_value(args, "--to").and_then(|v| v.parse::<i64>().ok()).unwrap_or(i64::MAX));
        if hybrid || ink {
            let ocr = Ocr::new()?;
            let mut frames: Vec<PathBuf> = std::fs::read_dir(dir.join("frames"))?.flatten().map(|e| e.path()).collect();
            frames.sort();
            eprintln!("re-OCR of {} frames...", frames.len());
            let kf = prof.def.regions.get("killfeed").cloned();
            for f in frames {
                let t: i64 = f.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).unwrap_or(0);
                if t < from || t > to {
                    continue;
                }
                let img = load_image(&f)?;
                if let (true, Some(r)) = (ink, &kf) {
                    let lines = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, r.rect, r.scale)?;
                    observations.push(Observation { t_ms: t, region: "killfeed".into(), icons: finals_core::weapon::read_icons(&img, r.rect, finals_core::weapon::ICON_LEFT, &lines), lines });
                }
                if !hybrid {
                    continue;
                }
                // The full read places the board (and says whether one is up).
                let mut sb = false;
                for (name, r) in finals_core::ocr::region_order(&prof).into_iter().filter(|(n, _)| n == "full" || n.starts_with("sb_")) {
                    let lines = finals_core::ocr::recognize_region(&ocr, &prof, &name, &r, &img)?;
                    if name == "full" {
                        sb = lines.iter().filter(|l| ["COMBAT", "SUPPORT", "OBJECTIVE"].iter().any(|a| l.text.to_uppercase().contains(a))).count() >= 2;
                        continue;
                    }
                    if sb {
                        observations.push(Observation { t_ms: t, region: name, lines, icons: Vec::new() });
                    }
                }
            }
        }
        let f = std::fs::File::open(dir.join("observations.jsonl"))?;
        for line in std::io::BufReader::new(f).lines() {
            if let Ok(o) = serde_json::from_str::<Observation>(&line?) {
                if o.t_ms >= from && o.t_ms <= to {
                    observations.push(o);
                }
            }
        }
    }
    observations.sort_by_key(|o| o.t_ms);
    let t_first = observations.first().map_or(0, |o| o.t_ms);
    let mut run = analysis(prof.clone(), &player, t_first);
    // --overhead: as if the overhead test was asked for before the game opened,
    // again and again. The reports must come out the same as without it.
    let mut test = args.iter().any(|a| a == "--overhead").then(OverheadTest::new);
    let (mut peek, mut skipped, mut pauses, mut was) = (i64::MIN / 2, 0, 0, false);
    for o in &observations {
        if let Some(t) = &mut test {
            let now = t.tick(o.t_ms, run.mgr.idle_in_menu(o.t_ms));
            let measuring = matches!(now, Now::Measuring(_));
            pauses += (was && !measuring) as u32;
            was = measuring;
            match now {
                // The regions of one frame share its time.
                Now::Measuring(s) if !s.reads_screen() && o.t_ms != peek => {
                    if o.t_ms - peek < PEEK_MS {
                        skipped += 1;
                        continue;
                    }
                    peek = o.t_ms;
                }
                Now::Done => *t = OverheadTest::new(),
                _ => {}
            }
        }
        run.feed(o);
    }
    if test.is_some() {
        eprintln!("overhead test: {skipped} of {} reads left out, paused {pauses} times", observations.len());
    }
    let mut sessions = run.finish(observations.last().map(|o| o.t_ms).unwrap_or(0));
    // --out <dir>: save the re-analysed reports (chunks attached from the
    // recordings folder that holds this diagnostics capture).
    if let Some(out) = arg_value(args, "--out") {
        let out = PathBuf::from(out);
        let rec_root = dir.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        let out_store = finals_core::store::Store::new(&out)?;
        for s in &mut sessions {
            if let Some(root) = &rec_root {
                if let Ok(src) = finals_core::store::Store::new(root) {
                    src.attach_chunks(s);
                    if !std::env::args().any(|a| a == "--no-copy") {
                        for c in &s.chunks {
                            let _ = std::fs::copy(src.chunk_path(&c.file), out_store.chunk_path(&c.file));
                        }
                    }
                }
            }
            out_store.save_session(s)?;
            eprintln!("saved {} ({} chunks) to {}", s.id, s.chunks.len(), out.display());
        }
    }
    print_sessions(&sessions, t_first);
    Ok(())
}

/// --net DIR: the kill feed is read on the graphics card, with the files there.
fn net_of(args: &[String]) -> Option<finals_core::netread::NetReader> {
    let net = finals_core::netread::on_the_card(&PathBuf::from(arg_value(args, "--net")?)).unwrap_or_else(|e| {
        println!("{e:#}");
        None
    });
    println!("graphics card reader: {}", if net.is_some() { "on" } else { "off" });
    net
}

/// Seconds as "90", "1:30" or "1:02:03".
fn parse_secs(v: &str) -> Option<i64> {
    v.split(':').try_fold(0i64, |acc, p| p.trim().parse::<f64>().ok().map(|x| acc * 60 + (x * 1000.0) as i64 / 1000)).map(|s| s * 1000)
}

/// What this process holds, and how much of that its heaps know of: what's
/// committed there and not in use is only kept for later.
fn memory(at: &str) {
    use windows::Win32::System::Memory::{GetProcessHeaps, HEAP_SUMMARY, HeapSummary};
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    let mb = |b: usize| b >> 20;
    unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let _ = K32GetProcessMemoryInfo(windows::Win32::System::Threading::GetCurrentProcess(), (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>(), size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
        let mut heaps = [windows::Win32::Foundation::HANDLE::default(); 256];
        let n = (GetProcessHeaps(&mut heaps) as usize).min(heaps.len());
        let (mut used, mut held) = (0, 0);
        for h in &heaps[..n] {
            let mut s = HEAP_SUMMARY { cb: size_of::<HEAP_SUMMARY>() as u32, ..Default::default() };
            if HeapSummary(*h, 0, &mut s).as_bool() {
                used += s.cbAllocated;
                held += s.cbCommitted;
            }
        }
        println!("memory {at}: working set {} MB, private {} MB; {n} heaps: {} MB in use of {} MB", mb(m.WorkingSetSize), mb(m.PrivateUsage), mb(used), mb(held));
    }
}

/// Reads a folder of old recordings the way the app does, into its own test
/// recordings folder, and makes a video of the best moment found.
fn cmd_old(args: &[String]) -> Result<()> {
    let (root, folder) = (PathBuf::from(args.get(2).context("test recordings folder required")?), PathBuf::from(args.get(3).context("folder of videos required")?));
    let player = arg_value(args, "--player").context("--player required")?;
    // --most N: no more are started once so many were read.
    let most = arg_value(args, "--most").and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    let prof = load_profile(args)?;
    let lib = finals_core::import::Library::default();
    lib.open(&root);
    // --names A,B: other names the player had.
    if let Some(n) = arg_value(args, "--names") {
        lib.set_names(n.split(',').map(str::to_string).collect())?;
    }
    println!("{} new, {} waiting", lib.add(&folder)?, lib.waiting());
    // --slots N: readers side by side.
    // --level light|balanced|full, or --slots N: readers side by side.
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let level = arg_value(args, "--level").map_or(Ok(Default::default()), |v| serde_json::from_value(v.into()))?;
    let slots: Option<usize> = arg_value(args, "--slots").and_then(|v| v.parse().ok());
    match slots {
        Some(n) => lib.1.set_most(level, n),
        None => lib.1.set(level, cores, finals_core::crew::free_memory()),
    }
    println!("{} readers on {cores} processors", lib.1.most());
    // --change 4@60: that many readers after so many seconds.
    let change = arg_value(args, "--change").and_then(|v| v.split_once('@').and_then(|(n, s)| Some((n.parse::<usize>().ok()?, s.parse::<u64>().ok()?))));
    memory("before");
    let net = net_of(args);
    memory("with the card's reader");
    let t = Instant::now();
    let first = lib.waiting();
    let enough = || first - lib.waiting().min(first) >= most;
    let said = std::sync::Mutex::new((0u64, false));
    lib.read_waiting(&player, &prof, &enough, net.as_ref(), &|| false, &|going| {
        let s = t.elapsed().as_secs();
        let mut g = said.lock().unwrap();
        if let Some((n, _)) = change.filter(|c| s >= c.1 && !g.1) {
            g.1 = true;
            lib.1.set_most(level, n);
            println!("{s} s: {n} readers from now on");
        }
        if s >= g.0 + 15 {
            g.0 = s;
            println!("{s} s: {} waiting, {} being read, left {:?} s", lib.waiting(), going.len(), lib.left(going).map(|d| d.as_secs()));
            memory(&format!("at {s} s"));
        }
    })?;
    println!("read in {:.1} s", t.elapsed().as_secs_f32());
    // --stay: what's left of the memory afterwards, step by step.
    if args.iter().any(|a| a == "--stay") {
        use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapCompact};
        let pause = |s| std::thread::sleep(Duration::from_secs(s));
        memory("right after");
        pause(5);
        memory("5 s later");
        drop(net);
        pause(5);
        memory("without the card's reader");
        unsafe { HeapCompact(GetProcessHeap()?, HEAP_FLAGS(0)) };
        memory("heap tidied up");
        pause(20);
        memory("20 s later");
        return Ok(());
    }
    let view = lib.view(&[])?;
    let mut best: Option<(u32, &finals_core::store::SavedMoment, &finals_core::import::VideoView)> = None;
    for v in view.videos.iter().filter(|v| v.state != finals_core::import::State::Waiting) {
        println!("{} / {} {:?} {}", v.group, v.name, v.state, v.error.as_deref().unwrap_or(""));
        for m in v.found.iter().flat_map(|f| &f.moments) {
            println!("  {:?} x{} {:?} {:.0} s, score {}", m.moment.kind, m.moment.count, m.moment.weapons, (m.moment.to_ms - m.moment.from_ms) as f64 / 1000.0, m.moment.score);
            if best.is_none_or(|(s, ..)| m.moment.score > s) {
                best = Some((m.moment.score, m, v));
            }
        }
    }
    if let Some((_, m, v)) = best {
        let part = finals_core::export::Part { path: m.path.clone(), from_ms: m.moment.from_ms - v.at_ms, to_ms: Some(m.moment.to_ms - v.at_ms) };
        let scene: finals_core::scene::Scene = serde_json::from_str(r#"{"width":1920,"height":1080,"background":[13,13,13],"layers":[{"kind":"video","crop":{"x":0,"y":0,"w":1,"h":1},"place":{"x":0,"y":0,"w":1,"h":1}}]}"#)?;
        let out = finals_core::export::unique_path(&root, "best.mp4");
        finals_core::render::render(&[(part, &scene)], &[], &[], &[], &[], None, 0, &out, &mut |_| (), &|| false)?;
        println!("best moment, from {}: {}", v.name, out.display());
    }
    Ok(())
}

/// How the videos in a recordings folder are sorted, and the matches they add,
/// from what was read already. `--json <file>`: as the app's pages get it.
fn cmd_sorted(args: &[String]) -> Result<()> {
    let root = PathBuf::from(args.get(2).context("recordings folder required")?);
    let lib = finals_core::import::Library::default();
    lib.open(&root);
    let store = finals_core::store::Store::new(&root)?;
    let t = Instant::now();
    let view = lib.view(&store.spans())?;
    let first = t.elapsed();
    let t = Instant::now();
    let all = store.summaries_with(lib.matches(&store.spans())?);
    println!("sorted in {:.2} s, the list of matches in {:.2} s", first.as_secs_f32(), t.elapsed().as_secs_f32());
    for v in view.videos.iter().filter(|v| v.length_ms > finals_core::import::CLIP_MS || v.bucket == Some(finals_core::bucket::Bucket::Match)) {
        println!("{} / {} ({:.1} min): {:?} by {:?}", v.group, v.name, v.length_ms as f32 / 60_000.0, v.bucket, v.signs);
        for f in &v.found {
            let s = &f.summary;
            println!("  match {} twin {:?} counts {:?}: {:?} on {:?}, {:?}, {} elims, {} deaths", f.is_match, f.twin, s.video.as_ref().map(|x| x.counts), s.mode, s.map, s.result, s.totals.elims, s.totals.deaths);
        }
    }
    let clips = view.videos.iter().filter(|v| v.bucket == Some(finals_core::bucket::Bucket::Clip)).count();
    println!("{} videos, {clips} clips; {} matches, {} of them from videos", view.videos.len(), all.len(), all.iter().filter(|s| s.video.is_some()).count());
    if let Some(p) = arg_value(args, "--json") {
        std::fs::write(p, serde_json::to_vec(&serde_json::json!({ "old": view, "sessions": all }))?)?;
    }
    Ok(())
}

fn cmd_vod(args: &[String]) -> Result<()> {
    let file = PathBuf::from(args.get(2).context("video file required")?);
    let prof = load_profile(args)?;
    let player = arg_value(args, "--player").unwrap_or_default();
    if player.is_empty() {
        eprintln!("warning: no --player: elims and deaths can't be told apart from everyone else's");
    }
    let from = arg_value(args, "--from").and_then(|v| parse_secs(&v)).unwrap_or(0);
    let to = arg_value(args, "--to").and_then(|v| parse_secs(&v)).unwrap_or(i64::MAX);
    // The streamer's HUD isn't known: the game's defaults unless told.
    let mut layout: finals_core::layout::HudLayout = match arg_value(args, "--layout") {
        Some(p) => serde_json::from_str(&std::fs::read_to_string(p)?)?,
        None => Default::default(),
    };
    if let Some(s) = arg_value(args, "--hud-scale").and_then(|v| v.parse().ok()) {
        layout.hud_scale = s;
    }
    let reader = finals_core::video::VideoReader::open(&file)?;
    let (w, h) = reader.size();
    let dur = reader.duration_ms;
    eprintln!("{}: {w}x{h}, {}", file.display(), dur.map(|d| clock(d, 0)).unwrap_or_else(|| "unknown length".into()));
    // Report times: the file's own time, ending when it was last written.
    let modified = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
    let base = arg_value(args, "--start").and_then(|v| v.parse::<i64>().ok()).unwrap_or(modified - dur.unwrap_or(0));

    drop(reader);
    let threads = arg_value(args, "--threads").and_then(|v| v.parse::<usize>().ok()).unwrap_or_else(|| (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2) / 2).clamp(1, 6));
    let started = Instant::now();
    // --feed level|tilted: how the kill feed is drawn; found out otherwise.
    let feed = match arg_value(args, "--feed").as_deref() {
        Some("level") => Some(Feed::Level),
        Some("tilted") => Some(Feed::Tilted),
        _ => vod::feed_of(&file, &prof, &layout, &|| false)?,
    };
    println!("kill feed: {feed:?} ({:.1} s to tell)", started.elapsed().as_secs_f32());
    let net = net_of(args);
    let job = vod::Job { file: &file, player: &player, prof: &prof, layout, feed: feed.unwrap_or_else(|| Feed::likely(base)), base, from, to, threads, net: net.as_ref(), crew: None, kind: finals_core::crew::Kind::Match };
    let noted = std::sync::atomic::AtomicI64::new(60);
    let got = vod::read(&job, &|| false, &|ms| {
        let s = started.elapsed().as_secs() as i64;
        if s >= noted.load(Ordering::Relaxed) {
            noted.store(s + 60, Ordering::Relaxed);
            eprintln!("  {} of {} read ({:.1}x real time)", clock(ms, 0), dur.map(|d| clock(d, 0)).unwrap_or_default(), ms as f64 / 1000.0 / s.max(1) as f64);
        }
    })?;
    // --reads <dir>: what was read, for `replay`, and the reports.
    let reads_dir = arg_value(args, "--reads").map(PathBuf::from);
    if let Some(d) = &reads_dir {
        std::fs::create_dir_all(d)?;
        let mut f = std::io::BufWriter::new(std::fs::File::create(d.join("observations.jsonl"))?);
        for o in &got.observations {
            serde_json::to_writer(&mut f, o)?;
            f.write_all(b"\n")?;
        }
        f.flush()?;
    }
    let t_first = got.observations.first().map_or(base, |o| o.t_ms);
    let mut run = analysis(prof.clone(), &player, t_first);
    got.observations.iter().for_each(|o| run.feed(o));
    let (frames, reads, ocr_time, last_t) = (got.frames, got.reads, got.ocr_time, got.last_t);
    let mut sessions = run.finish(last_t);
    println!("a frame: {}", got.spent.iter().map(|(k, t)| format!("{k} {:.1} ms", t.as_secs_f64() * 1000.0 / frames.max(1) as f64)).collect::<Vec<_>>().join(", "));
    let wall = started.elapsed().as_secs_f64();
    let video_s = (last_t - base - from) as f64 / 1000.0;
    if let Some(d) = &reads_dir {
        std::fs::write(d.join("reports.json"), serde_json::to_vec_pretty(&sessions)?)?;
    }

    // --out <dir>: save the reports, with the video as their footage.
    if let Some(out) = arg_value(args, "--out") {
        let store = finals_core::store::Store::new(Path::new(&out))?;
        let name = format!("vod_{}", file.file_name().map(|n| n.to_string_lossy().replace(' ', "_")).unwrap_or_else(|| "video.mp4".into()));
        let dest = store.chunk_path(&name);
        if !dest.exists() && std::fs::hard_link(&file, &dest).is_err() && !args.iter().any(|a| a == "--no-copy") {
            eprintln!("copying the video into {}...", dest.display());
            std::fs::copy(&file, &dest)?;
        }
        let chunk = finals_core::session::ChunkRef { file: name, start_ms: base, end_ms: base + dur.unwrap_or(last_t - base) };
        for s in &mut sessions {
            s.chunks = vec![chunk.clone()];
            store.save_session(s)?;
            eprintln!("saved {} to {}", s.id, out);
        }
    }
    print_sessions(&sessions, t_first);
    println!(
        "\n== {:.0} s of video in {:.0} s ({:.1}x real time): {frames} frames, {reads} region reads, {:.1} ms per read",
        video_s,
        wall,
        video_s / wall.max(0.001),
        ocr_time.as_secs_f64() * 1000.0 / reads.max(1) as f64
    );
    Ok(())
}

/// How alike two pictures are, by their brightness: PSNR in dB, and SSIM over
/// blocks of 8 by 8.
fn likeness(a: &Image, b: &Image) -> (f64, f64) {
    let (w, h) = (a.width.min(b.width) as usize, a.height.min(b.height) as usize);
    let luma = |i: &Image, x: usize, y: usize| {
        let p = &i.bgra[(y * i.width as usize + x) * 4..][..3];
        p[0] as f64 * 0.0722 + p[1] as f64 * 0.7152 + p[2] as f64 * 0.2126
    };
    let (mut err, mut ssim, mut blocks) = (0.0, 0.0, 0.0);
    for by in (0..h - 7).step_by(8) {
        for bx in (0..w - 7).step_by(8) {
            let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for y in by..by + 8 {
                for x in bx..bx + 8 {
                    let (p, q) = (luma(a, x, y), luma(b, x, y));
                    sa += p;
                    sb += q;
                    saa += p * p;
                    sbb += q * q;
                    sab += p * q;
                }
            }
            err += saa + sbb - 2.0 * sab;
            let (ma, mb) = (sa / 64.0, sb / 64.0);
            let (va, vb, cov) = (saa / 64.0 - ma * ma, sbb / 64.0 - mb * mb, sab / 64.0 - ma * mb);
            ssim += (2.0 * ma * mb + 6.5025) * (2.0 * cov + 58.5225) / ((ma * ma + mb * mb + 6.5025) * (va + vb + 58.5225));
            blocks += 1.0;
        }
    }
    (10.0 * (255.0f64 * 255.0 * 64.0 * blocks / err.max(1e-6)).log10(), ssim / blocks)
}

fn cmd_codecs(args: &[String]) -> Result<()> {
    use finals_core::encoder::EncoderConfig;
    use finals_core::encoder_hw::HwEncoder;
    use finals_core::video::VideoReader;
    use std::sync::atomic::AtomicI64;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    let video = Path::new(args.get(2).context("video")?);
    let dir = PathBuf::from(args.get(3).context("out dir")?);
    std::fs::create_dir_all(&dir)?;
    let number = |key, or: i64| arg_value(args, key).and_then(|v| v.parse().ok()).unwrap_or(or);
    let (from, secs) = (number("--from", 0) * 1000, number("--secs", 15));
    let (w, h) = VideoReader::open(video)?.size();
    let p = Quality::High.preset();
    if (w, h) != (1920, p.height) {
        anyhow::bail!("a 1080p video is needed, this is {w}x{h}");
    }
    let at: Vec<i64> = (0..secs * p.fps as i64).map(|i| i * 1000 / p.fps as i64).collect();
    let there: Vec<i64> = at.iter().map(|t| t + from).collect();
    println!("{} at {} s, {secs} s, 1080p{}", video.display(), from / 1000, p.fps);
    println!("{:<12} {:>7} {:>8} {:>8} {:>8} {:>8}", "", "Mbit/s", "PSNR", "worst", "SSIM", "worst");
    for (name, av1, share) in [("H.264", false, 1.0), ("AV1 50%", true, 0.5), ("AV1 60%", true, 0.6), ("AV1 70%", true, 0.7), ("AV1 100%", true, 1.0)] {
        let out = dir.join(format!("{}.mp4", name.replace(['.', ' ', '%'], "")));
        let (device, context) = windows_capture::d3d11::create_d3d_device()?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let mut ring = Vec::new();
        for _ in 0..12 {
            let mut tex = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            ring.push((tex.context("no texture")?, Arc::new(AtomicI64::new(0))));
        }
        let cfg = EncoderConfig { src_width: w, src_height: h, out_width: w, out_height: h, fps: p.fps, bitrate: (p.bitrate as f64 * share) as u32, audio: false, av1 };
        let mut enc = HwEncoder::new(&out, cfg, &device)?;
        // The time each picture has in the source: not every video is an even 60 fps.
        let mut taken = Vec::new();
        VideoReader::open(video)?.frames_at(&there, &|| false, &mut |i, t, img| {
            taken.push(t);
            let slot = loop {
                if let Some(s) = ring.iter().find(|s| s.1.load(Ordering::Acquire) == 0) {
                    break s;
                }
                if enc.failed() {
                    anyhow::bail!("the encoder failed: {:?}", enc.fail_reason());
                }
                std::thread::sleep(Duration::from_millis(1));
            };
            slot.1.store(1, Ordering::Release);
            unsafe { context.UpdateSubresource(&slot.0, 0, None, img.bgra.as_ptr() as *const _, img.width * 4, 0) };
            enc.send_frame(&slot.0, i as i64 * 10_000_000 / p.fps as i64, slot.1.clone())
        })?;
        enc.finish()?;
        // Side by side again, every tenth picture.
        let made: Vec<i64> = at.iter().copied().take(taken.len()).step_by(10).collect();
        let src: Vec<i64> = taken.iter().copied().step_by(10).collect();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Image>(4);
        let from_file = video.to_path_buf();
        let reader = std::thread::spawn(move || VideoReader::open(&from_file)?.frames_at(&src, &|| false, &mut |_, _, img| tx.send(img).map_err(|e| anyhow!("{e}"))));
        let mut all = Vec::new();
        VideoReader::open(&out)?.frames_at(&made, &|| false, &mut |_, _, img| {
            if let Ok(s) = rx.recv() {
                all.push(likeness(&s, &img));
            }
            Ok(())
        })?;
        drop(rx);
        let _ = reader.join();
        let n = all.len().max(1) as f64;
        let mean = |f: fn(&(f64, f64)) -> f64| all.iter().map(f).sum::<f64>() / n;
        let least = |f: fn(&(f64, f64)) -> f64| all.iter().map(f).fold(f64::MAX, f64::min);
        let rate = out.metadata()?.len() as f64 * 8.0 / secs as f64 / 1e6;
        println!("{name:<12} {rate:>7.2} {:>8.2} {:>8.2} {:>8.4} {:>8.4}", mean(|l| l.0), least(|l| l.0), mean(|l| l.1), least(|l| l.1));
    }
    Ok(())
}

fn cmd_capture_test(args: &[String]) -> Result<()> {
    let exe = args.get(2).context("process name required")?;
    let secs: u64 = args.get(3).context("seconds required")?.parse()?;
    let out = PathBuf::from(args.get(4).context("out dir required")?);
    let quality = match arg_value(args, "--quality").as_deref() {
        Some("medium") => Quality::Medium,
        Some("high") => Quality::High,
        Some("max") => Quality::Max,
        _ => Quality::Low,
    };
    let engine = match arg_value(args, "--engine").as_deref() {
        Some("hardware") | Some("hw") => CaptureEngine::Hardware,
        _ => CaptureEngine::Standard,
    };
    let chunk_seconds: u32 = arg_value(args, "--chunk").and_then(|s| s.parse().ok()).unwrap_or(30);
    let audio_on = !args.iter().any(|a| a == "--no-audio");
    // --mic mixes in the default microphone, --mic=<device id> a chosen one.
    let mic = args.iter().find_map(|a| if a == "--mic" { Some(String::new()) } else { a.strip_prefix("--mic=").map(str::to_string) }).filter(|_| audio_on);
    std::fs::create_dir_all(&out)?;
    let (pid, hwnd) = game::find_game_window(exe).ok_or_else(|| anyhow!("no window for {exe}"))?;
    println!("capturing {exe} pid={pid} size={:?}", game::window_size(hwnd));

    let (ocr_tx, ocr_rx) = crossbeam_channel::bounded::<OcrFrame>(1);
    let (audio_tx, audio_rx) = crossbeam_channel::bounded(2000);
    let (ev_tx, ev_rx) = crossbeam_channel::unbounded();
    let shared = Arc::new(Shared::new(
        RecordConfig { preset: quality.preset(), audio: audio_on, chunk_seconds, chunks_dir: out.clone(), engine, av1: args.iter().any(|a| a == "--av1") },
        ocr_tx,
        audio_rx,
        ev_tx,
    ));
    shared.want_record.store(true, Ordering::Relaxed);
    println!("engine requested: {engine:?}, quality {quality:?}, chunk {chunk_seconds}s, audio {audio_on}, mic {mic:?}");
    let cpu0 = process_cpu_100ns();
    let wall0 = Instant::now();
    let audio_stop = Arc::new(AtomicBool::new(false));
    let audio_thread = audio::spawn(audio_tx, audio_stop.clone(), Arc::new(parking_lot::Mutex::new(mic.clone().map(|device| audio::MicSetup { device, volume: 100 }))), None);
    let fps = quality.preset().fps as u64;
    let cs = Settings::new(
        Window::from_raw_hwnd(hwnd.0),
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(Duration::from_micros(1_000_000 / fps * 9 / 10)),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        shared.clone(),
    );
    let control = Capture::start_free_threaded(cs).map_err(|e| anyhow!("{e}"))?;

    // OCR a couple of grabs on the side to exercise that path too.
    let ocr_thread = std::thread::spawn(move || -> Result<u32> {
        let ocr = Ocr::new()?;
        let prof = HudProfile::default_profile();
        let mut n = 0;
        let full = prof.region("full").unwrap().clone();
        while let Ok(f) = ocr_rx.recv_timeout(Duration::from_secs(3)) {
            let t = Instant::now();
            let lines = ocr.recognize(&f.image, full.rect, 1.0, f.image.width, f.image.height)?;
            if n < 2 {
                println!("OCR full frame {}x{}: {} lines in {:.0} ms; first: {:?}", f.image.width, f.image.height, lines.len(), t.elapsed().as_secs_f32() * 1000.0, lines.first().map(|l| &l.text));
            }
            n += 1;
        }
        Ok(n)
    });

    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        std::thread::sleep(Duration::from_millis(500));
        while let Ok(ev) = ev_rx.try_recv() {
            match ev {
                CaptureEvent::ChunkStarted { file, .. } => println!("chunk started {file} [{}]", shared.active_engine.lock()),
                CaptureEvent::ChunkFinished(c) => {
                    println!("chunk finished {} ({:.1}s)", c.file, (c.end_ms - c.start_ms) as f32 / 1000.0);
                    if let Some(p) = shared.last_perf.lock().clone() {
                        println!("  perf {}", p.line());
                    }
                }
                CaptureEvent::Error(e) => println!("ERROR {e}"),
                CaptureEvent::Closed => println!("window closed"),
            }
        }
    }
    shared.want_record.store(false, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(300));
    control.stop().map_err(|e| anyhow!("{e}"))?;
    audio_stop.store(true, Ordering::Relaxed);
    let _ = audio_thread.join();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match ev_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(CaptureEvent::ChunkFinished(c)) => {
                println!("chunk finished {} ({:.1}s)", c.file, (c.end_ms - c.start_ms) as f32 / 1000.0);
                break;
            }
            Ok(CaptureEvent::Error(e)) => println!("ERROR {e}"),
            Ok(_) => {}
            Err(_) => {}
        }
    }
    if let Some(p) = shared.last_perf.lock().clone() {
        println!("  perf (last chunk) {}", p.line());
    }
    let cpu = (process_cpu_100ns() - cpu0) as f64 / 1e7;
    let wall = wall0.elapsed().as_secs_f64();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    println!("process CPU: {cpu:.1} s over {wall:.1} s = {:.2}% of one core ({:.2}% of {cores} cores)", cpu / wall * 100.0, cpu / wall / cores * 100.0);
    println!("frames encoded: {}, dropped: {}", shared.frames_encoded.load(Ordering::Relaxed), shared.frames_dropped.load(Ordering::Relaxed));
    drop(shared);
    match ocr_thread.join() {
        Ok(Ok(n)) => println!("ocr passes: {n}"),
        Ok(Err(e)) => println!("ocr error: {e:#}"),
        Err(_) => println!("ocr thread panicked"),
    }
    Ok(())
}

/// User + kernel CPU time of this process, in 100 ns units.
fn process_cpu_100ns() -> i64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() {
            return 0;
        }
    }
    let f = |t: FILETIME| ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64;
    f(k) + f(u)
}

/// A reference (16:9 1080p) frame drawn the way the game would draw it at
/// another size, aspect ratio and HUD layout: menus in the menu box, the HUD
/// regions pinned to their corners of the HUD box. `hud`: 0 a menu screen
/// (no HUD), 1 the scoreboard over play (killfeed and clock), 2 play.
fn warp(src: &Image, prof: &HudProfile, l: &finals_core::layout::HudLayout, w: u32, h: u32, hud_level: u8) -> Image {
    use finals_core::layout::Geometry;
    let g = Geometry::new(&finals_core::layout::for_frame(*l, w, h), w, h);
    let hud: Vec<([f32; 4], [f32; 2])> = ["killfeed", "top", "chat", "center"]
        .iter()
        // Over a scoreboard the reference's HUD corners hold board headers
        // too: drawn as the menu only.
        .filter(|_| hud_level >= 2)
        .filter_map(|n| Some((prof.region(n)?.rect, finals_core::ocr::hud_anchor(n)?)))
        .collect();
    let inside = |q: [f32; 2], r: &[f32; 4]| q[0] >= r[0] && q[0] < r[0] + r[2] && q[1] >= r[1] && q[1] < r[1] + r[3];
    let (sw, sh) = (src.width as f32, src.height as f32);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let f = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            let p = hud.iter().find_map(|(r, a)| Some(g.unpoint(f, Some(*a))).filter(|q| inside(*q, r))).or_else(|| {
                let q = g.unpoint(f, None);
                // The reference's HUD isn't at its menu place here.
                // Over a scoreboard the board shows there (the reference's
                // killfeed covered it; its copy stays).
                (hud_level < 2 || g.hud_matches_ui() || !hud.iter().any(|(r, _)| inside(q, r))).then_some(q)
            });
            let o = ((y * w + x) * 4) as usize;
            out[o + 3] = 255;
            let Some(q) = p.filter(|q| (0.0..1.0).contains(&q[0]) && (0.0..1.0).contains(&q[1])) else { continue };
            let (px, py) = (q[0] * sw - 0.5, q[1] * sh - 0.5);
            let (xa, ya) = (px.floor().max(0.0), py.floor().max(0.0));
            let (fx, fy) = ((px - xa).clamp(0.0, 1.0), (py - ya).clamp(0.0, 1.0));
            let (xa, ya) = (xa as u32, ya as u32);
            let (xb, yb) = ((xa + 1).min(src.width - 1), (ya + 1).min(src.height - 1));
            for c in 0..3 {
                let at = |x: u32, y: u32| src.bgra[((y * src.width + x) * 4) as usize + c] as f32;
                let v = (at(xa, ya) * (1.0 - fx) + at(xb, ya) * fx) * (1.0 - fy) + (at(xa, yb) * (1.0 - fx) + at(xb, yb) * fx) * fy;
                out[o + c] = v.round() as u8;
            }
        }
    }
    Image { width: w, height: h, bgra: out }
}

/// Words per region, for comparing reads.
fn region_words(obs: &[Observation]) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut m = std::collections::BTreeMap::new();
    for o in obs {
        let v: &mut Vec<String> = m.entry(o.region.clone()).or_default();
        v.extend(o.lines.iter().flat_map(|l| l.words.iter().map(|w| finals_core::text::norm_alnum(&w.text))).filter(|w| w.len() >= 2));
    }
    m
}

/// `layouts <frames_dir|diag_dir>... [--n N]`: real frames re-drawn at other
/// resolutions, aspect ratios and HUD layouts, read back, and compared with
/// the read of the frame itself (share of its words found, per region).
fn cmd_layouts(args: &[String]) -> Result<()> {
    use finals_core::layout::HudLayout;
    let prof = load_profile(args)?;
    let n: usize = arg_value(args, "--n").and_then(|v| v.parse().ok()).unwrap_or(30);
    let mut frames: Vec<PathBuf> = Vec::new();
    for d in args[2..].iter().take_while(|a| !a.starts_with("--")) {
        let d = PathBuf::from(d);
        let d = if d.join("frames").is_dir() { d.join("frames") } else { d };
        let mut v: Vec<PathBuf> = std::fs::read_dir(&d)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
        v.sort();
        let step = (v.len() as f32 / n as f32).max(1.0);
        frames.extend((0..n).map(|i| (i as f32 * step) as usize).filter(|&i| i < v.len()).map(|i| v[i].clone()));
    }
    let r169 = 16.0 / 9.0;
    let variants: Vec<(&str, HudLayout, u32, u32)> = vec![
        ("1440p 16:9", HudLayout::default(), 2560, 1440),
        ("4K 16:9", HudLayout::default(), 3840, 2160),
        ("720p 16:9", HudLayout::default(), 1280, 720),
        ("21:9 HUD fill", HudLayout::default(), 3440, 1440),
        ("21:9 HUD 16:9", HudLayout { hud_aspect: Some(r169), ..Default::default() }, 3440, 1440),
        ("21:9 1080p fill", HudLayout::default(), 2560, 1080),
        ("32:9 HUD fill", HudLayout::default(), 5120, 1440),
        ("16:10 fill", HudLayout::default(), 1920, 1200),
        ("4:3 native", HudLayout::default(), 1440, 1080),
        ("4:3 stretched", HudLayout { render_aspect: Some(4.0 / 3.0), ..Default::default() }, 1920, 1080),
        ("HUD scale 80%", HudLayout { hud_scale: 0.8, ..Default::default() }, 1920, 1080),
        ("HUD scale 120%", HudLayout { hud_scale: 1.2, ..Default::default() }, 1920, 1080),
        ("21:9 fill 90%", HudLayout { hud_scale: 0.9, ..Default::default() }, 3440, 1440),
    ];
    let ocr = Ocr::new()?;
    let regions = ["killfeed", "top", "center", "chat", "full", "sb_rows", "sb_rs"];
    // [variant][region] = (found, total)
    let mut score = vec![vec![(0usize, 0usize); regions.len()]; variants.len()];
    let mut counts = [0usize; 3];
    for (fi, f) in frames.iter().enumerate() {
        let src = load_image(f)?;
        if (src.width, src.height) != (1920, 1080) {
            continue;
        }
        // Two reads each: the killfeed alternates between its two readings.
        let read2 = |img: Image, l: &HudLayout| -> Result<[std::collections::BTreeMap<String, Vec<String>>; 2]> {
            let raw = std::sync::Arc::new(img);
            let frame = finals_core::ocr::prepare(&raw, l);
            Ok([region_words(&ocr_all_regions(&ocr, &prof, &frame, 0)?), region_words(&ocr_all_regions(&ocr, &prof, &frame, 0)?)])
        };
        let own = read2(src.clone(), &HudLayout::default())?;
        let board = own[0].get("full").is_some_and(|w| w.iter().filter(|x| ["COMBAT", "SUPPORT", "OBJECTIVE"].contains(&x.as_str())).count() >= 2);
        // In play: the match clock shows.
        let playing = own[0].get("top").is_some_and(|w| w.iter().any(|x| (3..=4).contains(&x.len()) && x.chars().all(|c| c.is_ascii_digit())));
        let hud_level = if board { 1 } else if playing { 2 } else { 0 };
        counts[hud_level as usize] += 1;
        let mut baselines: std::collections::HashMap<u32, [std::collections::BTreeMap<String, Vec<String>>; 2]> = std::collections::HashMap::new();
        for (vi, (_, l, w, h)) in variants.iter().enumerate() {
            // Against a plain 16:9 frame of the same height (as soft as this
            // one): what's left is the layout, not the resolution. "vs 1080p"
            // rows compare with the frame itself.
            // (the height the 16:9 layout is drawn at: 16:10 and 4:3 draw it
            // smaller than the screen).
            let drawn = (*h as f32 * ((*w as f32 / *h as f32) / (16.0 / 9.0)).min(1.0)).round() as u32 / 2 * 2;
            // --hud-sized: HUD scale rows against the HUD's drawn size (their
            // HUD columns only mean anything then).
            let scaled = args.iter().any(|a| a == "--hud-sized") && variants[vi].0.contains("scale");
            let bh = if scaled { (drawn as f32 * l.hud_scale).round() as u32 / 2 * 2 } else if variants[vi].0.ends_with("16:9") || variants[vi].0.contains("stretched") || variants[vi].0.contains("scale") { 1080 } else { drawn };
            if !baselines.contains_key(&bh) {
                let b = if bh == 1080 { own.clone() } else { read2(warp(&src, &prof, &HudLayout::default(), bh * 16 / 9, bh, hud_level), &HudLayout::default())? };
                baselines.insert(bh, b);
            }
            let base = baselines[&bh].clone();
            let img = warp(&src, &prof, l, *w, *h, hud_level);
            if let Some(d) = arg_value(args, "--dump") {
                let _ = img.save_bmp(&PathBuf::from(d).join(format!("{fi}_{}.bmp", variants[vi].0.replace([' ', ':', '%'], "_"))));
            }
            let got = read2(img, l)?;
            if args.iter().any(|a| a == "--words") {
                for r in ["sb_rows"] {
                    println!("{} {r}
  want {:?}
  got  {:?}", variants[vi].0, base[0].get(r), got[0].get(r));
                }
            }
            for (ri, r) in regions.iter().enumerate().filter(|(_, r)| match **r {
                // Only where the game shows them: the scoreboard regions over a
                // board, the HUD in play.
                "full" => true,
                "killfeed" | "top" | "center" | "chat" => hud_level >= 2,
                _ => board,
            }).flat_map(|x| [(x, 0), (x, 1)]).map(|((ri, r), k)| ((ri, k), r)) {
                let (ri, k) = ri;
                let want = base[k].get(*r).cloned().unwrap_or_default();
                let mut have = got[k].get(*r).cloned().unwrap_or_default();
                let mut found = 0;
                for x in &want {
                    if let Some(i) = have.iter().position(|y| y == x) {
                        have.swap_remove(i);
                        found += 1;
                    }
                }
                if found < want.len() && arg_value(args, "--miss").is_some_and(|m| variants[vi].0 == m) {
                    println!("{fi} {} k{k} {r}: lost {}/{}: left {:?}", f.display(), want.len() - found, want.len(), have);
                }
                score[vi][ri].0 += found;
                score[vi][ri].1 += want.len();
            }
        }
        eprint!("\r{}/{} frames", fi + 1, frames.len());
    }
    eprintln!();
    println!("frames: {} menu, {} scoreboard, {} play", counts[0], counts[1], counts[2]);
    print!("{:<18}", "layout");
    for r in regions {
        print!("{r:>10}");
    }
    println!("{:>10}", "all");
    for (vi, (name, ..)) in variants.iter().enumerate() {
        print!("{name:<18}");
        for (f, t) in &score[vi] {
            if *t == 0 { print!("{:>10}", "-") } else { print!("{:>9.1}%", 100.0 * *f as f32 / *t as f32) }
        }
        let (f, t) = score[vi].iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        println!("{:>9.1}%", 100.0 * f as f32 / t.max(1) as f32);
    }
    Ok(())
}

fn cmd_health(args: &[String]) -> Result<()> {
    let target = PathBuf::from(args.get(2).context("usage: health <chunks_dir|file.mp4> [--json] [--picture]")?);
    let reports = finals_core::health::check_path(&target)?;
    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&reports)?);
    } else {
        println!("{}", finals_core::health::format_table(&reports));
    }
    // --picture: decode a few frames of each file and look at them (the
    // check run on the first Hardware chunk of each run).
    if args.iter().any(|a| a == "--picture") {
        let files: Vec<PathBuf> = if target.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(&target)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))).collect();
            v.sort();
            v
        } else {
            vec![target.clone()]
        };
        for f in files {
            let t0 = Instant::now();
            let r = finals_core::health::check_picture(&f);
            println!("picture {:<36} {} ({} ms)", f.file_name().unwrap_or_default().to_string_lossy(), r.err().unwrap_or_else(|| "ok".into()), t0.elapsed().as_millis());
            println!("        {}", finals_core::mp4info::inspect(&f).summary());
        }
    }
    Ok(())
}

/// Draws `clips` (file, from ms, to ms, and again) into one video.
fn draw(edit: &str, out: &str, clips: &[String], transitions: bool, accents: &[finals_core::accent::Accent], music: Option<&finals_core::music::Track>) -> Result<()> {
    use base64::Engine;
    #[derive(serde::Deserialize)]
    struct Edit {
        scene: finals_core::scene::Scene,
        pictures: Vec<String>,
        /// The lines that show in each clip, counted in its file.
        #[serde(default)]
        captions: Vec<Vec<Said>>,
    }
    #[derive(serde::Deserialize)]
    struct Said {
        from_ms: i64,
        to_ms: i64,
        index: usize,
        place: finals_core::scene::Rect,
    }
    let e: Edit = serde_json::from_str(&std::fs::read_to_string(edit)?)?;
    let pictures = e.pictures.iter().map(|p| finals_core::render::picture(&base64::engine::general_purpose::STANDARD.decode(p)?)).collect::<Result<Vec<_>>>()?;
    let shots = clips
        .chunks(3)
        .map(|c| {
            let [video, from, to] = c else { anyhow::bail!("each clip is <video.mp4> <from ms> <to ms>") };
            Ok((finals_core::export::Part { path: video.into(), from_ms: from.parse()?, to_ms: Some(to.parse()?) }, &e.scene))
        })
        .collect::<Result<Vec<_>>>()?;
    let joins: Vec<usize> = if transitions { (1..shots.len()).collect() } else { Vec::new() };
    let tick = finals_core::clip::TICKS_PER_MS;
    let captions: Vec<Vec<_>> = e.captions.iter().map(|c| c.iter().map(|c| finals_core::captions::Caption { from: c.from_ms * tick, to: c.to_ms * tick, index: c.index, place: c.place }).collect()).collect();
    let t = Instant::now();
    finals_core::render::render(&shots, &joins, accents, &captions, &pictures, music, 0, out.as_ref(), &mut |_| {}, &|| false)?;
    println!("made in {:.1} s: {:?}", t.elapsed().as_secs_f32(), finals_core::health::check_file(out.as_ref()));
    Ok(())
}

fn main() -> Result<()> {
    finals_core::logging::init(None);
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let args: Vec<String> = std::env::args().collect();
    fn cmd_align(args: &[String]) -> anyhow::Result<()> {
        // hud-replay align <session.json> <chunks_dir> [out.json]
        let (Some(src), Some(dir)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: align <session.json> <chunks_dir> [out.json]") };
        let mut s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(src)?)?;
        let before: Vec<i64> = s.matches.iter().flat_map(|m| m.events.iter().filter(|e| e.kind == finals_core::session::EventKind::Death).map(|e| e.t_ms)).collect();
        let t = std::time::Instant::now();
        let n = finals_core::align::align_deaths(&mut s, |f| std::path::Path::new(dir).join(f), &|| false)?;
        let after: Vec<i64> = s.matches.iter().flat_map(|m| m.events.iter().filter(|e| e.kind == finals_core::session::EventKind::Death).map(|e| e.t_ms)).collect();
        for (a, b) in before.iter().zip(&after) {
            println!("{:8.1} -> {:8.1}  ({:+.1}s)", (a - s.started_ms) as f64 / 1000.0, (b - s.started_ms) as f64 / 1000.0, (b - a) as f64 / 1000.0);
        }
        println!("{n} moved in {:.1}s", t.elapsed().as_secs_f32());
        if let Some(out) = args.get(4) {
            std::fs::write(out, serde_json::to_string_pretty(&s)?)?;
        }
        Ok(())
    }
    match args.get(1).map(|s| s.as_str()) {
        Some("ocr") => cmd_ocr(&args),
        Some("replay") => cmd_replay(&args),
        Some("vod") => cmd_vod(&args),
        Some("old") => cmd_old(&args),
        Some("sorted") => cmd_sorted(&args),
        Some("capture-test") => cmd_capture_test(&args),
        Some("check") => cmd_check(&args),
        Some("youtube") => cmd_youtube(&args),
        Some("health") => cmd_health(&args),
        Some("align") => cmd_align(&args),
        Some("kfbench") => {
            // hud-replay kfbench <frames dir> [--every N]: the killfeed read as
            // the app reads it vs from its team-coloured ink, frame by frame.
            let dir = PathBuf::from(args.get(2).context("frames dir required")?);
            let every: usize = arg_value(&args, "--every").and_then(|v| v.parse().ok()).unwrap_or(1);
            let prof = load_profile(&args)?;
            let ocr = Ocr::new()?;
            let r = prof.def.regions.get("killfeed").context("no killfeed region")?.clone();
            let mut files: Vec<_> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            files.sort();
            let (mut na, mut nb, mut nf) = (0usize, 0usize, 0usize);
            let (mut only_a, mut only_b) = (0usize, 0usize);
            let (mut ta, mut tb) = (0f32, 0f32);
            for p in files.iter().step_by(every) {
                let img = load_image(p)?;
                let t = Instant::now();
                let a = ocr.recognize(&img.crop_scaled(r.rect, r.scale), r.rect, r.scale, img.width, img.height)?;
                ta += t.elapsed().as_secs_f32();
                let t = Instant::now();
                let b = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, r.rect, r.scale)?;
                tb += t.elapsed().as_secs_f32();
                let (ra, rb) = (finals_core::detector::killfeed_rows(&a), finals_core::detector::killfeed_rows(&b));
                nf += 1;
                na += ra.len();
                nb += rb.len();
                let has = |rs: &[(String, String)], r: &(String, String)| rs.iter().any(|x| finals_core::text::name_similarity(&x.0, &r.0) >= 0.6 && finals_core::text::name_similarity(&x.1, &r.1) >= 0.6);
                only_a += ra.iter().filter(|r| !has(&rb, r)).count();
                only_b += rb.iter().filter(|r| !has(&ra, r)).count();
                if args.iter().any(|a| a == "--raw") {
                    for (tag, ls) in [("app", &a), ("ink", &b)] {
                        for l in ls.iter() {
                            println!("   {tag} raw: {}", l.words.iter().map(|w| format!("{}@{:.3}{}", w.text, w.x, if w.rgb.is_some() { "c" } else { "" })).collect::<Vec<_>>().join("  "));
                        }
                    }
                }
                if ra != rb {
                    println!("{}", p.file_name().unwrap().to_string_lossy());
                    println!("   app: {:?}", ra);
                    println!("   ink: {:?}", rb);
                }
            }
            println!("only app {only_a}, only ink {only_b}");
            println!("{nf} frames: app {na} rows ({:.1} ms/frame), ink {nb} rows ({:.1} ms/frame)", ta * 1000.0 / nf as f32, tb * 1000.0 / nf as f32);
            Ok(())
        }
        Some("postmatch") => {
            // hud-replay postmatch <root> <session id>: the post-match footage
            // work (alignment, map art, results screens) on a saved report.
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: postmatch <root> <session id>") };
            finals_core::taught::open(std::path::Path::new(root));
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let t = std::time::Instant::now();
            let r = finals_core::postmatch::run(&store, id, &|| false)?;
            let s = store.load_session(id)?;
            println!("{} in {:.0}s; aligned {} art {} results {}", if r.is_some() { "changed" } else { "unchanged" }, t.elapsed().as_secs_f32(), s.aligned, s.art, s.results);
            if let Some(r) = &s.ranked {
                println!("ranked: placement {:?} base {:?} perf {:?} RS {:?} -> {:?} total {:?} check {:?}", r.placement, r.base, r.perf_bonus, r.rs_start, r.rs_after, r.total, r.check);
            }
            Ok(())
        }
        Some("rewatch") => {
            // hud-replay rewatch <root> <session id>: fill in what older
            // versions didn't read, from the footage of a saved report.
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: rewatch <root> <session id>") };
            finals_core::taught::open(std::path::Path::new(root));
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let due = finals_core::rewatch::pending(&store, &store.load_session(id)?);
            let t = std::time::Instant::now();
            let r = finals_core::rewatch::run(&store, id, &|| false)?;
            let s = store.load_session(id)?;
            let kills = || s.matches.iter().flat_map(|m| &m.kills);
            println!("{} in {:.1}s (due: {due}); {} of {} kill feed rows have a weapon; done {:?}", if r.is_some() { "changed" } else { "unchanged" }, t.elapsed().as_secs_f32(), kills().filter(|k| k.weapon.is_some()).count(), kills().count(), s.rewatched);
            Ok(())
        }
        Some("rebuild") => {
            // hud-replay rebuild <session.json> [out.json]: re-run the lobby and
            // tally passes on a saved session (after detection rule changes).
            let Some(src) = args.get(2) else { anyhow::bail!("usage: rebuild <session.json> [out.json]") };
            let mut s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(src)?)?;
            s.recompute();
            for m in &s.matches {
                for k in m.kills.iter().filter(|k| k.revive && !k.duplicate) {
                    println!("{:7.1}  {} revived {}", (k.t_ms - m.started_ms) as f64 / 1000.0, k.killer.as_deref().unwrap_or("?"), k.victim.as_deref().unwrap_or("?"));
                }
            }
            println!("revives: {}", s.totals.revives);
            if let Some(out) = args.get(3) {
                std::fs::write(out, serde_json::to_string_pretty(&s)?)?;
            }
            Ok(())
        }
        Some("perf") => {
            // hud-replay perf <frame.jpg>...: read the game's performance
            // overlay the way the overhead test does (crop, 4x, parse).
            let prof = load_profile(&args)?;
            let ocr = Ocr::new()?;
            for p in args.iter().skip(2).filter(|a| !a.starts_with("--")) {
                let img = load_image(std::path::Path::new(p))?;
                let [x0, y0, x1, y1] = finals_core::capture::PERF_STRIP;
                let crop = img.crop_scaled([x0, y0, x1 - x0, y1 - y0], 1.0);
                let r = finals_core::hud::RegionDef { rect: [0.0, 0.0, 1.0, 1.0], scale: 4.0, every_ms: 1000, boost_ms: None };
                let lines = finals_core::ocr::recognize_region(&ocr, &prof, "perf", &r, &crop)?;
                if args.iter().any(|a| a == "--raw") {
                    let mut w: Vec<_> = lines.iter().flat_map(|l| l.words.iter()).collect();
                    w.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
                    println!("  {}", w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" | "));
                }
                println!("{p}: {:?}", finals_core::overhead::parse_overlay(&lines));
            }
            Ok(())
        }
        Some("upgrade") => {
            // hud-replay upgrade <recordings_root>: the startup self-healing
            // pass (rebuild old reports, fold results-screen echoes).
            let Some(root) = args.get(2) else { anyhow::bail!("usage: upgrade <recordings_root>") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            for id in store.upgrade_sessions() {
                println!("rebuilt {id}");
            }
            for id in store.heal_ranked() {
                println!("ranked healed {id}");
            }
            Ok(())
        }
        Some("post") => {
            // hud-replay post <recordings_root> <session_id> [--force]
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: post <recordings_root> <session_id> [--force]") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            if args.iter().any(|a| a == "--force") {
                let mut s = store.load_session(id)?;
                s.art = 0;
                store.save_session(&s)?;
            }
            let t = std::time::Instant::now();
            let r = finals_core::postmatch::run(&store, id, &|| false)?;
            println!("done in {:.1}s, times changed: {}", t.elapsed().as_secs_f32(), r.is_some());
            println!("{:#?}", store.map_art());
            Ok(())
        }
        Some("layouts") => cmd_layouts(&args),
        // results <root> <id>: the results screens read from the footage
        // (printed, not saved).
        Some("results") => {
            let (root, id) = (args.get(2).context("root")?, args.get(3).context("id")?);
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let t = std::time::Instant::now();
            let sigs = finals_core::postmatch::read_results(&s, &|f: &str| store.chunk_path(f), &|| false)?;
            for g in sigs {
                println!("{}", serde_json::to_string(&g)?);
            }
            eprintln!("{:.1}s", t.elapsed().as_secs_f32());
            Ok(())
        }
        // export <root> <id> [out.mp4]: the game's chunks merged into one file.
        Some("export") => {
            let (root, id) = (args.get(2).context("root")?, args.get(3).context("id")?);
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let chunks: Vec<PathBuf> = s.chunks.iter().map(|c| store.chunk_path(&c.file)).filter(|p| p.exists()).collect();
            let out = args.get(4).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(finals_core::export::export_name(&s)));
            let t = std::time::Instant::now();
            let mut last = -1i32;
            let parts: Vec<_> = chunks.iter().map(|p| finals_core::export::Part { path: p.clone(), from_ms: 0, to_ms: None }).collect();
            finals_core::export::save(&parts, &out, &mut |p| {
                let pc = (p * 100.0) as i32;
                if pc / 10 != last / 10 {
                    eprint!("{pc}% ");
                    last = pc;
                }
            }, &|| false)?;
            eprintln!();
            println!("{} chunks -> {} in {:.1}s", chunks.len(), out.display(), t.elapsed().as_secs_f32());
            Ok(())
        }
        // clip <root> <id> <from s> <to s> <out.mp4>: part of a game, timed
        // from its start.
        // company <root>: your build, teammates and opponents in every saved
        // game, as the Stats page gets them.
        Some("company") => {
            let store = finals_core::store::Store::new(Path::new(args.get(2).context("company <root>")?))?;
            let t = std::time::Instant::now();
            let all = store.summaries();
            eprintln!("{} games in {:.2}s", all.len(), t.elapsed().as_secs_f32());
            for s in all {
                println!("{}", serde_json::json!({"id": s.id, "mode": s.mode, "map": s.map, "result": s.result, "elims": s.totals.elims, "deaths": s.totals.deaths, "company": s.company}));
            }
            Ok(())
        }
        // sounds <file> ...: when someone laughs or shouts in a video or a sound file. The
        // app itself hears only the microphone; in a recording the game is in it too.
        Some("sounds") => {
            let model = finals_core::voice::Model::load();
            for f in args.get(2..).filter(|f| !f.is_empty()).context("sounds <file> ...")? {
                let t = std::time::Instant::now();
                let (mut l, mut found) = (finals_core::voice::Listener::new(|s: &[f32]| model.hear(s)), Vec::new());
                finals_core::render::listen(Path::new(f), |ms, frames| found.extend(l.put(ms, frames)))?;
                found.extend(l.finish());
                println!("{f}: usual voice {:?} dBFS, {} found in {:.1}s", l.usual(), found.len(), t.elapsed().as_secs_f32());
                for r in found {
                    println!("  {:?} {}:{:04.1} for {:.1}s, {:.2}", r.kind, r.start_ms / 60_000, (r.start_ms % 60_000) as f32 / 1000.0, (r.end_ms - r.start_ms) as f32 / 1000.0, r.strength);
                }
            }
            Ok(())
        }
        // words <model folder> <file> [from ms] [to ms] [--language=<code>] [--json]: the
        // captions of a video or a sound file. The model is downloaded if it isn't there.
        Some("words") => {
            use finals_core::{captions, speech, voice, who};
            static GO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let language = args.iter().find_map(|a| a.strip_prefix("--language=")).map(str::to_string);
            let friends = args.iter().find_map(|a| a.strip_prefix("--friends=")).map(str::to_string);
            let json = args.iter().any(|a| a == "--json");
            let args: Vec<String> = args.iter().filter(|a| !a.starts_with("--")).cloned().collect();
            let [_, _, dir, file, range @ ..] = args.as_slice() else { anyhow::bail!("usage: words <model folder> <file> [from ms] [to ms] [--language=<code>] [--json]") };
            let dir = Path::new(dir);
            speech::fetch(dir, &mut |_| {}, &|| false)?;
            let from: i64 = range.first().map_or(Ok(0), |v| v.parse())?;
            let to: i64 = match range.get(1) {
                Some(v) => v.parse()?,
                None => finals_core::video::duration_ms(Path::new(file))?.context("how long is it?")?,
            };
            let sound = finals_core::render::heard(&finals_core::export::Part { path: file.into(), from_ms: from, to_ms: Some(to) }, &|| false)?;
            let t = Instant::now();
            let ears = voice::Model::load();
            let talk = voice::talk(&sound, |s| ears.hear(s));
            let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(2, 8);
            // --friends=<folder with ONNX Runtime>: tells voices apart first.
            let people = match friends {
                Some(runtime) => {
                    who::fetch(dir, &mut |_| {}, &|| false)?;
                    finals_core::netread::fetch(Path::new(&runtime))?;
                    let mut v = who::Voices::open(dir, Path::new(&runtime))?;
                    who::split(&sound, &talk, |s| v.print(s))?
                }
                None => vec![talk],
            };
            let (mut said, mut lines) = (speech::Said::default(), Vec::new());
            for (n, talk) in people.iter().enumerate() {
                let one = speech::hear(&speech::file(dir), &sound, talk, language.as_deref().or(said.language.as_deref()), threads, &GO)?;
                lines.extend(captions::lines(&one.words).into_iter().map(|l| captions::Line { who: Some(n as u32 + 1), ..l }));
                said.words.extend(one.words);
                said.language = said.language.or(one.language);
            }
            lines.sort_by_key(|l| l.from);
            let took = t.elapsed().as_secs_f32();
            lines.iter_mut().for_each(|l| (l.from, l.to) = (l.from + from, l.to + from));
            if json {
                println!("{}", serde_json::json!({ "language": said.language, "lines": lines, "words": said.words.iter().map(|w| (w.from + from, w.to + from, &w.text)).collect::<Vec<_>>() }));
            } else {
                println!("{file}: {:?}, {} words in {took:.1} s", said.language, said.words.len());
                lines.iter().for_each(|l| println!("  {:7.2} to {:7.2}  {}: {}", l.from as f32 / 1000.0, l.to as f32 / 1000.0, l.who.unwrap_or(0), l.text));
            }
            Ok(())
        }
        // discord <program.exe, ...> <secs> <out.raw>: what a program plays, by
        // itself, as Discord's sound is kept.
        Some("discord") => {
            let [_, _, names, secs, out] = args.as_slice() else { anyhow::bail!("usage: discord <program.exe, ...> <secs> <out.raw>") };
            let all = finals_core::discord::sample(names, secs.parse()?)?;
            let frames: Vec<[i16; 2]> = all.iter().flat_map(|p| p.1.clone()).collect();
            let loudest = frames.iter().flatten().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            let late = all.windows(2).map(|w| (w[1].0 - w[0].0) / 10_000 - w[0].1.len() as i64 / 48).filter(|d| d.abs() > 5).count();
            println!("{} packets, {:.2} s of sound, loudest {loudest}, {late} jumps in time", all.len(), frames.len() as f32 / 48_000.0);
            std::fs::write(out, frames.iter().flatten().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>())?;
            Ok(())
        }
        // moments <root>: the best moments of every saved game.
        Some("moments") => {
            let store = finals_core::store::Store::new(Path::new(args.get(2).context("moments <root>")?))?;
            for s in store.list_sessions() {
                let clock = |t: i64| format!("{}:{:02}", (t - s.started_ms) / 60_000, (t - s.started_ms) / 1000 % 60);
                println!("{} {} {:?}", s.id, s.mode.as_deref().unwrap_or("?"), s.result);
                for m in store.moments(&s) {
                    let x = &m.moment;
                    println!("  {:3} {:?} x{} in {:.1}s, also {:?}: {} to {} | {} @ {:.1}s", x.score, x.kind, x.count, x.span_ms as f32 / 1000.0, x.also, clock(x.from_ms), clock(x.to_ms), m.path.display(), m.still_ms as f32 / 1000.0);
                }
            }
            Ok(())
        }
        // costs <root>: what cost you each match of every saved game.
        Some("costs") => {
            let store = finals_core::store::Store::new(Path::new(args.get(2).context("costs <root>")?))?;
            for s in store.list_sessions() {
                println!("{} {}", s.id, s.mode.as_deref().unwrap_or("?"));
                let costs = finals_core::costs::costs(&s);
                for (i, m) in s.matches.iter().enumerate() {
                    println!("  {} {:?}, {} deaths, {} wipes", m.label, m.end_kind, m.stats.deaths, m.lobby.teams.iter().find(|t| t.own).map_or(0, |t| t.wipes));
                    let clock = |t: i64| format!("{}:{:02}", (t - m.started_ms) / 60_000, (t - m.started_ms) / 1000 % 60);
                    for c in costs.iter().filter(|c| c.round == i) {
                        println!("    {:3} {:?} x{}{}{} in {:.0}s, {} elims, at {}", c.score, c.kind, c.count, if c.all { " (all)" } else { "" }, if c.late { " late" } else { "" }, c.span_ms as f32 / 1000.0, c.elims, c.at.iter().map(|t| clock(*t)).collect::<Vec<_>>().join(" "));
                    }
                }
            }
            Ok(())
        }
        Some("edit") => {
            // edit <video.mp4> <from ms> <to ms> <edit.json> <out.mp4>: an edited clip, as the
            // interface asks for it (see devtest/edit-quick-cash.json).
            let [_, _, video, from, to, edit, out] = args.as_slice() else { anyhow::bail!("usage: edit <video.mp4> <from ms> <to ms> <edit.json> <out.mp4>") };
            draw(edit, out, &[video.clone(), from.clone(), to.clone()], false, &[], None)
        }
        // reel <edit.json> <out.mp4> [--cuts] [--music=<file>,<from ms>,<balance 0..1>] <video.mp4>
        // <from ms> <to ms> ...: several, with transitions between them, or plain cuts.
        Some("reel") => {
            let cuts = args.iter().any(|a| a == "--cuts");
            let music = args.iter().find_map(|a| a.strip_prefix("--music=")).map(|m| {
                let mut it = m.rsplitn(3, ',');
                let (Some(balance), Some(from), Some(path)) = (it.next(), it.next(), it.next()) else { anyhow::bail!("--music=<file>,<from ms>,<balance 0..1>") };
                Ok(finals_core::music::Track { path: path.into(), from_ms: from.parse()?, balance: balance.parse()?, extra: Vec::new(), hits_ms: Vec::new(), match_end: false, sync_beats: false, reorder_clips: false })
            }).transpose()?;
            // --at=<ms>,<ms>...: the big moment of each clip, counted in its file, with --slow, --zoom or both.
            let on = |name: &str| args.iter().any(|a| a == name);
            let at = args.iter().find_map(|a| a.strip_prefix("--at=")).unwrap_or_default();
            let accents = at.split(',').filter(|a| !a.is_empty()).map(|a| Ok(finals_core::accent::Accent::one(a.parse::<i64>()? * finals_core::clip::TICKS_PER_MS, on("--slow"), on("--zoom")))).collect::<Result<Vec<_>>>()?;
            let args: Vec<String> = args.iter().filter(|a| !a.starts_with("--")).cloned().collect();
            let [_, _, edit, out, clips @ ..] = args.as_slice() else { anyhow::bail!("usage: reel <edit.json> <out.mp4> [--cuts] [--music=<file>,<from ms>,<balance>] <video.mp4> <from ms> <to ms> ...") };
            draw(edit, out, clips, !cuts, &accents, music.as_ref())
        }
        // small <video.mp4> <from ms> <to ms>: a copy small enough for a chat, on the clipboard.
        Some("small") => {
            let [_, _, video, from, to] = args.as_slice() else { anyhow::bail!("usage: small <video.mp4> <from ms> <to ms>") };
            let t = Instant::now();
            let part = finals_core::export::Part { path: video.into(), from_ms: from.parse()?, to_ms: Some(to.parse()?) };
            let s = finals_core::share::make(&[part], None, "small.mp4", &mut |_| {}, &|| false)?;
            println!("{s:?} in {:.1}s", t.elapsed().as_secs_f32());
            println!("{:#?}", finals_core::health::check_file(&s.path));
            finals_core::clipboard::put_file(&s.path, None)
        }
        Some("codecs") => cmd_codecs(&args),
        // save <out.mp4> <recording>...: joined and saved as the app does it.
        Some("save") => {
            let out = Path::new(args.get(2).context("out")?);
            let parts: Vec<_> = args[3..].iter().map(|p| finals_core::export::Part { path: p.into(), from_ms: 0, to_ms: None }).collect();
            let t = Instant::now();
            finals_core::export::save(&parts, out, &mut |_| {}, &|| false)?;
            println!("saved in {:.1} s, {}", t.elapsed().as_secs_f32(), finals_core::mp4info::inspect(out).summary());
            println!("{:#?}", finals_core::health::check_file(out));
            Ok(())
        }
        Some("clip") => {
            let [root, id, from, to, out] = args.get(2..7).context("clip <root> <id> <from s> <to s> <out.mp4>")? else { unreachable!() };
            let store = finals_core::store::Store::new(Path::new(root))?;
            let s = store.load_session(id)?;
            let at = |t: &str| Ok::<_, anyhow::Error>(s.started_ms + (t.parse::<f64>()? * 1000.0) as i64);
            let parts = finals_core::export::clip_parts(&store.footage(&s), at(from)?, at(to)?);
            let t = Instant::now();
            finals_core::export::save(&parts, Path::new(out), &mut |_| {}, &|| false)?;
            println!("{} parts -> {out} in {:.2}s", parts.len(), t.elapsed().as_secs_f32());
            println!("{:#?}", finals_core::health::check_file(Path::new(out)));
            Ok(())
        }
        _ => {
            eprintln!("usage: hud-replay ocr <image> [--player NAME] | replay <diag_dir> [--player NAME] [--reocr] [--overhead] | vod <video> --player NAME [--from T] [--to T] [--hud-scale X] [--out DIR] | capture-test <exe> <secs> <out_dir> [--engine standard|hardware] | health <chunks_dir|file> | layouts <frames_dir>... [--n N] [--hud-sized] | results <root> <id> | export <root> <id> [out.mp4] | clip <root> <id> <from s> <to s> <out.mp4>");
            Ok(())
        }
    }
}

