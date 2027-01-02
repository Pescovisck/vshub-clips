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

use crate::accent::{Accent, Slowed, Steady, nearer};
use crate::clip::TICKS_PER_MS;
use crate::export::Part;
use crate::ocr::Image;
use crate::audio_mix::{MicConverter, SampleFormat};
use crate::captions::{self, Caption};
use crate::music::{Loudness, Mix, Track};
use crate::scene::{Frame, Layer, Rect, SOUND_BLOCK, Scene, SoundRun, Stretch};
use crate::transition::{Join, crossfade};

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

/// What a video has to keep to when its file can't be big. Bits per second for
/// the picture and the sound, and the most frames per second.
#[derive(Debug, Clone, PartialEq)]
pub struct Squeeze {
    pub video: u32,
    pub sound: u32,
    pub fps: u32,
}

/// A stretch of footage and how it is drawn.
pub type Shot<'a> = (Part, &'a Scene);

/// Makes the `shots`, one after the other, into `out`. Their scenes are all
/// the same size. Those whose index is in `joins` come in with a transition.
/// `accents` has what happens at the big moments of each, or is empty, and so
/// for `captions`, the lines that show in front of everything else.
/// `pictures` have premultiplied alpha (see `picture`). `music` plays from
/// start to end. `fade_out_ms` fades the picture and sound to black at the end.
/// `progress` gets 0..1; `cancel` stops early. A file that isn't finished is removed.
#[allow(clippy::too_many_arguments)]
pub fn render(shots: &[Shot], joins: &[usize], accents: &[Accent], captions: &[Vec<Caption>], pictures: &[Image], music: Option<&Track>, fade_out_ms: i64, out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    render_as(shots, joins, accents, captions, pictures, music, None, fade_out_ms, crate::accent::Style::Montage, out, progress, cancel)
}

/// Same as `render`, using the selected editing `style` for transition choices and pacing.
#[allow(clippy::too_many_arguments)]
pub fn render_with_style(shots: &[Shot], joins: &[usize], accents: &[Accent], captions: &[Vec<Caption>], pictures: &[Image], music: Option<&Track>, fade_out_ms: i64, style: crate::accent::Style, out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    render_as(shots, joins, accents, captions, pictures, music, None, fade_out_ms, style, out, progress, cancel)
}

/// The `shots`, one after the other, in a file that is kept small.
pub fn render_small(shots: &[Shot], squeeze: &Squeeze, out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    render_as(shots, &[], &[], &[], &[], None, Some(squeeze), 0, crate::accent::Style::Montage, out, progress, cancel)
}

