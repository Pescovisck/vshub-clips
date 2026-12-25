//! Draws an edited clip: decodes the recording, puts the scene's layers
//! together on the graphics card and encodes the result, with cuts exact to
//! the frame. (`export` copies footage without touching it, which is faster
//! but can only start on a keyframe.)
//!
//! Normally everything stays on the graphics card. If that fails, or gives a
//! picture nobody can watch, the clip is made again with Windows' own
//! software decoder, renderer and encoder.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface, PCSTR};

use crate::clip::TICKS_PER_MS;
use crate::export::Part;
use crate::ocr::Image;
use crate::scene::{Frame, Layer, Rect, SOUND_BLOCK, Scene, SoundRun, Stretch};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const SECOND: i64 = 10_000_000;
const SOUND_RATE: i64 = 48_000;
/// Sound is written this far ahead of the picture.
const SOUND_AHEAD: i64 = SECOND / 10;
/// After a seek the sound may start a little late: aim this much earlier.
const SOUND_LEAD: i64 = SECOND / 5;
/// Frames the encoder may have waiting.
const QUEUE: u64 = 12;
/// Frames in the pool the encoder takes from.
const POOL: u32 = 24;
/// The encoder is stuck when nothing moves for this long.
const STUCK: Duration = Duration::from_secs(15);

/// The message of an export the user stopped.
pub const CANCELLED: &str = "cancelled";

/// A stretch of footage and how it is drawn.
pub type Shot<'a> = (Part, &'a Scene);

/// Makes the `shots`, one after the other, into `out`. Their scenes are all
/// the same size. `pictures` have premultiplied alpha (see `picture`). `progress` gets
/// 0..1; `cancel` stops early. A file that isn't finished is removed.
pub fn render(shots: &[Shot], pictures: &[Image], out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    crate::health::mf_start()?;
    let Some((_, first)) = shots.first() else { bail!("no footage to export") };
    for (_, scene) in shots {
        scene.check(pictures.len())?;
        if (scene.width, scene.height) != (first.width, first.height) {
            bail!("the parts of a video have different sizes");
        }
    }
    let tmp = out.with_extension("mp4.part");
    let mut res = Err(anyhow!("not started"));
    for hardware in [true, false] {
        let started = Instant::now();
        res = make(hardware, shots, pictures, &tmp, progress, cancel);
        // Some graphics cards write footage that plays as solid green.
        if hardware && res.is_ok() {
            res = crate::health::check_picture(&tmp).map_err(|e| anyhow!("the picture is broken: {e}"));
        }
        match &res {
            Ok(()) => {
                log::info!("clip made in {:.1} s ({})", started.elapsed().as_secs_f32(), if hardware { "graphics card" } else { "software" });
                break;
            }
            Err(_) if cancel() => break,
            Err(e) => log::warn!("making a clip ({}): {e:#}", if hardware { "graphics card" } else { "software" }),
        }
    }
    let res = res.and_then(|()| std::fs::rename(&tmp, out).with_context(|| format!("save {}", out.display())));
    match &res {
        Ok(()) => progress(1.0),
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    res
}

/// A picture file (PNG, JPEG...) ready to be drawn.
pub fn picture(bytes: &[u8]) -> Result<Image> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    let stream = InMemoryRandomAccessStream::new()?;
    let w = DataWriter::CreateDataWriter(&stream)?;
    w.WriteBytes(bytes)?;
    w.StoreAsync()?.join()?;
    w.DetachStream()?;
    stream.Seek(0)?;
    let dec = BitmapDecoder::CreateAsync(&stream)?.join().context("not a picture")?;
    let px = dec
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &BitmapTransform::new()?,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )?
        .join()?;
    let bgra = px.DetachPixelData()?.to_vec();
    Ok(Image { width: dec.OrientedPixelWidth()?, height: dec.OrientedPixelHeight()?, bgra })
}

// ------------------------------------------------------------- the card

const SHADER: &str = r#"
cbuffer C : register(b0) { float4 place; float4 crop; float opacity; float solid; float2 unused; };
Texture2D tex : register(t0);
SamplerState smp : register(s0);
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
V vs(uint id : SV_VertexID) {
    float2 c = float2(id & 1, id >> 1);
    float2 p = place.xy + c * place.zw;
    V o;
    o.pos = float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1);
    o.uv = crop.xy + c * crop.zw;
    return o;
}
float4 ps(V i) : SV_Target {
    float4 c = tex.Sample(smp, i.uv);
    c.a = max(c.a, solid);
    return c * opacity;
}
"#;

