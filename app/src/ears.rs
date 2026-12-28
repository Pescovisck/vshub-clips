//! The thread that listens to the microphone for reactions (see `voice`)
//! while a game is recorded, and keeps it for captions, with what friends say
//! on Discord if that's wanted (see `ownvoice` and `discord`).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};

use parking_lot::Mutex;

use crate::clock;
use crate::ownvoice::{Keeper, Whose};
use crate::voice::{Listener, Model, Reaction};

enum Sound {
    /// Microphone frames from this QPC time on.
    Mic(i64, Vec<[i16; 2]>),
    /// Discord's, the same.
    Friends(i64, Vec<[i16; 2]>),
    /// Settle what's going on, and say when done.
    Finish(Sender<()>),
}

/// The recordings folder to keep each voice in, while it's kept.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Keep {
    pub own: Option<PathBuf>,
    pub friends: Option<PathBuf>,
}

/// Where the microphone's thread sends what it captures.
#[derive(Clone)]
pub struct Ears {
    on: Arc<AtomicBool>,
    keep: Arc<Mutex<Keep>>,
    tx: Sender<Sound>,
}

impl Ears {
    /// Starts the thread, not listening yet. What it hears comes out of the
    /// receiver once it's over.
    pub fn open() -> (Self, Receiver<Reaction>) {
        // About 20 s of packets: if the thread gets no time at all, sound is
        // skipped rather than piled up.
        let (tx, rx) = bounded(2_000);
        let (out, reactions) = unbounded();
        let (on, keep) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Keep::default())));
        let (o, k) = (on.clone(), keep.clone());
        std::thread::Builder::new().name("voice".into()).spawn(move || run(&rx, &out, &o, &k)).expect("spawn voice thread");
        let ears = Self { on, keep, tx };
        crate::discord::spawn(ears.clone());
        (ears, reactions)
    }

    pub fn listen(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    /// Keeps what it hears in these folders, or stops.
    pub fn keep(&self, keep: Keep) {
        *self.keep.lock() = keep;
    }

    pub fn wants_friends(&self) -> bool {
        self.keep.lock().friends.is_some()
    }

    /// What Discord plays.
    pub fn put_friends(&self, qpc: i64, frames: &[[i16; 2]]) {
        if self.wants_friends() {
            let _ = self.tx.try_send(Sound::Friends(qpc, frames.to_vec()));
        }
    }

    /// Microphone frames, before its volume setting.
    pub fn put(&self, qpc: i64, frames: &[[i16; 2]]) {
        if self.on.load(Ordering::Relaxed) || self.keep.lock().own.is_some() {
            let _ = self.tx.try_send(Sound::Mic(qpc, frames.to_vec()));
        }
    }

    /// Ends whatever is going on, so it's in the receiver when this returns.
    pub fn finish(&self) {
        let (tx, rx) = bounded(1);
        if self.tx.try_send(Sound::Finish(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_millis(500));
        }
    }
}

/// A voice being kept: where, until what it holds is written.
struct Kept {
    whose: Whose,
    now: Option<(PathBuf, Keeper)>,
}

impl Kept {
    fn new(whose: Whose) -> Self {
        Self { whose, now: None }
    }

    fn put(&mut self, root: Option<PathBuf>, qpc: i64, frames: &[[i16; 2]]) {
        if self.now.as_ref().map(|k| &k.0) != root.as_ref() {
            self.finish();
            self.now = root.map(|r| (r, Keeper::new(self.whose)));
        }
        if let Some((r, k)) = &mut self.now {
            k.put(r, clock::qpc_to_epoch_ms(qpc), frames);
        }
    }

    fn finish(&mut self) {
        if let Some((r, mut k)) = self.now.take() {
            k.finish(&r);
        }
    }
}

fn run(rx: &Receiver<Sound>, out: &Sender<Reaction>, on: &AtomicBool, keep: &Mutex<Keep>) {
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    // Loaded with the first sound: most of the time there's no game.
    let mut listener = None;
    let (mut own, mut friends) = (Kept::new(Whose::Own), Kept::new(Whose::Friends));
    loop {
        let heard: Vec<Reaction> = match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Sound::Mic(qpc, frames)) => {
                let root = keep.lock().own.clone();
                own.put(root, qpc, &frames);
                if !on.load(Ordering::Relaxed) {
                    continue;
                }
                let l = listener.get_or_insert_with(|| {
                    let m = Model::load();
                    Listener::new(move |s: &[f32]| m.hear(s))
                });
                l.put(clock::qpc_to_epoch_ms(qpc), &frames)
            }
            Ok(Sound::Friends(qpc, frames)) => {
                let root = keep.lock().friends.clone();
                friends.put(root, qpc, &frames);
                continue;
            }
            Ok(Sound::Finish(done)) => {
                own.finish();
                friends.finish();
                let r = listener.as_mut().and_then(|l| l.finish());
                if let Some(r) = r {
                    let _ = out.send(r);
                }
                let _ = done.send(());
                continue;
            }
            // Not listening any more, or the microphone is gone.
            Err(RecvTimeoutError::Timeout) => {
                own.finish();
                friends.finish();
                listener.as_mut().and_then(|l| l.finish()).into_iter().collect()
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        for r in heard {
            let _ = out.send(r);
        }
    }
}