#[allow(clippy::too_many_arguments)]
fn render_as(shots: &[Shot], joins: &[usize], accents: &[Accent], captions: &[Vec<Caption>], pictures: &[Image], music: Option<&Track>, squeeze: Option<&Squeeze>, fade_out_ms: i64, style: crate::accent::Style, out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    crate::health::mf_start()?;
    let Some((_, first)) = shots.first() else { bail!("no footage to export") };
    for (_, scene) in shots {
        scene.check(pictures.len())?;
        if (scene.width, scene.height) != (first.width, first.height) {
            bail!("the parts of a video have different sizes");
        }
    }
    if captions.iter().flatten().any(|c| c.index >= pictures.len() || !c.place.valid()) {
        bail!("a caption is out of place");
    }
    let tmp = out.with_extension("mp4.part");
    let mut res = Err(anyhow!("not started"));
    for hardware in [true, false] {
        let started = Instant::now();
        res = make_with_style(hardware, shots, joins, accents, captions, pictures, music, squeeze, fade_out_ms, style, &tmp, progress, cancel);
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
cbuffer C : register(b0) { float4 place; float4 crop; float opacity; float solid; float2 unused; float4 impact; };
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
    float2 lo = crop.xy;
    float2 hi = crop.xy + crop.zw;
    float2 uv = clamp(i.uv + impact.xy, lo, hi);
    float4 c;
    if (solid > 0.5 && impact.z > 1e-5) {
        float2 s = float2(impact.z, 0);
        float r = tex.Sample(smp, clamp(uv + s, lo, hi)).r;
        float g = tex.Sample(smp, uv).g;
        float b = tex.Sample(smp, clamp(uv - s, lo, hi)).b;
        c = float4(r, g, b, 1);
    } else {
        c = tex.Sample(smp, uv);
        c.a = max(c.a, solid);
    }
    if (solid > 0.5 && impact.w > 1e-5) {
        float2 half_sz = max(crop.zw * 0.5, float2(1e-4, 1e-4));
        float2 d = (i.uv - (crop.xy + half_sz)) / half_sz;
        float r2 = dot(d, d);
        float flash = impact.w * 0.28 * saturate(1.0 - r2 * 0.45);
        float vig = 1.0 - impact.w * 0.32 * smoothstep(0.55, 1.85, r2);
        c.rgb = saturate(c.rgb * vig + (1.0 - c.rgb) * flash);
    }
    return c * opacity;
}

// Transitions: `p` goes from 0 (all of the clip before) to 1 (all of the next).
// Only `area` moves; `edge` is a pixel of it.
cbuffer J : register(b1) { float kind; float p; float way; float aspect; float4 area; float2 edge; float2 spare; };
Texture2D before : register(t0);
Texture2D after : register(t1);

// Past an edge the picture goes on mirrored, so there's never an empty corner.
float2 mirrored(float2 u) { return area.xy + clamp(1 - abs(1 - fmod(abs(u), 2)), edge, 1 - edge) * area.zw; }
float3 from_before(float2 u) { return before.SampleLevel(smp, mirrored(u), 0).rgb; }
float3 from_after(float2 u) { return after.SampleLevel(smp, mirrored(u), 0).rgb; }
float hash(float2 v) { return frac(sin(dot(v, float2(12.9898, 78.233))) * 43758.5453); }

#define TAPS 24
float4 join(V i) : SV_Target {
    // Slow, fast, slow; `speed` is how fast it goes now.
    float q = p * p * p * (p * (p * 6 - 15) + 10);
    float speed = 30 * p * p * (1 - p) * (1 - p);
    // Taps start a little apart from pixel to pixel: grain instead of steps.
    float grain = hash(i.pos.xy) - 0.5;
    float2 uv = (i.uv - area.xy) / area.zw;
    if (any(uv < 0) || any(uv > 1)) {
        return float4(lerp(before.SampleLevel(smp, i.uv, 0).rgb, after.SampleLevel(smp, i.uv, 0).rgb, smoothstep(0.4, 0.6, p)), 1);
    }
    float3 sum = 0;
    if (kind < 1.5) {
        // Whip and swipe: the two pictures side by side, blurred by the motion.
        float2 along = kind < 0.5 ? float2(1, 0) : float2(0, 1);
        [loop] for (int n = 0; n < TAPS; n++) {
            float at = q + ((n + 0.5 + grain) / TAPS - 0.5) * speed * 0.13;
            float2 u = uv + along * way * at;
            float x = dot(u, along) * way + (way < 0 ? 1 : 0);
            sum += x < 1 ? from_before(u) : from_after(u - along * way);
        }
        return float4(sum / TAPS, 1);
    }
    if (kind < 3.5) {
        // Zoom and spin, around the middle.
        bool turn = kind > 2.5;
        float mixed = smoothstep(0.4, 0.6, p);
        float2 c = (uv - 0.5) * float2(aspect, 1);
        [loop] for (int m = 0; m < TAPS; m++) {
            float at = q + ((m + 0.5 + grain) / TAPS - 0.5) * speed * 0.13;
            float2 a, b;
            if (turn) {
                float t = way * at * 1.5708;
                float closer = 1 / (1 + 0.35 * sin(3.14159 * p));
                float2 r = float2(c.x * cos(t) - c.y * sin(t), c.x * sin(t) + c.y * cos(t)) * closer;
                a = r;
                b = float2(r.y, -r.x) * way; // a quarter turn back
            } else {
                a = c * exp2(-1.6 * at);
                b = c * exp2(-1.6 * (at - 1));
            }
            float2 whole = float2(aspect, 1);
            sum += lerp(from_before(a / whole + 0.5), from_after(b / whole + 0.5), mixed);
        }
        return float4(sum / TAPS, 1);
    }
    if (kind < 4.5) {
        // Flash: quickly up, slowly down, never all the way to white.
        float d = p - 0.4;
        float light = 0.8 * exp(-d * d / (d < 0 ? 0.012 : 0.05));
        light *= smoothstep(0, 0.1, p) * smoothstep(1, 0.8, p);
        float2 u = (uv - 0.5) * (1 - 0.06 * (1 - p) * smoothstep(0.3, 0.5, p)) + 0.5;
        float3 c = lerp(from_before(uv), from_after(u), smoothstep(0.3, 0.5, p));
        return float4(c + (1 - c) * light, 1);
    }
    // Glitch: each band changes over once, at its own time.
    float beat = floor(p * 10);
    float amount = sin(3.14159 * p);
    float band = floor(uv.y * 9) + floor(frac(uv.y * 9) * 3) * 0.31 * floor(hash(float2(floor(uv.y * 9), 3)) * 2);
    float aside = (hash(float2(band, beat)) - 0.5) * (hash(float2(band, beat + 40)) > 0.45 ? 1 : 0) * amount * 0.3;
    float split = 0.014 * amount * way;
    bool next = hash(float2(band, 11)) * 0.6 + 0.2 < p;
    float2 u = uv + float2(aside, 0);
    float2 s = float2(split, 0);
    if (next) {
        return float4(from_after(u + s).r, from_after(u).g, from_after(u - s).b, 1);
    }
    return float4(from_before(u + s).r, from_before(u).g, from_before(u - s).b, 1);
}
"#;

#[repr(C)]
struct JoinConsts {
    kind: f32,
    p: f32,
    way: f32,
    aspect: f32,
    area: Rect4,
    edge: [f32; 2],
    unused: [f32; 2],
}

#[repr(C)]
struct Consts {
    place: Rect4,
    crop: Rect4,
    opacity: f32,
    /// 1: the texture's alpha means nothing (video).
    solid: f32,
    unused: [f32; 2],
    /// [shake_x, shake_y, rgb_split, flash_vignette]
    impact: [f32; 4],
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
    /// What layers are drawn with, and the transitions.
    layer_ps: Option<ID3D11PixelShader>,
    join_ps: Option<ID3D11PixelShader>,
    join_consts: ID3D11Buffer,
    /// The two clips of a transition, each drawn whole. Made when needed.
    sides: Vec<(Texture, ID3D11RenderTargetView)>,
    target: ID3D11Texture2D,
    target_view: ID3D11RenderTargetView,
    /// The current frame of the recording, and the one after it for when they
    /// are mixed.
    frames: [Option<Texture>; 2],
    /// How much of the one after shows (0..1), and how many times bigger the
    /// middle of the recording is.
    mixed: f32,
    closer: f32,
    impact: [f32; 4],
    black: Texture,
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
            let mut join_ps = None;
            device.CreatePixelShader(bytes_of(&compile(b"join\0", b"ps_4_0\0")?), None, Some(&mut join_ps))?;
            let buffer = |size: usize| -> Result<ID3D11Buffer> {
                let mut b = None;
                device.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut b))?;
                b.context("no buffer")
            };
            let (consts, join_consts) = (buffer(std::mem::size_of::<Consts>())?, buffer(std::mem::size_of::<JoinConsts>())?);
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
            ctx.PSSetConstantBuffers(0, Some(&[Some(consts.clone()), Some(join_consts.clone())]));
            ctx.PSSetSamplers(0, Some(&[smp]));
            ctx.OMSetBlendState(over.as_ref(), None, u32::MAX);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: scene.width as f32, Height: scene.height as f32, MaxDepth: 1.0, ..Default::default() }]));

            let black = {
                let mut tex = None;
                device.CreateTexture2D(&texture_desc(1, 1, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE), None, Some(&mut tex))?;
                let tex = tex.context("no texture")?;
                let mut view = None;
                device.CreateShaderResourceView(&tex, None, Some(&mut view))?;
                let px: [u8; 4] = [0, 0, 0, 255];
                ctx.UpdateSubresource(&tex, 0, None, px.as_ptr() as _, 4, 0);
                Texture { tex, view: view.context("no view")?, w: 1, h: 1, format: DXGI_FORMAT_B8G8R8A8_UNORM }
            };
            let mut card = Self { device, ctx, manager, consts, layer_ps: ps, join_ps, join_consts, sides: Vec::new(), target, target_view, frames: [None, None], mixed: 0.0, closer: 1.0, impact: [0.0; 4], black, pictures: Vec::new() };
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

    unsafe fn frame_texture(&mut self, which: usize, w: u32, h: u32, format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
        unsafe {
            if self.frames[which].as_ref().is_none_or(|f| (f.w, f.h, f.format) != (w, h, format)) {
                self.frames[which] = Some(self.texture(w, h, format)?);
            }
            Ok(self.frames[which].as_ref().unwrap().tex.clone())
        }
    }

    /// Takes a decoded frame, from the card's memory or the computer's: the
    /// current one (0), or the one after it (1).
    unsafe fn load(&mut self, which: usize, s: &IMFSample, size: &Size) -> Result<()> {
        unsafe {
            let buf = s.GetBufferByIndex(0)?;
            if let Ok(d) = buf.cast::<IMFDXGIBuffer>() {
                let src = dxgi_texture(&d)?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                src.GetDesc(&mut desc);
                let tex = self.frame_texture(which, size.w.min(desc.Width), size.h.min(desc.Height), desc.Format)?;
                let area = D3D11_BOX { left: 0, top: 0, front: 0, right: size.w.min(desc.Width), bottom: size.h.min(desc.Height), back: 1 };
                self.ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, &src, d.GetSubresourceIndex()?, Some(&area));
                return Ok(());
            }
            let tex = self.frame_texture(which, size.w, size.h, DXGI_FORMAT_B8G8R8A8_UNORM)?;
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

    /// Draws the scene with the current frame.
    unsafe fn draw(&self, scene: &Scene) {
        unsafe { self.draw_to(&self.target_view, scene, scene.layers.len()) }
    }

    /// The same, as one side of a transition: 0 for the clip before, 1 for the
    /// next. Leaves out the last `steady` layers.
    unsafe fn draw_side(&mut self, side: usize, scene: &Scene, steady: usize) -> Result<()> {
        unsafe {
            while self.sides.len() < 2 {
                let mut tex = None;
                let bind = D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0);
                self.device.CreateTexture2D(&texture_desc(scene.width, scene.height, DXGI_FORMAT_B8G8R8A8_UNORM, bind), None, Some(&mut tex))?;
                let tex = tex.context("no texture")?;
                let (mut view, mut target) = (None, None);
                self.device.CreateShaderResourceView(&tex, None, Some(&mut view))?;
                self.device.CreateRenderTargetView(&tex, None, Some(&mut target))?;
                let t = Texture { tex, view: view.context("no view")?, w: scene.width, h: scene.height, format: DXGI_FORMAT_B8G8R8A8_UNORM };
                self.sides.push((t, target.context("no view")?));
            }
            self.draw_to(&self.sides[side].1, scene, scene.layers.len() - steady);
            Ok(())
        }
    }

    /// Draws a transition between the two sides, `p` (0..1) of the way, and the
    /// last `steady` layers of the scene over it. Only `area` of them moves.
    unsafe fn draw_join(&self, join: &Join, p: f32, area: &Rect, scene: &Scene, steady: usize) {
        unsafe {
            let (w, h) = (area.w * scene.width as f32, area.h * scene.height as f32);
            let c = JoinConsts { kind: join.kind as u32 as f32, p: p.clamp(0.0, 1.0), way: join.way, aspect: w / h, area: rect4(area), edge: [1.0 / w, 1.0 / h], unused: [0.0; 2] };
            self.ctx.UpdateSubresource(&self.join_consts, 0, None, &c as *const JoinConsts as _, 0, 0);
            let whole = Consts { place: rect4(&Rect::FULL), crop: rect4(&Rect::FULL), opacity: 1.0, solid: 1.0, unused: [0.0; 2], impact: [0.0; 4] };
            self.ctx.UpdateSubresource(&self.consts, 0, None, &whole as *const Consts as _, 0, 0);
            self.ctx.OMSetRenderTargets(Some(&[Some(self.target_view.clone())]), None);
            self.ctx.PSSetShader(self.join_ps.as_ref(), None);
            self.ctx.PSSetShaderResources(0, Some(&[Some(self.sides[0].0.view.clone()), Some(self.sides[1].0.view.clone())]));
            self.ctx.Draw(4, 0);
            self.ctx.PSSetShaderResources(0, Some(&[None, None]));
            self.ctx.PSSetShader(self.layer_ps.as_ref(), None);
            self.layers(&scene.layers[scene.layers.len() - steady..]);
        }
    }

    /// The captions that show with the footage at `t`, over what is drawn.
    unsafe fn say(&self, all: &[Caption], t: i64) {
        for c in captions::at(all, t) {
            unsafe {
                self.piece(&self.pictures[c.index], &Rect::FULL, &c.place, 1.0, 0.0, [0.0; 4]);
                self.ctx.PSSetShaderResources(0, Some(&[None]));
            }
        }
    }

    /// Fades the whole frame toward black (0..1).
    unsafe fn fade(&self, amount: f32) {
        let a = amount.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        unsafe {
            self.piece(&self.black, &Rect::FULL, &Rect::FULL, a, 0.0, [0.0; 4]);
            self.ctx.PSSetShaderResources(0, Some(&[None]));
        }
    }

    unsafe fn draw_to(&self, target: &ID3D11RenderTargetView, scene: &Scene, layers: usize) {
        unsafe {
            let [r, g, b] = scene.background.map(|c| c as f32 / 255.0);
            self.ctx.ClearRenderTargetView(target, &[r, g, b, 1.0]);
            self.ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            self.layers(&scene.layers[..layers]);
        }
    }

    unsafe fn piece(&self, t: &Texture, crop: &Rect, place: &Rect, opacity: f32, solid: f32, impact: [f32; 4]) {
        unsafe {
            let c = Consts { place: rect4(place), crop: rect4(crop), opacity, solid, unused: [0.0; 2], impact };
            self.ctx.UpdateSubresource(&self.consts, 0, None, &c as *const Consts as _, 0, 0);
            self.ctx.PSSetShaderResources(0, Some(&[Some(t.view.clone())]));
            self.ctx.Draw(4, 0);
        }
    }

    unsafe fn layers(&self, layers: &[Layer]) {
        unsafe {
            for l in layers {
                match l {
                    Layer::Video { crop, place } => {
                        let Some(f) = &self.frames[0] else { continue };
                        let main_view = crop.x < 0.5 && crop.x + crop.w > 0.5 && crop.y < 0.5 && crop.y + crop.h > 0.5;
                        let imp = if main_view { self.impact } else { [0.0; 4] };
                        let crop = nearer(crop, self.closer);
                        self.piece(f, &crop, place, 1.0, 1.0, imp);
                        if let Some(f) = self.frames[1].as_ref().filter(|_| self.mixed > 0.0) {
                            self.piece(f, &crop, place, self.mixed, 1.0, imp);
                        }
                    }
                    Layer::Picture { index, place, opacity } => self.piece(&self.pictures[*index], &Rect::FULL, place, *opacity, 0.0, [0.0; 4]),
                }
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
            if card.manager.is_none() {
                let ex = r.cast::<IMFSourceReaderEx>()?;
                keep_times(|i, t| ex.GetTransformForStream(VIDEO, i, None, t));
            }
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

/// Without a graphics card, Windows converts pictures with a step that also
/// evens out their times: it drops and repeats frames to come to the average
/// rate. Tells every step of a stream to leave the times alone.
unsafe fn keep_times(step: impl Fn(u32, *mut Option<IMFTransform>) -> windows::core::Result<()>) {
    for i in 0.. {
        let mut t = None;
        if step(i, &mut t).is_err() {
            break;
        }
        let set = t.and_then(|t: IMFTransform| unsafe { t.GetAttributes() }.ok()).map(|a| unsafe { a.SetUINT32(&MF_XVP_DISABLE_FRC, 1) });
        log::debug!("step {i}: {set:?}");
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
    /// For files Windows doesn't bring to our kind of sound by itself.
    convert: Option<MicConverter>,
    run: SoundRun,
    /// With slow motion in it.
    slowed: Option<Slowed>,
}

impl Sound {
    /// The file's sound, or None if it has none.
    unsafe fn reader(path: &Path) -> Result<Option<(IMFSourceReader, Option<MicConverter>)>> {
        unsafe {
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attributes(1)?).with_context(|| format!("open {}", path.display()))?;
            r.SetStreamSelection(ALL, false)?;
            if r.GetNativeMediaType(AUDIO, 0).is_err() {
                return Ok(None);
            }
            r.SetStreamSelection(AUDIO, true)?;
            if r.SetCurrentMediaType(AUDIO, None, &sound_type()?).is_ok() {
                return Ok(Some((r, None)));
            }
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            r.SetCurrentMediaType(AUDIO, None, &t).context("the sound can't be decoded")?;
            let t = r.GetCurrentMediaType(AUDIO)?;
            let (channels, rate) = (t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?, t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?);
            Ok(Some((r, Some(MicConverter::new(SampleFormat::F32, channels as usize, rate)))))
        }
    }

    unsafe fn open(path: &Path, from: i64) -> Result<Self> {
        unsafe {
            let (r, convert) = Self::reader(path)?.map_or((None, None), |(r, c)| (Some(r), c));
            if let Some(r) = r.as_ref().filter(|_| from > SOUND_LEAD) {
                seek(r, from - SOUND_LEAD)?;
            }
            Ok(Self { r, convert, run: SoundRun::new(sound_frames(from)), slowed: None })
        }
    }

    /// The same, at the pace of the picture.
    unsafe fn paced(path: &Path, from: i64, accent: Accent) -> Result<Self> {
        let slowed = accent.has_slow().then(|| Slowed::new(accent, from, SOUND_RATE));
        Ok(Self { slowed, ..unsafe { Self::open(path, from)? } })
    }

    /// The next `n` frames of sound; silence past the end.
    unsafe fn take(&mut self, n: i64) -> Result<Vec<u8>> {
        let Some(mut s) = self.slowed.take() else { return unsafe { self.read(n) } };
        let pcm = s.take(n, |n| unsafe { self.read(n) });
        self.slowed = Some(s);
        pcm
    }

    /// The next `n` frames in the file.
    unsafe fn read(&mut self, n: i64) -> Result<Vec<u8>> {
        unsafe {
            while self.run.wants(n) {
                let Some(r) = &self.r else { break };
                let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
                r.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
                if let Some(s) = sample {
                    let buf = s.ConvertToContiguousBuffer()?;
                    let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                    buf.Lock(&mut p, None, Some(&mut len))?;
                    match &mut self.convert {
                        None => self.run.put(sound_frames(ts), std::slice::from_raw_parts(p, len as usize / SOUND_BLOCK * SOUND_BLOCK)),
                        Some(c) => {
                            let pcm: Vec<u8> = c.convert(std::slice::from_raw_parts(p, len as usize)).iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
                            self.run.put(sound_frames(ts), &pcm);
                        }
                    }
                    buf.Unlock()?;
                } else if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.r = None;
                }
            }
            Ok(self.run.take(n))
        }
    }
}

/// Hands over a file's sound a second at a time, with the ms each starts at.
pub fn listen(path: &Path, mut put: impl FnMut(i64, &[[i16; 2]])) -> Result<()> {
    crate::health::mf_start()?;
    unsafe {
        let mut s = Sound::open(path, 0)?;
        if s.r.is_none() {
            bail!("no sound in {}", path.display());
        }
        let mut ms = 0;
        while s.r.is_some() {
            let pcm = s.take(SOUND_RATE)?;
            let frames: Vec<[i16; 2]> = pcm.chunks_exact(SOUND_BLOCK).map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])]).collect();
            put(ms, &frames);
            ms += 1_000;
        }
    }
    Ok(())
}