#[repr(C)]
struct Consts {
    place: Rect4,
    crop: Rect4,
    opacity: f32,
    /// 1: the texture's alpha means nothing (video).
    solid: f32,
    unused: [f32; 2],
}
type Rect4 = [f32; 4];

fn rect4(r: &Rect) -> Rect4 {
    [r.x, r.y, r.w, r.h]
}

unsafe fn compile(entry: &[u8], target: &[u8]) -> Result<ID3DBlob> {
    unsafe {
        let (mut code, mut err) = (None, None);
        let r = D3DCompile(SHADER.as_ptr() as _, SHADER.len(), None, None, None, PCSTR(entry.as_ptr()), PCSTR(target.as_ptr()), 0, 0, &mut code, Some(&mut err));
        if r.is_err() {
            bail!("shader: {}", err.map(|e| String::from_utf8_lossy(bytes_of(&e)).into_owned()).unwrap_or_default());
        }
        code.ok_or_else(|| anyhow!("no shader"))
    }
}

unsafe fn bytes_of(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

struct Texture {
    tex: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    w: u32,
    h: u32,
    format: DXGI_FORMAT,
}

struct Card {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    /// Shares the device with the decoder and encoder. None in software.
    manager: Option<IMFDXGIDeviceManager>,
    consts: ID3D11Buffer,
    target: ID3D11Texture2D,
    target_view: ID3D11RenderTargetView,
    /// The current frame of the recording.
    frame: Option<Texture>,
    pictures: Vec<Texture>,
}

fn texture_desc(w: u32, h: u32, format: DXGI_FORMAT, bind: D3D11_BIND_FLAG) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    }
}

impl Card {
    unsafe fn new(hardware: bool, scene: &Scene, pictures: &[Image]) -> Result<Self> {
        unsafe {
            let (kind, flags) = if hardware {
                (D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            } else {
                (D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT)
            };
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(None, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)).context("start the graphics card")?;
            let (device, ctx): (ID3D11Device, ID3D11DeviceContext) = (device.context("no device")?, ctx.context("no device context")?);
            let manager = if hardware {
                // Decoder and encoder threads use the same context.
                let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
                let (mut token, mut mgr) = (0u32, None);
                MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
                let mgr: IMFDXGIDeviceManager = mgr.context("no device manager")?;
                mgr.ResetDevice(&device, token)?;
                Some(mgr)
            } else {
                None
            };

            let (vsb, psb) = (compile(b"vs\0", b"vs_4_0\0")?, compile(b"ps\0", b"ps_4_0\0")?);
            let (mut vs, mut ps) = (None, None);
            device.CreateVertexShader(bytes_of(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(bytes_of(&psb), None, Some(&mut ps))?;
            let mut consts = None;
            let size = std::mem::size_of::<Consts>() as u32;
            device.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut consts))?;
            let consts = consts.context("no buffer")?;
            let mut smp = None;
            let edge = D3D11_TEXTURE_ADDRESS_CLAMP;
            device.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: edge, AddressV: edge, AddressW: edge, MaxLOD: f32::MAX, ..Default::default() }, Some(&mut smp))?;
            // Premultiplied alpha over what is there already.
            let mut blend = D3D11_BLEND_DESC::default();
            blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut over = None;
            device.CreateBlendState(&blend, Some(&mut over))?;

