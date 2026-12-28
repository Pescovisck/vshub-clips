//! Discord's sound by itself while a game is recorded, so that captions can
//! have what teammates say without the game under it (see `ownvoice`). Windows
//! gives an app's sound to whoever asks: nothing is opened inside Discord. It
//! takes Windows 10 version 2004 or later; before that there's just none.

use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use crossbeam_channel::{Sender, bounded};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{BLOB, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{IUnknown, Interface, Ref, implement};

use crate::clock;
use crate::ears::Ears;
use crate::encoder::{AUDIO_BLOCK, AUDIO_CHANNELS, AUDIO_RATE};
use crate::game;

/// Its versions, and an app others use for it.
const NAMES: &str = "Discord.exe, DiscordPTB.exe, DiscordCanary.exe, Vesktop.exe";
/// How often to look for it, and whether it's still there.
const LOOK: Duration = Duration::from_secs(3);

/// Starts the thread. It does nothing until the ears want this kept.
pub fn spawn(ears: Ears) {
    let run = move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // Told once, not every few seconds.
        let mut failed = false;
        loop {
            std::thread::sleep(LOOK);
            if !ears.wants_friends() {
                continue;
            }
            let Some(pid) = game::find_root(NAMES) else { continue };
            match listen(pid, &ears) {
                Ok(()) => failed = false,
                Err(e) if !failed => {
                    log::warn!("Discord's sound: {e:#}");
                    failed = true;
                }
                Err(_) => {}
            }
        }
    };
    std::thread::Builder::new().name("discord".into()).spawn(run).expect("spawn Discord thread");
}

/// Sends what Discord plays on, until it closes or nobody wants it.
fn listen(pid: u32, ears: &Ears) -> Result<()> {
    capture(pid, &mut |qpc, frames| ears.put_friends(qpc, frames), &mut || ears.wants_friends() && game::find_root(NAMES) == Some(pid))
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let _ = self.0.try_send(());
        Ok(())
    }
}

/// The sound of a program and all it started.
unsafe fn open(pid: u32) -> Result<IAudioClient> {
    unsafe {
        let mut ask = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE },
            },
        };
        let blob = BLOB { cbSize: size_of_val(&ask) as u32, pBlobData: (&raw mut ask).cast() };
        // It points into `ask`, so it must not be cleared like one that owns.
        let ask = ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 { vt: VT_BLOB, Anonymous: PROPVARIANT_0_0_0 { blob }, ..Default::default() }),
            },
        });
        let (tx, rx) = bounded(1);
        let done: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*ask), &done)?;
        rx.recv_timeout(Duration::from_secs(5)).context("no answer")?;
        let (mut res, mut client) = (Default::default(), None::<IUnknown>);
        op.GetActivateResult(&mut res, &mut client)?;
        res.ok()?;
        Ok(client.context("no client")?.cast()?)
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Captures the sound of `pid` and what it started for as long as `go`, asked
/// every few seconds, says so. `put` gets when each packet starts.
pub fn capture(pid: u32, put: &mut dyn FnMut(i64, &[[i16; 2]]), go: &mut dyn FnMut() -> bool) -> Result<()> {
    unsafe {
        let client = open(pid)?;
        let fmt = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: AUDIO_CHANNELS as u16,
            nSamplesPerSec: AUDIO_RATE,
            nAvgBytesPerSec: AUDIO_RATE * AUDIO_BLOCK,
            nBlockAlign: AUDIO_BLOCK as u16,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt, None)?;
        let ready = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(ready.0)?;
        let cap: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        log::info!("Discord's sound: listening");
        let mut asked = Instant::now();
        let res = (|| -> Result<()> {
            loop {
                if asked.elapsed() > LOOK {
                    asked = Instant::now();
                    if !go() {
                        return Ok(());
                    }
                }
                // Nothing comes while it's silent.
                if WaitForSingleObject(ready.0, 500) != WAIT_OBJECT_0 {
                    continue;
                }
                while cap.GetNextPacketSize()? > 0 {
                    let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                    cap.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?;
                    let n = frames as usize;
                    let sound = if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                        vec![[0i16; 2]; n]
                    } else {
                        std::slice::from_raw_parts(data.cast::<[i16; 2]>(), n).to_vec()
                    };
                    cap.ReleaseBuffer(frames)?;
                    // Without a usable time: just now.
                    let now = clock::qpc_100ns();
                    let at = if (now - qpc as i64).abs() > 10_000_000 { now - n as i64 * 10_000_000 / AUDIO_RATE as i64 } else { qpc as i64 };
                    put(at, &sound);
                }
            }
        })();
        let _ = client.Stop();
        res
    }
}

/// For testing on a PC: a program's sound, for `secs`.
pub fn sample(names: &str, secs: u64) -> Result<Vec<(i64, Vec<[i16; 2]>)>> {
    let Some(pid) = game::find_root(names) else { bail!("{names} isn't running") };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let (end, mut out) = (Instant::now() + Duration::from_secs(secs), Vec::new());
    capture(pid, &mut |at, f| out.push((at, f.to_vec())), &mut || Instant::now() < end)?;
    Ok(out)
}