/// The sound of a part as `voice` takes it, with silence where the file has none.
pub fn heard(p: &Part, cancel: &dyn Fn() -> bool) -> Result<Vec<f32>> {
    crate::health::mf_start()?;
    let to = p.to_ms.or_else(|| crate::store::mp4_duration_ms(&p.path)).with_context(|| format!("no video in {}", p.path.display()))?;
    let mut left = sound_frames((to - p.from_ms).max(0) * TICKS_PER_MS);
    let (mut out, mut thin) = (Vec::new(), crate::voice::Thinner::new());
    unsafe {
        let mut s = Sound::open(&p.path, p.from_ms.max(0) * TICKS_PER_MS)?;
        while left > 0 {
            if cancel() {
                bail!(CANCELLED);
            }
            let n = left.min(SOUND_RATE);
            let frames: Vec<[i16; 2]> = s.take(n)?.chunks_exact(SOUND_BLOCK).map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])]).collect();
            thin.put(&frames, &mut out);
            left -= n;
        }
    }
    Ok(out)
}

/// Can this file be music: does it play, and is there anything to hear?
pub fn check_music(path: &Path) -> Result<()> {
    crate::health::mf_start()?;
    let heard = unsafe { song(path, 0, SOUND_RATE * 60, &|| false) };
    match heard {
        Ok(pcm) if pcm.len() >= SOUND_RATE as usize * SOUND_BLOCK => Ok(()),
        Ok(_) => bail!("There's nothing to hear in that file."),
        Err(e) => {
            log::warn!("adding music: {e:#}");
            bail!("That file can't be played. Pick another one.")
        }
    }
}

/// A song from the frame `from`, up to `frames` of it. Without silence at its
/// ends, unless it's one that is exact already. Returns `(pcm, trimmed_start_ms)`.
unsafe fn song_with_trim(path: &Path, from: i64, frames: i64, cancel: &dyn Fn() -> bool) -> Result<(Vec<u8>, i64)> {
    if crate::music::is_ogg(path) {
        return Ok((crate::music::ogg(path, from as usize, frames as usize, cancel)?, 0));
    }
    unsafe {
        let mut s = Sound::open(path, sound_time(from))?;
        let (mut pcm, mut left) = (Vec::new(), frames);
        while left > 0 && s.r.is_some() {
            if cancel() {
                bail!(CANCELLED);
            }
            let n = left.min(SOUND_RATE);
            pcm.extend(s.take(n)?);
            left -= n;
        }
        let trimmed = crate::music::trim_count(&mut pcm, s.r.is_none());
        let trimmed_ms = (trimmed as i64 * 1000) / SOUND_RATE;
        Ok((pcm, trimmed_ms))
    }
}

/// A song from the frame `from`, up to `frames` of it. Without silence at its
/// ends, unless it's one that is exact already.
unsafe fn song(path: &Path, from: i64, frames: i64, cancel: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    unsafe { song_with_trim(path, from, frames, cancel).map(|(pcm, _)| pcm) }
}

/// Un-trimmed waveform and auto-detected beat hits aligned 1:1 with browser `<audio>`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SongAnalysis {
    pub dur_ms: i64,
    pub peaks: Vec<u8>,
    pub auto_hits_ms: Vec<i64>,
    pub bpm: Option<f32>,
    pub all_beats_ms: Vec<i64>,
    pub downbeat_phase: usize,
}