            let mut target = None;
            device.CreateTexture2D(&texture_desc(scene.width, scene.height, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET), None, Some(&mut target))?;
            let target = target.context("no texture")?;
            let mut target_view = None;
            device.CreateRenderTargetView(&target, None, Some(&mut target_view))?;
            let target_view = target_view.context("no view")?;

            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(vs.as_ref(), None);
            ctx.PSSetShader(ps.as_ref(), None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(consts.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(consts.clone())]));
            ctx.PSSetSamplers(0, Some(&[smp]));
            ctx.OMSetBlendState(over.as_ref(), None, u32::MAX);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: scene.width as f32, Height: scene.height as f32, MaxDepth: 1.0, ..Default::default() }]));

            let mut card = Self { device, ctx, manager, consts, target, target_view, frame: None, pictures: Vec::new() };
            for p in pictures {
                if p.bgra.len() < p.width as usize * p.height as usize * 4 || p.width == 0 || p.height == 0 {
                    bail!("a picture is damaged");
                }
                let t = card.texture(p.width, p.height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
                card.ctx.UpdateSubresource(&t.tex, 0, None, p.bgra.as_ptr() as _, p.width * 4, 0);
                card.pictures.push(t);
            }
            Ok(card)
        }
    }

    unsafe fn texture(&self, w: u32, h: u32, format: DXGI_FORMAT) -> Result<Texture> {
        unsafe {
            let mut tex = None;
            self.device.CreateTexture2D(&texture_desc(w, h, format, D3D11_BIND_SHADER_RESOURCE), None, Some(&mut tex))?;
            let tex = tex.context("no texture")?;
            let mut view = None;
            self.device.CreateShaderResourceView(&tex, None, Some(&mut view))?;
            Ok(Texture { tex, view: view.context("no view")?, w, h, format })
        }
    }

    unsafe fn frame_texture(&mut self, w: u32, h: u32, format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
        unsafe {
            if self.frame.as_ref().is_none_or(|f| (f.w, f.h, f.format) != (w, h, format)) {
                self.frame = Some(self.texture(w, h, format)?);
            }
            Ok(self.frame.as_ref().unwrap().tex.clone())
        }
    }

    /// Takes a decoded frame, from the card's memory or the computer's.
    unsafe fn load(&mut self, s: &IMFSample, size: &Size) -> Result<()> {
        unsafe {
            let buf = s.GetBufferByIndex(0)?;
            if let Ok(d) = buf.cast::<IMFDXGIBuffer>() {
                let src = dxgi_texture(&d)?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                src.GetDesc(&mut desc);
                let tex = self.frame_texture(size.w.min(desc.Width), size.h.min(desc.Height), desc.Format)?;
                let area = D3D11_BOX { left: 0, top: 0, front: 0, right: size.w.min(desc.Width), bottom: size.h.min(desc.Height), back: 1 };
                self.ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, &src, d.GetSubresourceIndex()?, Some(&area));
                return Ok(());
            }
            let tex = self.frame_texture(size.w, size.h, DXGI_FORMAT_B8G8R8A8_UNORM)?;
            let row = size.w as usize * 4;
            let mut rows = vec![0u8; row * size.h as usize];
            // `first` is the top row; a negative stride means the picture is
            // stored bottom up.
            let mut copy = |first: *const u8, stride: isize| {
                for (y, out) in rows.chunks_exact_mut(row).enumerate() {
                    out.copy_from_slice(std::slice::from_raw_parts(first.offset(y as isize * stride), row));
                }
            };
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
                let (mut p, mut stride) = (std::ptr::null_mut(), 0i32);
                b2.Lock2D(&mut p, &mut stride)?;
                copy(p, stride as isize);
                b2.Unlock2D()?;
            } else {
                let buf = s.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                buf.Lock(&mut p, None, Some(&mut len))?;
                let stride = size.stride as isize;
                let fits = len as usize >= stride.unsigned_abs() * size.h as usize;
                if fits {
                    copy(if stride < 0 { p.offset(-stride * (size.h as isize - 1)) } else { p }, stride);
                }
                buf.Unlock()?;
                if !fits {
                    bail!("short video frame");
                }
            }
            self.ctx.UpdateSubresource(&tex, 0, None, rows.as_ptr() as _, row as u32, 0);
            Ok(())
        }
    }

    unsafe fn draw(&self, scene: &Scene) {
        unsafe {
            let [r, g, b] = scene.background.map(|c| c as f32 / 255.0);
            self.ctx.ClearRenderTargetView(&self.target_view, &[r, g, b, 1.0]);
            self.ctx.OMSetRenderTargets(Some(&[Some(self.target_view.clone())]), None);
            for l in &scene.layers {
                let (t, c) = match l {
                    Layer::Video { crop, place } => {
                        let Some(f) = &self.frame else { continue };
                        (f, Consts { place: rect4(place), crop: rect4(crop), opacity: 1.0, solid: 1.0, unused: [0.0; 2] })
                    }
                    Layer::Picture { index, place, opacity } => {
                        (&self.pictures[*index], Consts { place: rect4(place), crop: rect4(&Rect::FULL), opacity: *opacity, solid: 0.0, unused: [0.0; 2] })
                    }
                };
                self.ctx.UpdateSubresource(&self.consts, 0, None, &c as *const Consts as _, 0, 0);
                self.ctx.PSSetShaderResources(0, Some(&[Some(t.view.clone())]));
                self.ctx.Draw(4, 0);
            }
            // The frame texture is written to next.
            self.ctx.PSSetShaderResources(0, Some(&[None]));
        }
    }
}

