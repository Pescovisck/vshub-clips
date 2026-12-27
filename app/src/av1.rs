//! Recording in AV1: whether this PC can. It takes a graphics card with an AV1
//! encoder and, to read the recordings back, Windows' AV1 decoder, which is a
//! free add-on that not every PC has.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::Mutex;
use serde::Serialize;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::GUID;

use crate::encoder::EncoderConfig;
use crate::encoder_hw::HwEncoder;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// The graphics card can't, or what it makes doesn't play.
    No,
    /// It can, but Windows' AV1 decoder isn't installed.
    NeedsDecoder,
    Yes,
}

/// How many of Windows' codecs of this kind take (`input`) or give AV1.
fn codecs(category: GUID, flags: MFT_ENUM_FLAG, input: bool) -> u32 {
    if crate::health::mf_start().is_err() {
        return 0;
    }
    let av1 = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_AV1 };
    let (from, to) = if input { (Some(&av1 as *const _), None) } else { (None, Some(&av1 as *const _)) };
    let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
    unsafe {
        if MFTEnumEx(category, flags, from, to, &mut list, &mut n).is_err() || list.is_null() {
            return 0;
        }
        for i in 0..n as usize {
            drop(std::ptr::read(list.add(i)));
        }
        CoTaskMemFree(Some(list as *const _));
    }
    n
}

/// Can recordings in AV1 be read back?
pub fn can_decode() -> bool {
    codecs(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_ALL, true) > 0
}

fn has_encoder() -> bool {
    codecs(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE, false) > 0
}

/// Whether to offer AV1. The first time, it makes a second of video to be sure.
pub fn support() -> Support {
    static TRIED: Mutex<Option<bool>> = Mutex::new(None);
    if !has_encoder() {
        return Support::No;
    }
    if !can_decode() {
        return Support::NeedsDecoder;
    }
    let ok = *TRIED.lock().get_or_insert_with(|| match trial() {
        Ok(()) => true,
        Err(e) => {
            log::warn!("AV1 isn't offered: {e:#}");
            false
        }
    });
    if ok { Support::Yes } else { Support::No }
}

/// Encodes a second of video on the card that records, and decodes it.
fn trial() -> Result<()> {
    let path = std::env::temp_dir().join(format!("vshub-av1-{}.mp4", std::process::id()));
    let res = encode(&path).and_then(|()| crate::health::check_picture(&path).map_err(|e| anyhow!("{e}")));
    let _ = std::fs::remove_file(&path);
    res
}

fn encode(path: &std::path::Path) -> Result<()> {
    let (w, h, fps) = (1280u32, 720u32, 30u32);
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
    for _ in 0..8 {
        let (mut tex, mut view) = (None, None);
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let tex: &ID3D11Texture2D = tex.as_ref().context("no texture")?;
            device.CreateRenderTargetView(tex, None, Some(&mut view))?;
        }
        ring.push((tex.context("no texture")?, view.context("no view")?, Arc::new(AtomicI64::new(0))));
    }
    let cfg = EncoderConfig { src_width: w, src_height: h, out_width: w, out_height: h, fps, bitrate: 2_000_000, audio: false, av1: true };
    let mut enc = HwEncoder::new(path, cfg, &device)?;
    for i in 0..fps as usize {
        let asked = Instant::now();
        let slot = loop {
            if let Some(s) = ring.iter().find(|s| s.2.load(Ordering::Acquire) == 0) {
                break s;
            }
            if enc.failed() || asked.elapsed() > Duration::from_secs(3) {
                bail!("the encoder stopped: {}", enc.fail_reason().unwrap_or_default());
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        slot.2.store(1, Ordering::Release);
        unsafe {
            context.ClearRenderTargetView(&slot.1, &[0.6, 0.3 + i as f32 / 100.0, 0.5, 1.0]);
            context.Flush();
        }
        enc.send_frame(&slot.0, i as i64 * 10_000_000 / fps as i64, slot.2.clone())?;
    }
    enc.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers on any PC, and the same the second time.
    #[test]
    fn says_if_av1_can_be_recorded() {
        let s = support();
        println!("AV1: {s:?}, encoder {}, decoder {}", has_encoder(), can_decode());
        assert_eq!(s, support());
        if s == Support::Yes {
            assert!(has_encoder() && can_decode());
        }
    }

    /// An AV1 recording saved as a video comes out as H.264, cut exactly, with
    /// the picture in it. Only where AV1 can be made.
    #[test]
    fn av1_footage_is_saved_as_h264() {
        if support() != Support::Yes {
            return;
        }
        let tmp = |n: &str| std::env::temp_dir().join(format!("vshub-av1-{n}-{}.mp4", std::process::id()));
        let (from, to) = (tmp("from"), tmp("to"));
        encode(&from).unwrap();
        assert_eq!(crate::mp4info::inspect(&from).codec.as_deref(), Some("av01"));
        assert!(!crate::export::plays_anywhere(&from));
        let h264 = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests-media/chunk1.mp4");
        assert!(crate::export::plays_anywhere(&h264));
        let part = |p: &std::path::Path, a, b| crate::export::Part { path: p.into(), from_ms: a, to_ms: b };
        // The recording changed over to H.264 partway through.
        crate::export::save(&[part(&from, 500, None), part(&h264, 0, Some(1_000))], &to, &mut |_| {}, &|| false).unwrap();
        assert_eq!(crate::mp4info::inspect(&to).codec.as_deref(), Some("avc1"));
        crate::health::check_picture(&to).unwrap();
        let h = crate::health::check_file(&to);
        assert!((h.video_s - 1.5).abs() < 0.1, "{h:?}");
        for p in [from, to] {
            let _ = std::fs::remove_file(p);
        }
    }
}