/// Decodes `path` from frame 0 without trimming silence so the UI waveform
/// and auto-detected beat timestamps match browser playback exactly.
pub fn analyze_song(path: &Path, bins: usize) -> Result<SongAnalysis> {
    crate::health::mf_start()?;
    let max_frames = SOUND_RATE * 900; // 15 min cap
    let pcm = if crate::music::is_ogg(path) {
        crate::music::ogg(path, 0, max_frames as usize, &|| false)?
    } else {
        unsafe {
            let mut s = Sound::open(path, 0)?;
            let (mut out, mut left) = (Vec::new(), max_frames);
            while left > 0 && s.r.is_some() {
                let n = left.min(SOUND_RATE);
                out.extend(s.take(n)?);
                left -= n;
            }
            out
        }
    };
    let dur_ms = (pcm.len() / SOUND_BLOCK) as i64 * 1000 / SOUND_RATE;
    let peaks = crate::music::waveform_peaks(&pcm, bins.clamp(64, 1024));
    let grid = crate::music::detect_beats(&pcm);
    let auto_hits_ms = if grid.bpm.is_some() && !grid.beats_ms.is_empty() {
        crate::music::select_beats(&grid, 2_500)
    } else {
        crate::music::detect_hits(&pcm, 2_500)
    };
    Ok(SongAnalysis {
        dur_ms,
        peaks,
        auto_hits_ms,
        bpm: grid.bpm.map(|b| (b * 10.0).round() / 10.0),
        all_beats_ms: grid.beats_ms,
        downbeat_phase: grid.downbeat_phase,
    })
}

/// Returns music hit timestamps (in ms on the reel's timeline) from custom
/// `hits_ms` on each entry or automatic low/full-band peak detection.
pub fn track_hits(track: &Track, approx_ms: i64) -> Result<Vec<i64>> {
    crate::health::mf_start()?;
    let entries = track.entries();
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let crossfade_ms = (crate::music::CROSSFADE * 1000 / SOUND_RATE as usize) as i64;
    let target_ms = approx_ms + 15_000;
    let mut hits = Vec::new();
    let mut offset_ms = 0i64;
    let mut pass = 0usize;
    let max_frames = SOUND_RATE * 900; // 15 min cap per song

    while offset_ms < target_ms {
        let before = offset_ms;
        for entry in &entries {
            if offset_ms >= target_ms {
                break;
            }
            let from_ms = if pass == 0 { entry.from_ms.max(0) } else { 0 };
            let from_frames = sound_frames(from_ms * TICKS_PER_MS);
            let (s_pcm, trimmed_start_ms) = unsafe { song_with_trim(&entry.path, from_frames, max_frames, &|| false) }.context("the music can't be played")?;
            let dur_ms = (s_pcm.len() / SOUND_BLOCK) as i64 * 1000 / SOUND_RATE;
            if dur_ms <= 0 {
                continue;
            }
            if !entry.hits_ms.is_empty() {
                for &h in &entry.hits_ms {
                    let adj = h - from_ms - trimmed_start_ms;
                    if adj >= 0 && adj < dur_ms {
                        hits.push(offset_ms + adj);
                    }
                }
            } else {
                for h in crate::music::detect_hits(&s_pcm, 2_500) {
                    hits.push(offset_ms + h);
                }
            }
            let advance = if entries.len() > 1 {
                (dur_ms - crossfade_ms).max(1)
            } else {
                let seam_ms = if crate::music::is_ogg(&entry.path) { 1 } else { 10 };
                (dur_ms - seam_ms).max(1)
            };
            offset_ms += advance;
        }
        if offset_ms == before {
            break;
        }
        pass += 1;
    }
    hits.sort_unstable();
    hits.dedup();
    Ok(hits)
}