unsafe fn dxgi_texture(d: &IMFDXGIBuffer) -> Result<ID3D11Texture2D> {
    unsafe {
        let mut tex: Option<ID3D11Texture2D> = None;
        d.GetResource(&ID3D11Texture2D::IID, &mut tex as *mut _ as *mut *mut core::ffi::c_void)?;
        tex.context("no texture in the frame")
    }
}

// ------------------------------------------------------------- reading

#[derive(Debug, Clone, Copy)]
struct Size {
    w: u32,
    h: u32,
    stride: i32,
}

fn attributes(n: u32) -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)? };
    a.context("no attributes")
}

struct Picture {
    r: IMFSourceReader,
    size: Size,
    /// Frames per second, as a fraction.
    rate: (u32, u32),
}

impl Picture {
    unsafe fn open(path: &Path, card: &Card) -> Result<Self> {
        unsafe {
            let a = attributes(4)?;
            // Converts to RGB, on the card when there is one.
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            if let Some(m) = &card.manager {
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            }
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &a).with_context(|| format!("open {}", path.display()))?;
            r.SetStreamSelection(ALL, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            let native = r.GetNativeMediaType(VIDEO, 0).context("no video")?;
            let rate = native.GetUINT64(&MF_MT_FRAME_RATE).map(|v| ((v >> 32) as u32, v as u32)).ok().filter(|(n, d)| *n > 0 && *d > 0).unwrap_or((60, 1));
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)?;
            r.SetCurrentMediaType(VIDEO, None, &t).context("the video can't be decoded")?;
            let size = Self::read_size(&r)?;
            Ok(Self { r, size, rate })
        }
    }

    unsafe fn read_size(r: &IMFSourceReader) -> Result<Size> {
        unsafe {
            let t = r.GetCurrentMediaType(VIDEO)?;
            let fs = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((fs >> 32) as u32, fs as u32);
            let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |s| s as i32);
            Ok(Size { w, h, stride })
        }
    }

    /// The next frame, with its time and length. None at the end.
    unsafe fn next(&mut self) -> Result<Option<(i64, i64, IMFSample)>> {
        unsafe {
            loop {
                let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
                self.r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    self.size = Self::read_size(&self.r)?;
                }
                if let Some(s) = sample {
                    let one = SECOND * self.rate.1 as i64 / self.rate.0 as i64;
                    let dur = s.GetSampleDuration().ok().filter(|d| *d > 0).unwrap_or(one);
                    return Ok(Some((ts, dur, s)));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Ok(None);
                }
            }
        }
    }
}

unsafe fn seek(r: &IMFSourceReader, t: i64) -> Result<()> {
    unsafe { r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(t)).context("seek in the footage") }
}

fn sound_frames(t: i64) -> i64 {
    (t as i128 * SOUND_RATE as i128 / SECOND as i128) as i64
}

fn sound_time(frames: i64) -> i64 {
    (frames as i128 * SECOND as i128 / SOUND_RATE as i128) as i64
}

fn sound_type() -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SOUND_RATE as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, SOUND_BLOCK as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SOUND_RATE as u32 * SOUND_BLOCK as u32)?;
        Ok(t)
    }
}

/// The sound of one part, read apart from its picture.
struct Sound {
    r: Option<IMFSourceReader>,
    run: SoundRun,
}

impl Sound {
    /// The file's sound, or None if it has none.
    unsafe fn reader(path: &Path) -> Result<Option<IMFSourceReader>> {
        unsafe {
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attributes(1)?).with_context(|| format!("open {}", path.display()))?;
            r.SetStreamSelection(ALL, false)?;
            if r.GetNativeMediaType(AUDIO, 0).is_err() {
                return Ok(None);
            }
            r.SetStreamSelection(AUDIO, true)?;
            r.SetCurrentMediaType(AUDIO, None, &sound_type()?).context("the sound can't be decoded")?;
            Ok(Some(r))
        }
    }

    unsafe fn open(path: &Path, from: i64) -> Result<Self> {
        unsafe {
            let r = Self::reader(path)?;
            if let Some(r) = r.as_ref().filter(|_| from > SOUND_LEAD) {
                seek(r, from - SOUND_LEAD)?;
            }
            Ok(Self { r, run: SoundRun::new(sound_frames(from)) })
        }
    }

    /// The next `n` frames of sound; silence past the end.
    unsafe fn take(&mut self, n: i64) -> Result<Vec<u8>> {
        unsafe {
            while self.run.wants(n) {
                let Some(r) = &self.r else { break };
                let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
                r.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
                if let Some(s) = sample {
                    let buf = s.ConvertToContiguousBuffer()?;
                    let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                    buf.Lock(&mut p, None, Some(&mut len))?;
                    self.run.put(sound_frames(ts), std::slice::from_raw_parts(p, len as usize / SOUND_BLOCK * SOUND_BLOCK));
                    buf.Unlock()?;
                } else if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.r = None;
                }
            }
            Ok(self.run.take(n))
        }
    }
}