/// The music for a video of `total` ticks made of these stretches, as loud as
/// it has to be next to the game's own sound.
unsafe fn mix(track: &Track, shots: &[Shot], stretches: &[Stretch], total: i64, cancel: &dyn Fn() -> bool) -> Result<Mix> {
    unsafe {
        let frames = sound_frames(total);
        let need_bytes = frames as usize * SOUND_BLOCK;
        let max_song_frames = SOUND_RATE * 900;
        let mut pcm = Vec::new();
        let mut natural_end = false;
        if track.extra.is_empty() {
            let from = sound_frames(track.from_ms.max(0) * TICKS_PER_MS);
            let seam = if crate::music::is_ogg(&track.path) { crate::music::SEAM_LOOP } else { crate::music::SEAM };
            let want_end = track.match_end && !crate::music::is_ogg(&track.path);
            let ask = if want_end { max_song_frames.max(frames + SOUND_RATE * 5) } else { frames + SOUND_RATE * 5 };
            pcm = song(&track.path, from, ask, cancel).context("the music can't be played")?;
            if want_end && pcm.len() > need_bytes {
                natural_end = crate::music::fit_ending(&mut pcm, frames as usize);
            }
            if !natural_end {
                if pcm.len() < need_bytes {
                    let again = song(&track.path, 0, ask, cancel)?;
                    if want_end && !again.is_empty() {
                        while pcm.len() < need_bytes {
                            crate::music::join_songs(&mut pcm, &again, seam);
                        }
                        natural_end = crate::music::fit_ending(&mut pcm, frames as usize);
                    } else {
                        crate::music::lengthen(&mut pcm, &again, frames as usize, seam);
                    }
                }
                crate::music::lengthen(&mut pcm, &[], frames as usize, seam);
            }
        } else {
            let entries = track.entries();
            let mut pass = 0usize;
            while pcm.len() < need_bytes {
                let before = pcm.len();
                for entry in &entries {
                    if pcm.len() >= need_bytes {
                        break;
                    }
                    let from = if pass == 0 { sound_frames(entry.from_ms.max(0) * TICKS_PER_MS) } else { 0 };
                    let remaining_frames = ((need_bytes - pcm.len()) / SOUND_BLOCK) as i64;
                    let want_end = track.match_end && !crate::music::is_ogg(&entry.path);
                    let ask = if want_end { max_song_frames.max(remaining_frames + SOUND_RATE * 5) } else { remaining_frames + SOUND_RATE * 5 };
                    let mut s_pcm = song(&entry.path, from, ask, cancel).context("the music can't be played")?;
                    if s_pcm.is_empty() {
                        continue;
                    }
                    let overlap = if pcm.is_empty() { 0 } else { crate::music::CROSSFADE };
                    let rem_target = (frames as usize).saturating_sub(pcm.len() / SOUND_BLOCK) + overlap;
                    if want_end && s_pcm.len() > rem_target * SOUND_BLOCK {
                        if crate::music::fit_ending(&mut s_pcm, rem_target) {
                            natural_end = true;
                        }
                    }
                    crate::music::level_to(&mut s_pcm, -14.0);
                    crate::music::join_songs(&mut pcm, &s_pcm, crate::music::CROSSFADE);
                }
                if pcm.len() == before {
                    break;
                }
                pass += 1;
            }
            pcm.truncate(need_bytes);
        }
        if pcm.is_empty() {
            bail!("there's nothing to hear in the music");
        }
        let (mut game, mut music) = (Loudness::default(), Loudness::default());
        music.put(&pcm);
        for ((p, _), s) in shots.iter().zip(stretches) {
            let mut sound = Sound::open(&p.path, s.from)?;
            let mut left = sound_frames(s.to - s.from);
            while left > 0 && sound.r.is_some() {
                if cancel() {
                    bail!(CANCELLED);
                }
                let n = left.min(SOUND_RATE);
                game.put(&sound.take(n)?);
                left -= n;
            }
        }
        let (game, music) = (game.get(), music.get());
        let gains = crate::music::gains(track.balance, game, music);
        log::info!("music: game {game:?} LUFS, song {music:?} LUFS, played at {gains:?}, natural_end {natural_end}");
        Ok(Mix::with_ending(pcm, frames as usize, gains, natural_end))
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
    music: Option<Mix>,
    /// Start frame and length of the end fade-out at `SOUND_RATE`.
    fade_out: Option<(i64, i64)>,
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
    unsafe fn create(path: &Path, card: &Card, scene: &Scene, rate: (u32, u32), sound: bool, music: Option<Mix>, fade_out: Option<(i64, i64)>, squeeze: Option<&Squeeze>) -> Result<Self> {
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
            out.SetUINT32(&MF_MT_AVG_BITRATE, squeeze.map_or_else(|| scene.bitrate(fps), |s| s.video))?;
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
            if card.manager.is_none() {
                let ex = w.cast::<IMFSinkWriterEx>()?;
                keep_times(|i, t| ex.GetTransformForStream(video, i, None, t));
            }
            let sound = if sound {
                let aac = MFCreateMediaType()?;
                aac.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                aac.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                aac.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                aac.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SOUND_RATE as u32)?;
                aac.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, squeeze.map_or(24_000, |s| s.sound / 8))?;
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
            Ok(Self { w, video, sound, frames, music, fade_out, sound_at: 0 })
        }
    }

    /// Holds back until the encoder has caught up. It goes by what is waiting:
    /// frames a step on the way leaves out are never counted as processed.
    unsafe fn wait(&self, scene: &Scene) -> Result<()> {
        unsafe {
            let most = QUEUE * scene.width as u64 * scene.height as u64 * 4;
            let started = Instant::now();
            loop {
                let mut s = MF_SINK_WRITER_STATISTICS { cb: std::mem::size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
                self.w.GetStatistics(self.video, &mut s)?;
                if s.dwByteCountQueued as u64 <= most {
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
            self.wait(scene)?;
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

    /// Writes sound up to the time `t`. With a clip coming in, its sound is
    /// mixed in from the time it `start`s, over `len`.
    unsafe fn sound_to(&mut self, sound: &mut Sound, mut into: Option<(&mut Sound, i64, i64)>, t: i64) -> Result<()> {
        unsafe {
            let Some(stream) = self.sound else { return Ok(()) };
            let to = sound_frames(t);
            while self.sound_at < to {
                let (mut n, mut pcm) = (to - self.sound_at, None);
                if let Some((next, start, len)) = &mut into {
                    let (start, len) = (sound_frames(*start), sound_frames(*len));
                    if self.sound_at < start {
                        n = n.min(start - self.sound_at);
                    } else {
                        let mut mixed = sound.take(n)?;
                        crossfade(&mut mixed, &next.take(n)?, self.sound_at - start, len);
                        pcm = Some(mixed);
                    }
                }
                let mut pcm = match pcm {
                    Some(p) => p,
                    None => sound.take(n)?,
                };
                if let Some((start, len)) = self.fade_out {
                    fade_sound(&mut pcm, self.sound_at, start, len);
                }
                if let Some(m) = &self.music {
                    m.under(&mut pcm, self.sound_at as usize);
                }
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
                self.w.WriteSample(stream, &s).context("write the sound")?;
            }
            Ok(())
        }
    }
}

/// Smooth cosine fade-out for 16-bit stereo PCM starting at frame `start`.
fn fade_sound(pcm: &mut [u8], at: i64, start: i64, len: i64) {
    for (n, f) in pcm.chunks_exact_mut(SOUND_BLOCK).enumerate() {
        let frame = at + n as i64;
        if frame < start {
            continue;
        }
        let p = ((frame - start) as f32 / len.max(1) as f32).clamp(0.0, 1.0);
        let gain = (p * std::f32::consts::FRAC_PI_2).cos();
        for s in f.chunks_exact_mut(2) {
            let v = (i16::from_le_bytes([s[0], s[1]]) as f32 * gain).round() as i16;
            s.copy_from_slice(&v.to_le_bytes());
        }
    }
}

/// Leaves out frames, evenly, to stay under so many per second.
struct Pace {
    /// One in this many stays.
    one_in: u32,
    /// The time between those.
    every: i64,
    next: i64,
}

impl Pace {
    fn new(rate: (u32, u32), most: u32) -> Self {
        // Recordings are a little off a round number of frames.
        let one_in = (rate.0 as f64 / rate.1 as f64 / most as f64 - 0.05).ceil().max(1.0) as u32;
        Self { one_in, every: SECOND * rate.1 as i64 * one_in as i64 / rate.0 as i64, next: 0 }
    }

    /// Does the frame at `t` stay?
    fn take(&mut self, t: i64, dur: i64) -> bool {
        if self.one_in == 1 {
            return true;
        }
        if t + dur / 2 < self.next {
            return false;
        }
        // After a pause, or when it has drifted, it goes on from this frame.
        self.next = if (t - self.next).abs() > self.every / 2 { t } else { self.next } + self.every;
        true
    }
}

/// Footage with fewer frames a second than this looks jerky in slow motion, so
/// one frame fades into the next.
const SMOOTH_FPS: u32 = 50;

/// A shot being played, from `start` in the video.
struct Playing<'a> {
    scene: &'a Scene,
    video: Picture,
    sound: Sound,
    stretch: Stretch,
    accent: Accent,
    start: i64,
    /// Read, but not shown yet.
    waiting: Option<(i64, i64, IMFSample)>,
}

impl<'a> Playing<'a> {
    unsafe fn open((part, scene): &Shot<'a>, stretch: Stretch, accent: Accent, start: i64, card: &Card) -> Result<Self> {
        unsafe {
            let video = Picture::open(&part.path, card)?;
            if stretch.from > 0 {
                seek(&video.r, stretch.from)?;
            }
            Ok(Self { scene, video, sound: Sound::paced(&part.path, stretch.from, accent.clone())?, stretch, accent, start, waiting: None })
        }
    }

    fn end(&self) -> i64 {
        self.start + self.accent.length(self.stretch.from, self.stretch.to)
    }

    /// The time in the footage that shows at `t` in the video.
    fn footage_at(&self, t: i64) -> i64 {
        self.accent.after(self.stretch.from, t - self.start)
    }

    /// The frame after the one `next` gave, which will give it again.
    unsafe fn peek(&mut self) -> Result<Option<IMFSample>> {
        self.waiting = unsafe { self.next()? };
        Ok(self.waiting.as_ref().map(|(.., s)| s.clone()))
    }

    /// The next frame, with its time in the video and its length.
    unsafe fn next(&mut self) -> Result<Option<(i64, i64, IMFSample)>> {
        unsafe {
            if let Some(f) = self.waiting.take() {
                return Ok(Some(f));
            }
            while let Some((ts, dur, s)) = self.video.next()? {
                match self.stretch.place(ts, dur) {
                    Frame::Before => {}
                    Frame::After => return Ok(None),
                    Frame::At(t) => {
                        let long = if self.accent.has_slow() { self.accent.length(ts, ts + dur) } else { dur };
                        return Ok(Some((self.start + self.accent.length(self.stretch.from, self.stretch.from + t), long, s)));
                    }
                }
            }
            Ok(None)
        }
    }

    /// The frame to show at the time `t`, if it isn't the one shown already.
    unsafe fn frame_at(&mut self, t: i64) -> Result<Option<IMFSample>> {
        unsafe {
            let mut found = None;
            while let Some((at, dur, s)) = self.next()? {
                if at > t {
                    self.waiting = Some((at, dur, s));
                    break;
                }
                found = Some(s);
            }
            Ok(found)
        }
    }
}

/// How many of the last layers stay as they are from one scene to the other: a
/// title or a banner in front of the footage. Transitions leave those alone.
fn steady_layers(a: &Scene, b: &Scene, pictures: &[Image]) -> usize {
    let same = |x: &Layer, y: &Layer| match (x, y) {
        (Layer::Picture { index: i, place: p, opacity: o }, Layer::Picture { index: j, place: q, opacity: r }) => {
            let (m, n) = (&pictures[*i], &pictures[*j]);
            (p, o) == (q, r) && (i == j || (m.width, m.height) == (n.width, n.height) && m.bgra == n.bgra)
        }
        _ => false,
    };
    a.layers.iter().rev().zip(b.layers.iter().rev()).take_while(|(x, y)| same(x, y)).count()
}

/// The part of the video a transition moves: where the footage is, and what
/// isn't the same behind or in front of it. The empty places left for a title
/// or a banner would show up as bars in the middle of the picture.
fn moving_area(a: &Scene, b: &Scene, steady: usize) -> Rect {
    let place = |l: &Layer| match l {
        Layer::Video { place, .. } | Layer::Picture { place, .. } => *place,
    };
    let (mut x0, mut y0, mut x1, mut y1) = (1.0f32, 1.0f32, 0.0f32, 0.0f32);
    for s in [a, b] {
        let shown = &s.layers[..s.layers.len() - steady];
        for l in shown.iter().skip_while(|l| matches!(l, Layer::Picture { .. })) {
            let p = place(l);
            (x0, y0) = (x0.min(p.x.max(0.0)), y0.min(p.y.max(0.0)));
            (x1, y1) = (x1.max((p.x + p.w).min(1.0)), y1.max((p.y + p.h).min(1.0)));
        }
    }
    if x1 - x0 > 0.05 && y1 - y0 > 0.05 { Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 } } else { Rect::FULL }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn make(hardware: bool, shots: &[Shot], joins: &[usize], accents: &[Accent], captions: &[Vec<Caption>], pictures: &[Image], music: Option<&Track>, squeeze: Option<&Squeeze>, fade_out_ms: i64, tmp: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    make_with_style(hardware, shots, joins, accents, captions, pictures, music, squeeze, fade_out_ms, crate::accent::Style::Montage, tmp, progress, cancel)
}

#[allow(clippy::too_many_arguments)]
fn make_with_style(hardware: bool, shots: &[Shot], joins: &[usize], accents: &[Accent], captions: &[Vec<Caption>], pictures: &[Image], music: Option<&Track>, squeeze: Option<&Squeeze>, fade_out_ms: i64, style: crate::accent::Style, tmp: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    let mut ends = Vec::new();
    let mut stretches = Vec::new();
    for (p, _) in shots {
        let file = crate::store::mp4_duration_ms(&p.path);
        let to = p.to_ms.or(file).with_context(|| format!("no video in {}", p.path.display()))?;
        stretches.push(Stretch { from: p.from_ms.max(0) * TICKS_PER_MS, to: to * TICKS_PER_MS });
        ends.push(file.unwrap_or(to) * TICKS_PER_MS);
    }
    let joins = crate::transition::plan_with(&mut stretches, &ends, joins, TICKS_PER_MS, style);
    let accent = |i: usize| accents.get(i).cloned().unwrap_or_default();
    let said = |i: usize| captions.get(i).map_or(&[][..], |c| c);
    let total = (stretches.iter().enumerate().map(|(i, s)| accent(i).length(s.from, s.to)).sum::<i64>() - joins.iter().flatten().map(|j| j.len).sum::<i64>()).max(1);
    let fade_ticks = (fade_out_ms.max(0) * TICKS_PER_MS).min(total / 2);
    let fade_out = (fade_ticks > 0).then(|| (sound_frames(total - fade_ticks), sound_frames(fade_ticks).max(1)));
    unsafe {
        let mut card = Card::new(hardware, shots[0].1, pictures)?;
        let mut mixed = music.map(|m| mix(m, shots, &stretches, total, cancel)).transpose()?;
        let mut has_sound = mixed.is_some();
        for (p, _) in shots {
            has_sound |= Sound::reader(&p.path)?.is_some();
        }
        let mut out: Option<Output> = None;
        let mut drawn = 0u64;
        let mut pace: Option<Pace> = None;
        let mut steady = Steady::new(SECOND / 60);
        let mut coming: Option<Playing> = None;
        let mut offset = 0i64;
        for (i, shot) in shots.iter().enumerate() {
            if joins[i].is_some() {
                steady.reset();
            }
            let mut now = match coming.take() {
                Some(p) => p,
                None => Playing::open(shot, stretches[i], accent(i), offset, &card)?,
            };
            let out = match &mut out {
                Some(o) => o,
                None => {
                    let mut rate = now.video.rate;
                    if let Some(s) = squeeze {
                        let p = Pace::new(rate, s.fps);
                        rate.1 *= p.one_in;
                        pace = Some(p);
                    }
                    steady = Steady::new(SECOND * rate.1 as i64 / rate.0 as i64);
                    out.insert(Output::create(tmp, &card, now.scene, rate, has_sound, mixed.take(), fade_out, squeeze)?)
                }
            };
            let end = now.end();
            offset = end;
            // The transition into the next shot: how, when, and what's in front of it.
            let join = joins.get(i + 1).copied().flatten().map(|j| (j, end - j.len, steady_layers(now.scene, shots[i + 1].1, pictures)));
            let area = join.map_or(Rect::FULL, |(_, _, steady)| moving_area(now.scene, shots[i + 1].1, steady));
            // Has the next shot shown anything yet?
            let mut arrived = false;
            while let Some((t, dur, s)) = now.next()? {
                if cancel() {
                    bail!(CANCELLED);
                }
                let mut dur = dur;
                if let Some(p) = &mut pace {
                    if !p.take(t, dur) {
                        continue;
                    }
                    dur = dur.max(p.every).min((end - t).max(1));
                }
                // The clip opens with a picture, whatever the footage does.
                let t = if drawn == 0 { 0 } else { t };
                // In slow motion a frame lasts for several. It's drawn again for
                // each, so that zooms and transitions stay smooth.
                let slow = now.accent.slows(now.footage_at(t + dur / 2));
                let times = steady.draw(t, dur, slow);
                let rough = now.video.rate.0 < SMOOTH_FPS * now.video.rate.1;
                let after = if slow && rough { now.peek()? } else { None };
                if let Some(s) = &after {
                    card.load(1, s, &now.video.size)?;
                }
                let whole = (t, dur);
                for (t, dur) in times {
                    // A transition loads frames of the next clip in between.
                    card.load(0, &s, &now.video.size)?;
                    card.mixed = if after.is_some() { ((t - whole.0) as f32 / whole.1 as f32).clamp(0.0, 1.0) } else { 0.0 };
                    let ft = now.footage_at(t + dur / 2);
                    let imp = now.accent.impact_at(ft);
                    card.closer = now.accent.closer(ft) * imp.punch_zoom;
                    card.impact = [imp.shake_x, imp.shake_y, imp.split, imp.flash];
                    let ahead = (t + SOUND_AHEAD).min(end);
                    if let Some((_, start, _)) = join.filter(|(_, start, _)| coming.is_none() && ahead.max(t + dur) >= *start) {
                        coming = Some(Playing::open(&shots[i + 1], stretches[i + 1], accent(i + 1), start, &card)?);
                    }
                    // Whose caption shows, and when in its footage.
                    let mut says = (said(i), ft);
                    match (&join, &mut coming) {
                        (Some((j, start, steady)), Some(next)) if t >= *start => {
                            card.draw_side(0, now.scene, *steady)?;
                            if let Some(s) = next.frame_at(t + dur / 2)? {
                                card.load(0, &s, &next.video.size)?;
                                card.mixed = 0.0;
                                let nft = next.footage_at(t + dur / 2);
                                let nimp = next.accent.impact_at(nft);
                                card.closer = next.accent.closer(nft) * nimp.punch_zoom;
                                card.impact = [nimp.shake_x, nimp.shake_y, nimp.split, nimp.flash];
                                card.draw_side(1, next.scene, *steady)?;
                                arrived = true;
                            }
                            if arrived {
                                let p = (t + dur / 2 - start) as f32 / j.len as f32;
                                card.draw_join(j, p, &area, next.scene, *steady);
                                if p >= 0.5 {
                                    says = (said(i + 1), next.footage_at(t + dur / 2));
                                }
                            } else {
                                card.draw_join(j, 0.0, &area, now.scene, *steady);
                            }
                        }
                        _ => card.draw(now.scene),
                    }
                    card.say(says.0, says.1);
                    if fade_ticks > 0 {
                        let mid = t + dur / 2;
                        let fade_start = total - fade_ticks;
                        if mid > fade_start {
                            let p = ((mid - fade_start) as f64 / fade_ticks as f64).clamp(0.0, 1.0);
                            card.fade((p * p * (3.0 - 2.0 * p)) as f32);
                        }
                    }
                    // A pause at the end of a clip can last longer than the clip.
                    let dur = if card.manager.is_none() { dur.min(end - t) } else { dur };
                    out.picture(&card, now.scene, t, dur)?;
                    drawn += 1;
                    out.sound_to(&mut now.sound, coming.as_mut().zip(join).map(|(n, (j, start, _))| (&mut n.sound, start, j.len)), ahead)?;
                    progress((t as f64 / total as f64).min(0.99) as f32);
                }
            }
            if let Some((_, start, _)) = join.filter(|_| coming.is_none()) {
                coming = Some(Playing::open(&shots[i + 1], stretches[i + 1], accent(i + 1), start, &card)?);
            }
            out.sound_to(&mut now.sound, coming.as_mut().zip(join).map(|(n, (j, start, _))| (&mut n.sound, start, j.len)), end)?;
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
        make(false, &shots, &[], &[], &[], pictures, None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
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
    fn a_pause_in_the_recording_costs_no_frames() {
        // 60 frames a second with a missing frame and a longer pause.
        let uneven = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests-media/uneven.mp4");
        let out = soft("uneven", &[Part { path: uneven, from_ms: 0, to_ms: None }], &Scene::plain(320, 180), &[]);
        let h = crate::health::check_file(&out);
        assert_eq!((h.error.clone(), h.video_frames, h.duplicates, h.gaps), (None, 120, 0, 2), "{h:?}");
        assert!((h.max_gap_ms - 116.7).abs() < 5.0, "{h:?}");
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
    fn captions_stay_with_what_is_said() {
        crate::health::mf_start().unwrap();
        let block = |bgra: [u8; 4]| Image { width: 2, height: 2, bgra: bgra.repeat(4) };
        let place = Rect { x: 0.25, y: 0.7, w: 0.5, h: 0.2 };
        let line = |from: i64, to: i64, index| Caption { from: from * TICKS_PER_MS, to: to * TICKS_PER_MS, index, place };
        // The second clip starts at 1 s, and its line at 2.5 s, a second and a
        // half in.
        let captions = [vec![line(500, 1_000, 0), line(3_000, 3_500, 1)], vec![line(0, 900, 1), line(2_500, 2_900, 1)]];
        let scene = Scene::plain(640, 360);
        let shots = [(part(1, 0, Some(4_000)), &scene), (part(2, 1_000, Some(4_000)), &scene)];
        let shown = |path: &Path, ms: i64| {
            let f = frame(path, ms);
            let o = ((f.height * 4 / 5 * f.width + f.width / 2) * 4) as usize;
            match f.bgra[o..o + 3] {
                [b, g, r] if r > 200 && g < 60 && b < 60 => 'r',
                [b, g, r] if g > 200 && b < 60 && r < 60 => 'g',
                _ => '-',
            }
        };
        let out = temp("captions");
        let pictures = [block([0, 0, 255, 255]), block([0, 255, 0, 255])];
        make(false, &shots, &[], &[], &captions, &pictures, None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        let seen: String = [200, 700, 1_200, 3_200, 3_700, 4_100, 5_300, 5_700, 6_000].iter().map(|t| shown(&out, *t)).collect();
        assert_eq!(seen, "-r-g---g-");
        // Slower around 2.8 s: what's said after it comes later, by as much.
        let slow = Accent::one(2_800 * TICKS_PER_MS, true, false);
        make(false, &shots[..1], &[], &[slow.clone()], &captions, &pictures, None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        let when = |ms: i64| slow.length(0, ms * TICKS_PER_MS) / TICKS_PER_MS;
        assert!(when(3_000) > 4_000);
        let seen: String = [700, 3_200, when(3_000) - 100, when(3_000) + 100, when(3_500) - 100, when(3_500) + 100].iter().map(|t| shown(&out, *t)).collect();
        assert_eq!(seen, "r--gg-");
        let _ = std::fs::remove_file(&out);
        assert!(render(&shots[..1], &[], &[], &[vec![line(0, 1, 2)]], &pictures, None, 0, &out, &mut |_| {}, &|| false).is_err(), "no such picture");
    }

    #[test]
    fn each_part_is_drawn_its_own_way() {
        crate::health::mf_start().unwrap();
        let red = Image { width: 2, height: 2, bgra: [0, 0, 255, 255].repeat(4) };
        let (plain, mut covered) = (Scene::plain(1280, 720), Scene::plain(1280, 720));
        covered.layers.push(Layer::Picture { index: 0, place: Rect::FULL, opacity: 1.0 });
        let out = temp("ways");
        make(false, &[(part(1, 0, Some(500)), &plain), (part(1, 0, Some(500)), &covered)], &[], &[], &[], &[red], None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        // Inside the fourth bar: blue in the footage, red under the picture.
        let px = |ms| {
            let f = frame(&out, ms);
            let o = ((f.height * 3 / 4 * f.width + f.width * 9 / 16) * 4) as usize;
            [f.bgra[o + 2], f.bgra[o + 1], f.bgra[o]]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 20);
        assert!(near(px(100), [0, 0, 255]), "{:?}", px(100));
        assert!(near(px(700), [255, 0, 0]), "{:?}", px(700));
        let sizes = render(&[(part(1, 0, None), &plain), (part(1, 0, None), &Scene::plain(320, 180))], &[], &[], &[], &[], None, 0, &out, &mut |_| {}, &|| false);
        assert!(sizes.is_err());
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn a_stopped_or_failed_render_leaves_nothing() {
        let out = temp("stopped");
        let e = render(&[(part(1, 0, None), &Scene::plain(320, 180))], &[], &[], &[], &[], None, 0, &out, &mut |_| {}, &|| true).unwrap_err();
        assert_eq!(e.to_string(), CANCELLED);
        assert!(render(&[(part(1, 60_000, Some(61_000)), &Scene::plain(320, 180))], &[], &[], &[], &[], None, 0, &out, &mut |_| {}, &|| false).is_err());
        assert!(!out.exists() && !out.with_extension("mp4.part").exists());
    }

    /// Whichever way this PC can do it: the graphics card, or software.
    #[test]
    fn renders_with_what_the_pc_has() {
        let out = temp("any");
        let mut last = 0.0;
        render(&[(part(1, 500, Some(2_500)), &Scene::plain(1280, 720))], &[], &[], &[], &[], None, 0, &out, &mut |p| last = p, &|| false).unwrap();
        assert_eq!(last, 1.0);
        let h = crate::health::check_file(&out);
        assert!(h.ok(), "{h:?}");
        assert_eq!((h.width, h.height, h.video_frames), (1280, 720, 60), "{h:?}");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn frames_are_left_out_evenly() {
        let kept = |rate: (u32, u32), most: u32| {
            let mut p = Pace::new(rate, most);
            let one = SECOND * rate.1 as i64 / rate.0 as i64;
            // Times are a little uneven, as in a recording.
            let ts: Vec<i64> = (0..120i64).filter(|i| p.take(i * one + i % 3 * 10_000, one)).collect();
            (p.one_in, ts.windows(2).all(|w| w[1] - w[0] == p.one_in as i64), ts.len())
        };
        assert_eq!(kept((60, 1), 30), (2, true, 60));
        assert_eq!(kept((61, 1), 30), (2, true, 60));
        assert_eq!(kept((60, 1), 60), (1, true, 120));
        assert_eq!(kept((30, 1), 30), (1, true, 120));
        assert_eq!(kept((50, 1), 30), (2, true, 60));
        assert_eq!(kept((120, 1), 30), (4, true, 30));
    }

    #[test]
    fn a_small_video_keeps_to_its_size() {
        // 60 frames a second in, half of them out; the sound runs to the end.
        let from = |n: &str| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests-media").join(n);
        let (out, scene) = (temp("small"), Scene::plain(320, 180));
        let squeeze = Squeeze { video: 300_000, sound: 128_000, fps: 30 };
        render_small(&[(Part { path: from("uneven.mp4"), from_ms: 0, to_ms: None }, &scene)], &squeeze, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.error.is_none() && (55..=65).contains(&h.video_frames), "{h:?}");
        render_small(&[(part(1, 0, None), &scene)], &squeeze, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.ok() && (h.audio_s.unwrap() - 6.0).abs() < 0.1, "{h:?}");
        let bytes = out.metadata().unwrap().len();
        assert!(bytes < 6 * 428_000 / 8 * 13 / 10, "{bytes} bytes");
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

    #[test]
    fn transitions_keep_the_length_and_end_on_the_next_clip() {
        crate::health::mf_start().unwrap();
        let scene = Scene::plain(320, 180);
        let out = temp("joined");
        // The files go on past the cut, so nothing gets shorter.
        let shots = [(part(1, 1_000, Some(3_000)), &scene), (part(2, 2_000, Some(4_000)), &scene), (part(1, 2_000, Some(4_000)), &scene)];
        make(false, &shots, &[1, 2], &[], &[], &[], None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.ok(), "{h:?}");
        assert!(h.video_frames.abs_diff(180) <= 2, "{h:?}");
        assert!((h.audio_s.unwrap() - 6.0).abs() < 0.06, "{h:?}");
        // Outside the transitions each clip is where it would be without them.
        for (ms, file, at) in [(1_500, 1, 2_500), (2_500, 2, 2_500), (3_500, 2, 3_500), (4_500, 1, 2_500), (5_900, 1, 3_900)] {
            let d = difference(&frame(&out, ms), (0, 0), &frame(&media(file), at), (0, 0), (320, 180));
            assert!(d < 6.0, "at {ms} ms the picture is {d:.1} off");
        }
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn transitions_leave_the_title_alone() {
        crate::health::mf_start().unwrap();
        let red = || Image { width: 2, height: 2, bgra: [0, 0, 255, 255].repeat(4) };
        let title = |index| Layer::Picture { index, place: Rect { x: 0.0, y: 0.0, w: 1.0, h: 0.2 }, opacity: 1.0 };
        let (mut a, mut b) = (Scene::plain(320, 180), Scene::plain(320, 180));
        a.layers.push(title(0));
        b.layers.push(title(1));
        assert_eq!(steady_layers(&a, &b, &[red(), red()]), 1);
        let out = temp("title");
        make(false, &[(part(1, 0, Some(1_500)), &a), (part(2, 0, Some(1_500)), &b)], &[1], &[], &[], &[red(), red()], None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        for ms in [1_300, 1_400, 1_500, 1_600] {
            let f = frame(&out, ms);
            let o = ((f.height / 10 * f.width + f.width / 2) * 4) as usize;
            assert!(f.bgra[o + 2] > 235 && f.bgra[o] < 20, "at {ms} ms: {:?}", &f.bgra[o..o + 3]);
        }
        let _ = std::fs::remove_file(&out);
    }

    /// A title and a banner leave empty places in the layout. No look may drag
    /// those over the footage.
    #[test]
    fn transitions_stay_inside_the_footage() {
        let white = || Image { width: 2, height: 2, bgra: [255; 4].repeat(4) };
        let bar = |y| Layer::Picture { index: 0, place: Rect { x: 0.0, y, w: 1.0, h: 0.2 }, opacity: 1.0 };
        let mid = Rect { x: 0.0, y: 0.2, w: 1.0, h: 0.6 };
        // The footage is all red here, the background green.
        let red = Image { width: 2, height: 2, bgra: [0, 0, 255, 255].repeat(4) };
        let scene = Scene {
            width: 180,
            height: 320,
            background: [0, 255, 0],
            layers: vec![Layer::Video { crop: Rect::FULL, place: mid }, Layer::Picture { index: 1, place: mid, opacity: 1.0 }, bar(0.0), bar(0.8)],
        };
        let area = moving_area(&scene, &scene, 2);
        assert!(area.x == 0.0 && area.w == 1.0 && (area.y - 0.2).abs() < 1e-4 && (area.h - 0.6).abs() < 1e-4, "{area:?}");
        unsafe {
            let mut card = Card::new(false, &scene, &[white(), red]).unwrap();
            let mut d = texture_desc(180, 320, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_FLAG(0));
            d.Usage = D3D11_USAGE_STAGING;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut copy = None;
            card.device.CreateTexture2D(&d, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            card.draw_side(0, &scene, 2).unwrap();
            card.draw_side(1, &scene, 2).unwrap();
            use crate::transition::Kind::*;
            for kind in [Whip, Swipe, Zoom, Spin, Flash, Glitch] {
                for way in [1.0, -1.0] {
                    for p in [0.0, 0.2, 0.35, 0.5, 0.65, 0.8, 1.0] {
                        card.draw_join(&Join { kind, len: 1, way }, p, &area, &scene, 2);
                        card.ctx.CopyResource(&copy, &card.target);
                        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                        card.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
                        let at = |x: usize, y: usize| std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize + x * 4), 4);
                        for y in 0..320 {
                            for x in [0, 1, 45, 90, 135, 179] {
                                let (b, g, r) = (at(x, y)[0], at(x, y)[1], at(x, y)[2]);
                                let good = if (66..254).contains(&y) { r > 250 && g.abs_diff(b) < 6 } else if !(62..258).contains(&y) { r == 255 && g == 255 && b == 255 } else { true };
                                assert!(good, "{kind:?} {way} at {p}: {:?} at {x},{y}", (r, g, b));
                            }
                        }
                        card.ctx.Unmap(&copy, 0);
                    }
                }
            }
        }
    }

    #[test]
    fn slow_motion_holds_the_big_moment() {
        crate::health::mf_start().unwrap();
        let scene = Scene::plain(320, 180);
        let out = temp("slow");
        // 2.175 s longer, also with a transition into a clip that has none.
        let shots = [(part(1, 0, Some(4_000)), &scene), (part(2, 1_000, Some(3_000)), &scene)];
        let accent = Accent::one(2_000 * TICKS_PER_MS, true, false);
        make(false, &shots, &[1], &[accent.clone()], &[], &[], None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.error.is_none() && h.gaps <= 2, "{h:?}");
        assert!(h.video_frames.abs_diff(245) <= 4, "{h:?}");
        assert!((h.audio_s.unwrap() - 8.175).abs() < 0.06, "{h:?}");
        // Before, in the middle of it, after, and in the next clip.
        let mid = accent.length(0, 1_800 * TICKS_PER_MS) / TICKS_PER_MS;
        for (ms, file, at) in [(500, 1, 500), (mid, 1, 1_800), (3_000 + 2_175, 1, 3_000), (5_000 + 2_175, 2, 2_000)] {
            let d = difference(&frame(&out, ms), (0, 0), &frame(&media(file), at), (0, 0), (320, 180));
            assert!(d < 6.0, "at {ms} ms the picture is {d:.1} off");
        }
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn the_zoom_gets_closer_and_goes_back() {
        crate::health::mf_start().unwrap();
        let scene = Scene::plain(320, 180);
        let out = temp("near");
        let accent = Accent::one(2_000 * TICKS_PER_MS, false, true);
        make(false, &[(part(1, 0, Some(4_000)), &scene)], &[], &[accent], &[], &[], None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.ok() && h.video_frames == 120, "{h:?}");
        let off = |ms| difference(&frame(&out, ms), (0, 0), &frame(&media(1), ms), (0, 0), (320, 180));
        assert!(off(500) < 6.0 && off(3_500) < 6.0, "{} {}", off(500), off(3_500));
        assert!(off(2_000) > 8.0, "{}", off(2_000));
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn multi_hit_mixes_zoom_and_slow() {
        crate::health::mf_start().unwrap();
        let scene = Scene::plain(320, 180);
        let out = temp("multi-hit");
        let accent = Accent {
            hits: vec![
                crate::accent::Hit { at: 1_500 * TICKS_PER_MS, slow: false, zoom: true, stay: false, impact: 0 },
                crate::accent::Hit { at: 3_500 * TICKS_PER_MS, slow: true, zoom: false, stay: false, impact: 0 },
            ],
        };
        let want_ms = accent.length(0, 5_000 * TICKS_PER_MS) / TICKS_PER_MS;
        make(false, &[(part(1, 0, Some(5_000)), &scene)], &[], &[accent], &[], &[], None, None, 0, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.error.is_none() && h.gaps <= 2, "{h:?}");
        assert!((h.audio_s.unwrap() * 1000.0 - want_ms as f64).abs() < 80.0, "{h:?} want {want_ms}");
        assert!(h.video_frames.abs_diff((want_ms * 30 / 1000) as usize) <= 5, "{h:?}");
        let off = |ms| difference(&frame(&out, ms), (0, 0), &frame(&media(1), ms), (0, 0), (320, 180));
        assert!(off(1_500) > 8.0, "zoom should move the frame: {}", off(1_500));
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn finale_stays_slow_and_fades_to_black() {
        crate::health::mf_start().unwrap();
        let scene = Scene::plain(320, 180);
        let out = temp("finale");
        let accent = Accent {
            hits: vec![crate::accent::Hit { at: 2_500 * TICKS_PER_MS, slow: true, zoom: true, stay: true, impact: 0 }],
        };
        let total_ms = accent.length(0, 3_400 * TICKS_PER_MS) / TICKS_PER_MS;
        make(false, &[(part(1, 0, Some(3_400)), &scene)], &[], &[accent], &[], &[], None, None, 1_000, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.error.is_none() && h.gaps <= 2, "{h:?}");
        // Early frame matches original footage.
        assert!(difference(&frame(&out, 300), (0, 0), &frame(&media(1), 300), (0, 0), (320, 180)) < 6.0);
        // Final frame near the end is dark/black.
        let end_frame = frame(&out, (total_ms - 80).max(0));
        let mean = end_frame.bgra.chunks_exact(4).map(|p| (p[0] as f64 + p[1] as f64 + p[2] as f64) / 3.0).sum::<f64>() / (end_frame.width * end_frame.height) as f64;
        assert!(mean < 10.0, "expected fade to black, got mean {mean:.2}");
        // Final 100 ms of audio is near silent.
        let tail = unsafe { Sound::open(&out, (total_ms - 100).max(0) * TICKS_PER_MS).unwrap().take(4_800).unwrap() };
        let peak = tail.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap_or(0);
        assert!(peak < 1_000, "expected faded audio tail, got peak {peak}");
        let _ = std::fs::remove_file(&out);
    }

    /// A 16-bit WAV file with a tone at 440 Hz.
    fn wav(name: &str, rate: u32, channels: u16, secs: u32) -> PathBuf {
        let data: Vec<u8> = (0..rate * secs)
            .flat_map(|n| (((n as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 16_000.0) as i16).to_le_bytes().repeat(channels as usize))
            .collect();
        let mut b = b"RIFF".to_vec();
        b.extend((36 + data.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend([1u16, channels].iter().flat_map(|v| v.to_le_bytes()));
        b.extend([rate, rate * channels as u32 * 2].iter().flat_map(|v| v.to_le_bytes()));
        b.extend([channels * 2, 16].iter().flat_map(|v| v.to_le_bytes()));
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        let p = std::env::temp_dir().join(format!("vshub-render-{name}-{}.wav", std::process::id()));
        std::fs::write(&p, b).unwrap();
        p
    }

    /// How much of 440 Hz there is in the sound between two times, 0..1.
    fn hum(path: &Path, from_ms: i64, to_ms: i64) -> f64 {
        crate::health::mf_start().unwrap();
        let pcm = unsafe { Sound::open(path, from_ms * TICKS_PER_MS).unwrap().take((to_ms - from_ms) * 48).unwrap() };
        let (mut re, mut im, n) = (0.0, 0.0, pcm.len() / SOUND_BLOCK);
        for (i, f) in pcm.chunks_exact(SOUND_BLOCK).enumerate() {
            let (v, a) = (i16::from_le_bytes([f[0], f[1]]) as f64 / 32768.0, i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0);
            (re, im) = (re + v * a.cos(), im + v * a.sin());
        }
        2.0 * re.hypot(im) / n as f64
    }

    #[test]
    fn music_plays_to_the_end_of_the_video() {
        // Mono at 44.1 kHz, and shorter than the video: it starts over.
        let file = wav("song", 44_100, 1, 2);
        check_music(&file).unwrap();
        let scene = Scene::plain(320, 180);
        let shots = [(part(1, 0, Some(4_000)), &scene), (part(2, 1_000, Some(5_000)), &scene)];
        let make_it = |name: &str, balance: f32| {
            let out = temp(name);
            let track = Track { path: file.clone(), from_ms: 500, balance, extra: Vec::new(), hits_ms: Vec::new(), match_end: false, sync_beats: false, reorder_clips: false };
            make(false, &shots, &[1], &[], &[], &[], Some(&track), None, 0, &out, &mut |_| {}, &|| false).unwrap();
            out
        };
        let out = make_it("music", 1.0);
        let h = crate::health::check_file(&out);
        assert!(h.ok(), "{h:?}");
        assert!((h.audio_s.unwrap() - 8.0).abs() < 0.06, "{h:?}");
        // As loud all the way: -14 LUFS, which is about 0.2 for this tone.
        let there = [(500, 1_000), (2_000, 2_500), (4_500, 5_000), (5_300, 5_800)].map(|(a, b)| hum(&out, a, b));
        assert!(there.iter().all(|v| (0.15..0.27).contains(v)), "{there:?}");
        // Gone by the end.
        assert!(hum(&out, 7_900, 8_000) < 0.02);
        let without = make_it("game", 0.0);
        assert!(hum(&without, 500, 1_000) < there[0] / 4.0);
        // Not music at all.
        let bad = temp("bad").with_extension("mp3");
        std::fs::write(&bad, b"not a song").unwrap();
        assert!(check_music(&bad).is_err());
        for f in [file, out, without, bad] {
            let _ = std::fs::remove_file(f);
        }
    }

    #[test]
    fn impact_hit_renders_cleanly_in_software() {
        crate::health::mf_start().unwrap();
        let scene = Scene::plain(320, 180);
        let out = temp("impact");
        let accent = Accent {
            hits: vec![crate::accent::Hit { at: 2_000 * TICKS_PER_MS, slow: false, zoom: false, stay: false, impact: 100 }],
        };
        make_with_style(false, &[(part(1, 0, Some(3_000)), &scene)], &[], &[accent], &[], &[], None, None, 0, crate::accent::Style::Hype, &out, &mut |_| {}, &|| false).unwrap();
        let h = crate::health::check_file(&out);
        assert!(h.ok(), "{h:?}");
        let kill_ms = 2_000 - crate::accent::ELIM_LAG_MS;
        let off = difference(&frame(&out, kill_ms), (0, 0), &frame(&media(1), kill_ms), (0, 0), (320, 180));
        assert!(off > 8.0, "expected visible impact frame delta at kill_ms={kill_ms}, got {off:.2}");
        let _ = std::fs::remove_file(&out);
    }
}