// ------------------------------------------------------------- writing

enum Frames {
    /// Frames in the card's memory, reused once the encoder lets go of them.
    Pool(IMFVideoSampleAllocatorEx),
    /// A copy of the target the processor can read.
    Copied(ID3D11Texture2D),
}

struct Output {
    w: IMFSinkWriter,
    video: u32,
    sound: Option<u32>,
    frames: Frames,
    /// Frames of sound written so far.
    sound_at: i64,
}

fn pack(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

unsafe fn picture_type(subtype: &GUID, scene: &Scene, rate: (u32, u32)) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(scene.width, scene.height))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(rate.0, rate.1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        Ok(t)
    }
}

impl Output {
    unsafe fn create(path: &Path, card: &Card, scene: &Scene, rate: (u32, u32), sound: bool) -> Result<Self> {
        unsafe {
            let a = attributes(4)?;
            a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            // `wait` does the holding back.
            a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            if let Some(m) = &card.manager {
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m)?;
            }
            let w = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &a).context("create the output file")?;
            let fps = rate.0 as f64 / rate.1 as f64;
            let out = picture_type(&MFVideoFormat_H264, scene, rate)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, scene.bitrate(fps))?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            let gop = (fps * 2.0).round().max(1.0) as u32;
            out.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, gop)?;
            // HD colours. Windows converts to these whatever is asked for, so
            // anything else here gives the wrong colours.
            out.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            out.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            let video = w.AddStream(&out).context("no video encoder")?;
            let input = picture_type(&MFVideoFormat_ARGB32, scene, rate)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, scene.width * 4)?;
            let enc = attributes(3)?;
            enc.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_CBR.0 as u32)?;
            enc.SetUINT32(&CODECAPI_AVEncMPVGOPSize, gop)?;
            // Reordered frames made playback stutter in the app.
            enc.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
            w.SetInputMediaType(video, &input, &enc).context("the encoder doesn't take this size")?;
            let sound = if sound {
                let aac = MFCreateMediaType()?;
                aac.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                aac.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                aac.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                aac.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SOUND_RATE as u32)?;
                aac.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
                let s = w.AddStream(&aac).context("no sound encoder")?;
                w.SetInputMediaType(s, &sound_type()?, None)?;
                Some(s)
            } else {
                None
            };
            let frames = match &card.manager {
                Some(m) => {
                    let mut pool: Option<IMFVideoSampleAllocatorEx> = None;
                    MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut pool as *mut _ as *mut *mut core::ffi::c_void)?;
                    let pool = pool.context("no frame pool")?;
                    pool.SetDirectXManager(m)?;
                    let pa = attributes(1)?;
                    pa.SetUINT32(&MF_SA_D3D11_BINDFLAGS, (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32)?;
                    pool.InitializeSampleAllocatorEx(4, POOL, &pa, &input).context("frame pool")?;
                    Frames::Pool(pool)
                }
                None => {
                    let mut d = texture_desc(scene.width, scene.height, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_FLAG(0));
                    d.Usage = D3D11_USAGE_STAGING;
                    d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                    let mut t = None;
                    card.device.CreateTexture2D(&d, None, Some(&mut t))?;
                    Frames::Copied(t.context("no texture")?)
                }
            };
            w.BeginWriting().context("start the encoder")?;
            Ok(Self { w, video, sound, frames, sound_at: 0 })
        }
    }

    /// Holds back until the encoder has caught up.
    unsafe fn wait(&self) -> Result<()> {
        unsafe {
            let started = Instant::now();
            loop {
                let mut s = MF_SINK_WRITER_STATISTICS { cb: std::mem::size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
                self.w.GetStatistics(self.video, &mut s)?;
                if s.qwNumSamplesReceived.saturating_sub(s.qwNumSamplesProcessed) <= QUEUE {
                    return Ok(());
                }
                if started.elapsed() > STUCK {
                    bail!("the encoder stopped");
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Writes what is drawn on the card's target.
    unsafe fn picture(&self, card: &Card, scene: &Scene, t: i64, dur: i64) -> Result<()> {
        unsafe {
            self.wait()?;
            let sample = match &self.frames {
                Frames::Pool(pool) => {
                    let started = Instant::now();
                    let sample = loop {
                        match pool.AllocateSample() {
                            Ok(s) => break s,
                            Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY && started.elapsed() < STUCK => std::thread::sleep(Duration::from_millis(1)),
                            Err(e) => return Err(e).context("no free frame"),
                        }
                    };
                    let buf = sample.GetBufferByIndex(0)?;
                    let d = buf.cast::<IMFDXGIBuffer>()?;
                    card.ctx.CopySubresourceRegion(&dxgi_texture(&d)?, d.GetSubresourceIndex()?, 0, 0, 0, &card.target, 0, None);
                    // Empty by its own account, and skipped, until told otherwise.
                    buf.SetCurrentLength(buf.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
                    sample
                }
                Frames::Copied(copy) => {
                    card.ctx.CopyResource(copy, &card.target);
                    let row = scene.width as usize * 4;
                    let size = row * scene.height as usize;
                    let buf = MFCreateMemoryBuffer(size as u32)?;
                    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                    card.ctx.Map(copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                    let mut p = std::ptr::null_mut();
                    let locked = buf.Lock(&mut p, None, None);
                    if locked.is_ok() {
                        for y in 0..scene.height as usize {
                            std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), p.add(y * row), row);
                        }
                    }
                    card.ctx.Unmap(copy, 0);
                    locked?;
                    buf.Unlock()?;
                    buf.SetCurrentLength(size as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buf)?;
                    sample
                }
            };
            sample.SetSampleTime(t)?;
            sample.SetSampleDuration(dur)?;
            self.w.WriteSample(self.video, &sample).context("write the picture")
        }
    }

    /// Writes sound up to the time `t`.
    unsafe fn sound_to(&mut self, sound: &mut Sound, t: i64) -> Result<()> {
        unsafe {
            let Some(stream) = self.sound else { return Ok(()) };
            let n = sound_frames(t) - self.sound_at;
            if n <= 0 {
                return Ok(());
            }
            let pcm = sound.take(n)?;
            let buf = MFCreateMemoryBuffer(pcm.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr(), p, pcm.len());
            buf.Unlock()?;
            buf.SetCurrentLength(pcm.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            let at = sound_time(self.sound_at);
            self.sound_at += n;
            s.SetSampleTime(at)?;
            s.SetSampleDuration(sound_time(self.sound_at) - at)?;
            self.w.WriteSample(stream, &s).context("write the sound")
        }
    }
}

fn make(hardware: bool, shots: &[Shot], pictures: &[Image], tmp: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    let stretches: Vec<Stretch> = shots
        .iter()
        .map(|(p, _)| {
            let to = p.to_ms.or_else(|| crate::store::mp4_duration_ms(&p.path)).with_context(|| format!("no video in {}", p.path.display()))?;
            Ok(Stretch { from: p.from_ms.max(0) * TICKS_PER_MS, to: to * TICKS_PER_MS })
        })
        .collect::<Result<_>>()?;
    let total = stretches.iter().map(|s| s.to - s.from).sum::<i64>().max(1);
    unsafe {
        let mut card = Card::new(hardware, shots[0].1, pictures)?;
        let mut has_sound = false;
        for (p, _) in shots {
            has_sound |= Sound::reader(&p.path)?.is_some();
        }
        let mut out: Option<Output> = None;
        let mut offset = 0i64;
        let mut drawn = 0u64;
        for ((part, scene), stretch) in shots.iter().zip(&stretches) {
            let mut video = Picture::open(&part.path, &card)?;
            if stretch.from > 0 {
                seek(&video.r, stretch.from)?;
            }
            let mut sound = Sound::open(&part.path, stretch.from)?;
            let out = match &mut out {
                Some(o) => o,
                None => out.insert(Output::create(tmp, &card, scene, video.rate, has_sound)?),
            };
            let end = offset + stretch.to - stretch.from;
            while let Some((ts, dur, s)) = video.next()? {
                if cancel() {
                    bail!(CANCELLED);
                }
                let t = match stretch.place(ts, dur) {
                    Frame::Before => continue,
                    Frame::After => break,
                    // The clip opens with a picture, whatever the footage does.
                    Frame::At(_) if drawn == 0 => 0,
                    Frame::At(t) => offset + t,
                };
                card.load(&s, &video.size)?;
                card.draw(scene);
                out.picture(&card, scene, t, dur)?;
                drawn += 1;
                out.sound_to(&mut sound, (t + SOUND_AHEAD).min(end))?;
                progress((t as f64 / total as f64).min(0.99) as f32);
            }
            out.sound_to(&mut sound, end)?;
            offset = end;
        }
        let Some(out) = out.filter(|_| drawn > 0) else { bail!("no footage in that range") };
        out.w.Finalize().context("finish the output file")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::VideoReader;
    use std::path::PathBuf;

    fn media(n: u32) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests-media/chunk{n}.mp4"))
    }

    fn part(n: u32, from_ms: i64, to_ms: Option<i64>) -> Part {
        Part { path: media(n), from_ms, to_ms }
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("vshub-render-{name}-{}.mp4", std::process::id()))
    }

    /// Renders in software, as every PC and the test machines can.
    fn soft(name: &str, parts: &[Part], scene: &Scene, pictures: &[Image]) -> PathBuf {
        crate::health::mf_start().unwrap();
        let out = temp(name);
        let shots: Vec<Shot> = parts.iter().map(|p| (p.clone(), scene)).collect();
        make(false, &shots, pictures, &out, &mut |_| {}, &|| false).unwrap();
        out
    }

    fn frame(path: &Path, ms: i64) -> Image {
        let mut got = None;
        VideoReader::open(path)
            .unwrap()
            .sample(ms, i64::MAX, 1, &mut |_, img| {
                got = Some(img);
                Ok(false)
            })
            .unwrap();
        got.unwrap()
    }

    /// Mean difference per channel over an area of `a` and one of `b`.
    fn difference(a: &Image, (ax, ay): (u32, u32), b: &Image, (bx, by): (u32, u32), (w, h): (u32, u32)) -> f64 {
        let px = |i: &Image, x: u32, y: u32| {
            let o = ((y * i.width + x) * 4) as usize;
            [i.bgra[o] as f64, i.bgra[o + 1] as f64, i.bgra[o + 2] as f64]
        };
        let mut sum = 0.0;
        for y in 0..h {
            for x in 0..w {
                let (p, q) = (px(a, ax + x, ay + y), px(b, bx + x, by + y));
                sum += (0..3).map(|c| (p[c] - q[c]).abs()).sum::<f64>() / 3.0;
            }
        }
        sum / (w * h) as f64
    }

    #[test]
    fn cuts_are_exact() {
        // 3.1..4.6 s: between keyframes, at 30 fps.
        let out = soft("exact", &[part(1, 3_100, Some(4_600))], &Scene::plain(320, 180), &[]);
        let h = crate::health::check_file(&out);
        assert!(h.ok(), "{h:?}");
        assert_eq!(h.video_frames, 45, "{h:?}");
        assert!((h.audio_s.unwrap() - 1.5).abs() < 0.06, "{h:?}");
        // The first and a later frame are the ones asked for, colours intact.
        for ms in [0, 1_000] {
            let (got, want) = (frame(&out, ms), frame(&media(1), 3_100 + ms));
            let d = difference(&got, (0, 0), &want, (0, 0), (320, 180));
            assert!(d < 6.0, "at {ms} ms the picture is {d:.1} off");
        }
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn joins_parts_without_a_gap() {
        let out = soft("join", &[part(1, 5_000, None), part(2, 0, Some(1_000))], &Scene::plain(320, 180), &[]);
        let h = crate::health::check_file(&out);
        assert!(h.ok(), "{h:?}");
        assert_eq!(h.video_frames, 60, "{h:?}");
        let d = difference(&frame(&out, 1_500), (0, 0), &frame(&media(2), 500), (0, 0), (320, 180));
        assert!(d < 6.0, "the second part is {d:.1} off");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn draws_the_layers_where_they_belong() {
        // Vertical: the picture on top, the recording whole below it, and its
        // right half again, twice the size, under that.
        let red = Image { width: 2, height: 2, bgra: [0, 0, 255, 255].repeat(4) };
        let px = |x: f32, y: f32, w: f32, h: f32| Rect { x: x / 720.0, y: y / 1280.0, w: w / 720.0, h: h / 1280.0 };
        let scene = Scene {
            width: 720,
            height: 1280,
            background: [0, 0, 255],
            layers: vec![
                Layer::Video { crop: Rect::FULL, place: px(0.0, 100.0, 320.0, 180.0) },
                Layer::Video { crop: Rect { x: 0.5, y: 0.0, w: 0.5, h: 0.5 }, place: px(0.0, 300.0, 320.0, 180.0) },
                Layer::Picture { index: 0, place: px(0.0, 0.0, 360.0, 80.0), opacity: 1.0 },
                Layer::Picture { index: 0, place: px(360.0, 0.0, 360.0, 80.0), opacity: 0.5 },
            ],
        };
        let out = soft("layers", &[part(1, 1_000, Some(1_500))], &scene, &[red]);
        let (got, src) = (frame(&out, 0), frame(&media(1), 1_000));
        assert_eq!((got.width, got.height), (720, 1280));
        let at = |x: u32, y: u32| {
            let o = ((y * got.width + x) * 4) as usize;
            [got.bgra[o + 2], got.bgra[o + 1], got.bgra[o]]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 12);
        assert!(near(at(180, 40), [255, 0, 0]), "picture: {:?}", at(180, 40));
        assert!(near(at(540, 40), [128, 0, 128]), "half see-through: {:?}", at(540, 40));
        assert!(near(at(600, 1200), [0, 0, 255]), "background: {:?}", at(600, 1200));
        let whole = difference(&got, (0, 100), &src, (0, 0), (320, 180));
        assert!(whole < 6.0, "the recording is {whole:.1} off");
        // Every second pixel of the enlarged piece against the source.
        let mut half = Image { width: 160, height: 90, bgra: Vec::new() };
        for y in 0..90u32 {
            for x in 0..160u32 {
                let o = (((300 + y * 2) * got.width + x * 2) * 4) as usize;
                half.bgra.extend_from_slice(&got.bgra[o..o + 4]);
            }
        }
        let piece = difference(&half, (0, 0), &src, (160, 0), (160, 90));
        assert!(piece < 10.0, "the piece is {piece:.1} off");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn each_part_is_drawn_its_own_way() {
        crate::health::mf_start().unwrap();
        let red = Image { width: 2, height: 2, bgra: [0, 0, 255, 255].repeat(4) };
        let (plain, mut covered) = (Scene::plain(1280, 720), Scene::plain(1280, 720));
        covered.layers.push(Layer::Picture { index: 0, place: Rect::FULL, opacity: 1.0 });
        let out = temp("ways");
        make(false, &[(part(1, 0, Some(500)), &plain), (part(1, 0, Some(500)), &covered)], &[red], &out, &mut |_| {}, &|| false).unwrap();
        // Inside the fourth bar: blue in the footage, red under the picture.
        let px = |ms| {
            let f = frame(&out, ms);
            let o = ((f.height * 3 / 4 * f.width + f.width * 9 / 16) * 4) as usize;
            [f.bgra[o + 2], f.bgra[o + 1], f.bgra[o]]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 20);
        assert!(near(px(100), [0, 0, 255]), "{:?}", px(100));
        assert!(near(px(700), [255, 0, 0]), "{:?}", px(700));
        let sizes = render(&[(part(1, 0, None), &plain), (part(1, 0, None), &Scene::plain(320, 180))], &[], &out, &mut |_| {}, &|| false);
        assert!(sizes.is_err());
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn a_stopped_or_failed_render_leaves_nothing() {
        let out = temp("stopped");
        let e = render(&[(part(1, 0, None), &Scene::plain(320, 180))], &[], &out, &mut |_| {}, &|| true).unwrap_err();
        assert_eq!(e.to_string(), CANCELLED);
        assert!(render(&[(part(1, 60_000, Some(61_000)), &Scene::plain(320, 180))], &[], &out, &mut |_| {}, &|| false).is_err());
        assert!(!out.exists() && !out.with_extension("mp4.part").exists());
    }

    /// Whichever way this PC can do it: the graphics card, or software.
    #[test]
    fn renders_with_what_the_pc_has() {
        let out = temp("any");
        let mut last = 0.0;
        render(&[(part(1, 500, Some(2_500)), &Scene::plain(1280, 720))], &[], &out, &mut |p| last = p, &|| false).unwrap();
        assert_eq!(last, 1.0);
        let h = crate::health::check_file(&out);
        assert!(h.ok(), "{h:?}");
        assert_eq!((h.width, h.height, h.video_frames), (1280, 720, 60), "{h:?}");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn reads_pictures_with_see_through_parts() {
        // Our own icon: transparent inside, white frame.
        let img = picture(crate::icons::png(64, false)).unwrap();
        assert_eq!((img.width, img.height), (64, 64));
        assert_eq!(img.bgra[..4], [255, 255, 255, 255]);
        assert!(img.bgra.chunks(4).any(|p| p == [0, 0, 0, 0]));
        assert!(picture(b"not a picture").is_err());
    }
}
