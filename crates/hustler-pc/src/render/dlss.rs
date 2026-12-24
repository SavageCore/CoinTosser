//! DLSS Super Resolution, answering the title's FidelityFX pass.
//!
//! The title picks who upscales (`engine::small`): mode 7 is its FidelityFX pass, and there it asks the console's loader
//! (`amd_fidelityfx_loader_xbox.dll`, stubbed in `system::absent`) for four functions. Those four are ours here, as they are in the
//! old renderer (`larp-gpu`): the description layouts are `ffx_upscale.h`'s, the resources in a dispatch are the engine's texture
//! objects, and evaluation is NGX on a command list of ours, recorded by the recorder at that point of the frame
//! ([`super::hooks::dlss_evaluate`]) and read by what comes after, the screen included.
//!
//! Where DLSS is not wanted, or NGX is not loaded, or anything here fails, the title keeps its own upscaler (mode 6) as it had it:
//! the pick is only turned to 7 while [`active`], and a failure latches that off ([`BROKEN`]) so the next pick is 6 again.
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use larp_game::settings::Target;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface as _;

use super::ngx::{self, Map};
use super::textures::Tex;

// FidelityFX API (`ffx_api.h`, `ffx_upscale.h`), as the old renderer reads them.
const FFX_OK: u32 = 0;
const FFX_ERROR: u32 = 1;
const FFX_UNKNOWN_DESCTYPE: u32 = 2;
const FFX_PARAMETER: u32 = 6;
const CREATE_UPSCALE: u64 = 0x0001_0000;
const DISPATCH_UPSCALE: u64 = 0x0001_0001;
const QUERY_PHASE_COUNT: u64 = 0x0001_0004;
const QUERY_JITTER_OFFSET: u64 = 0x0001_0005;
const QUERY_GPU_MEMORY: u64 = 0x0001_0008;
/// `FFX_UPSCALE_ENABLE_*` create flags.
const FFX_HDR: u32 = 1 << 0;
const FFX_DISPLAY_RESOLUTION_MV: u32 = 1 << 1;
const FFX_MV_JITTERED: u32 = 1 << 2;
const FFX_DEPTH_INVERTED: u32 = 1 << 3;
const FFX_AUTO_EXPOSURE: u32 = 1 << 5;

// NGX DLSS create flags (`nvsdk_ngx_defs.h`).
const DLSS_IS_HDR: i32 = 1 << 0;
const DLSS_MV_LOW_RES: i32 = 1 << 1;
const DLSS_MV_JITTERED: i32 = 1 << 2;
const DLSS_DEPTH_INVERTED: i32 = 1 << 3;
const DLSS_AUTO_EXPOSURE: i32 = 1 << 6;
/// Render presets of the split default (`0`: K through Balanced, M for Performance, L for UltraPerformance), as the old renderer hints.
const PRESET_K: u32 = 11;
const PRESET_M: u32 = 13;
const PRESET_L: u32 = 12;
/// `NVSDK_NGX_PerfQuality_Value_DLAA` and `_MaxQuality`.
const DLAA: i32 = 5;
const MAX_QUALITY: i32 = 2;
/// A gap between dispatches over this restarts DLSS's history, as in the old renderer.
const PAUSED: Duration = Duration::from_secs(1);

/// DLSS failed once: the pick goes back to the title's own upscaler (see the module's).
static BROKEN: AtomicBool = AtomicBool::new(false);

/// Whether DLSS answers the title's FidelityFX pass now: wanted (`upscaler = dlss`), NGX loaded with Super Resolution there, and
/// nothing has failed yet. Read at every pick, so a change in the settings counts at the next frame reset.
pub(crate) fn active() -> bool {
    !BROKEN.load(Relaxed) && crate::settings::wanted(Target::Upscaler) == Some(1.0) && ngx::available()
}

/// One dispatch, as the title describes it: its texture objects, sizes, jitter and scalars, and what its context was made with.
pub(crate) struct Ask {
    pub(crate) color: usize,
    pub(crate) depth: usize,
    pub(crate) vectors: usize,
    /// 0: the title gave no exposure texture.
    pub(crate) exposure: usize,
    pub(crate) output: usize,
    pub(crate) jitter: [f32; 2],
    pub(crate) mv_scale: [f32; 2],
    pub(crate) render: [u32; 2],
    pub(crate) upscale: [u32; 2],
    pub(crate) pre_exposure: f32,
    pub(crate) frame_ms: f32,
    pub(crate) reset: bool,
    pub(crate) flags: u32,
    pub(crate) max_render: [u32; 2],
    /// Whether the exposure texture is bound (the old renderer's contract: not when the preset exposes by itself).
    pub(crate) bind_exposure: bool,
    pub(crate) auto_exposure: bool,
}

/// One dispatch with its textures found: the card's resources DLSS reads and writes.
pub(crate) struct Inputs {
    pub(crate) color: *mut c_void,
    pub(crate) depth: *mut c_void,
    pub(crate) vectors: *mut c_void,
    /// Null where [`Ask::bind_exposure`] is false.
    pub(crate) exposure: *mut c_void,
    pub(crate) output: *mut c_void,
    pub(crate) jitter: [f32; 2],
    pub(crate) mv_scale: [f32; 2],
    pub(crate) render: [u32; 2],
    pub(crate) upscale: [u32; 2],
    pub(crate) pre_exposure: f32,
    pub(crate) frame_ms: f32,
    pub(crate) reset: bool,
    pub(crate) flags: u32,
    pub(crate) max_render: [u32; 2],
    pub(crate) bind_exposure: bool,
    pub(crate) auto_exposure: bool,
}

/// One dispatch's depth and motion vectors, kept for the present that
/// follows it: Skodar's Streamline frame generation tags copies of them
/// (made at the present, in [`super::skodar`]), so the textures are noted
/// here with what the dispatch said of them. Depth and vectors are at the
/// render size, as the dispatch checks them.
pub(crate) struct Captured {
    pub(crate) depth: Arc<Tex>,
    pub(crate) vectors: Arc<Tex>,
    /// Render size, in pixels.
    pub(crate) render: [u32; 2],
    pub(crate) jitter: [f32; 2],
    /// Multiplies the motion vectors into render pixels.
    pub(crate) mv_scale: [f32; 2],
    pub(crate) reset: bool,
    /// The context's create flags (`FFX_DEPTH_INVERTED`, `FFX_MV_JITTERED`).
    pub(crate) flags: u32,
}

impl Captured {
    /// The depth is inverted, as the context was made.
    pub(crate) fn depth_inverted(&self) -> bool {
        self.flags & FFX_DEPTH_INVERTED != 0
    }

    /// The motion vectors are jittered, as the context was made.
    pub(crate) fn vectors_jittered(&self) -> bool {
        self.flags & FFX_MV_JITTERED != 0
    }
}

/// The last dispatch noted for a present, until the screen takes it
/// ([`take_captured`]). One dispatch comes to a present.
static CAPTURED: Mutex<Option<Captured>> = Mutex::new(None);

/// Notes a dispatch's depth and motion vectors for the next present.
pub(crate) fn note_captured(captured: Captured) {
    *CAPTURED.lock().unwrap_or_else(PoisonError::into_inner) = Some(captured);
}

/// Takes what [`note_captured`] noted, for a present.
pub(crate) fn take_captured() -> Option<Captured> {
    CAPTURED.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// The title's FidelityFX context, as [`create_context`] made it.
struct Context {
    flags: u32,
    max_render: [u32; 2],
    max_upscale: [u32; 2],
    dispatches: AtomicU64,
    seen: Mutex<Option<Instant>>,
}

fn read<T: Copy>(desc: *const u8, offset: usize) -> T {
    // SAFETY: a field of the description the title passed, by the layout of `ffx_upscale.h`.
    unsafe { desc.add(offset).cast::<T>().read_unaligned() }
}

/// A description's type, first in it.
fn header_type(desc: *const u8) -> u64 {
    // SAFETY: the title's description, its type first.
    unsafe { desc.cast::<u64>().read_unaligned() }
}

fn once_unknown(what: &str, kind: u64) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(call = what, kind = format_args!("{kind:#x}"), "DLSS: a FidelityFX description of a kind not answered (said once)");
    }
}

/// `ffxCreateContext`: the title does not test the result, and a context is written whatever NGX answered (as in the old renderer).
/// Nothing is made on the card here: a feature is made at the first dispatch, on a list of ours.
pub(crate) extern "system" fn create_context(context: *mut *mut c_void, desc: *const u8, _alloc: *const c_void) -> u32 {
    if context.is_null() || desc.is_null() {
        return FFX_PARAMETER;
    }
    if header_type(desc) != CREATE_UPSCALE {
        once_unknown("create", header_type(desc));
        return FFX_UNKNOWN_DESCTYPE;
    }
    let ctx = Context {
        flags: read(desc, 0x10),
        max_render: [read(desc, 0x14), read(desc, 0x18)],
        max_upscale: [read(desc, 0x1C), read(desc, 0x20)],
        dispatches: AtomicU64::new(0),
        seen: Mutex::new(None),
    };
    tracing::info!(
        flags = format_args!("{:#x}", ctx.flags),
        hdr = ctx.flags & FFX_HDR != 0,
        depth_inverted = ctx.flags & FFX_DEPTH_INVERTED != 0,
        auto_exposure = ctx.flags & FFX_AUTO_EXPOSURE != 0,
        max_render = format_args!("{}x{}", ctx.max_render[0], ctx.max_render[1]),
        max_upscale = format_args!("{}x{}", ctx.max_upscale[0], ctx.max_upscale[1]),
        "DLSS: the title made its FidelityFX context"
    );
    // SAFETY: the title's slot for the context; the reference is the title's, given back at destroy.
    unsafe { context.write(std::sync::Arc::into_raw(std::sync::Arc::new(ctx)).cast_mut().cast()) };
    FFX_OK
}

/// `ffxDestroyContext`.
pub(crate) extern "system" fn destroy_context(context: *mut *mut c_void, _alloc: *const c_void) -> u32 {
    if context.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let ctx = unsafe { context.read() };
    if ctx.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: the title owns one reference, made by `create_context`.
    drop(unsafe { std::sync::Arc::from_raw(ctx.cast::<Context>()) });
    // SAFETY: the title's slot.
    unsafe { context.write(std::ptr::null_mut()) };
    tracing::debug!("DLSS: the title destroyed its FidelityFX context");
    FFX_OK
}

/// The jitter phases DLSS takes for a render-to-display ratio: `ceil(8 * ratio^2)`, sixteen at the least. (The old renderer asked
/// NGX's driver version for more; here the floor is enough.)
fn jitter_phase_count(render: u32, display: u32) -> i32 {
    let ratio = display as f32 / render.max(1) as f32;
    ((8.0 * ratio * ratio).ceil() as i32).max(16)
}

/// FSR's Halton number (`ffx_fsr3upscaler.cpp` `halton`), as the old renderer answers it.
fn halton(index: i32, base: i32) -> f32 {
    let (mut f, mut result) = (1.0f32, 0.0f32);
    let mut current = index;
    while current > 0 {
        f /= base as f32;
        result += f * (current % base) as f32;
        current = (current as f32 / base as f32).floor() as i32;
    }
    result
}

/// `ffxQuery`: the phases, the jitter of a phase (which the title then renders with, and passes back in the dispatch), and the
/// memory DLSS takes (none is asked of the title: NGX keeps its own).
pub(crate) extern "system" fn query(_context: *mut *mut c_void, desc: *mut u8) -> u32 {
    if desc.is_null() {
        return FFX_PARAMETER;
    }
    let desc = desc.cast_const();
    match header_type(desc) {
        QUERY_PHASE_COUNT => {
            let render: u32 = read(desc, 0x10);
            let display: u32 = read(desc, 0x14);
            let out: *mut i32 = read(desc, 0x18);
            if render == 0 || out.is_null() {
                return FFX_PARAMETER;
            }
            // SAFETY: the title's out pointer.
            unsafe { out.write(jitter_phase_count(render, display)) };
            FFX_OK
        }
        QUERY_JITTER_OFFSET => {
            let index: i32 = read(desc, 0x10);
            let count: i32 = read(desc, 0x14);
            let (x, y): (*mut f32, *mut f32) = (read(desc, 0x18), read(desc, 0x20));
            if count <= 0 || x.is_null() || y.is_null() {
                return FFX_PARAMETER;
            }
            let i = index.rem_euclid(count) + 1;
            // SAFETY: the title's out pointers.
            unsafe {
                x.write(halton(i, 2) - 0.5);
                y.write(halton(i, 3) - 0.5);
            }
            FFX_OK
        }
        QUERY_GPU_MEMORY => {
            let out: *mut u64 = read(desc, 0x10);
            if out.is_null() {
                return FFX_PARAMETER;
            }
            // SAFETY: two words at the title's out pointer (total, aliasable).
            unsafe {
                out.write_unaligned(0);
                out.add(1).write_unaligned(0);
            }
            FFX_OK
        }
        other => {
            once_unknown("query", other);
            FFX_UNKNOWN_DESCTYPE
        }
    }
}

/// The perf-quality value for a render-to-output ratio (the old renderer's, on the title's grid). DLAA only at an exact 1:1.
fn perf_quality(ratio: f32) -> i32 {
    match ratio {
        r if r >= 0.98 => DLAA,
        r if r >= 0.65 => MAX_QUALITY,
        r if r >= 0.57 => 1,
        r if r >= 0.49 => 0,
        _ => 3,
    }
}

/// [`perf_quality`] for two sizes: both axes count, and a smaller subrect of a native frame is never DLAA.
fn sr_quality(render: [u32; 2], output: [u32; 2]) -> i32 {
    if output[0] > 0 && output[1] > 0 && render == output {
        return DLAA;
    }
    let rx = render[0] as f32 / output[0].max(1) as f32;
    let ry = render[1] as f32 / output[1].max(1) as f32;
    let q = perf_quality(rx.min(ry));
    if q == DLAA { MAX_QUALITY } else { q }
}

/// Whether the split-default preset at `quality` exposes by itself (Preset L, UltraPerformance only).
fn sr_auto_exposure(quality: i32) -> bool {
    quality == 3
}

// ---- The render size of the mode the player chose ----------------------------------------------------------------------------------------

/// Both sides of the render size are multiples of this (the old renderer's grid): targets of a half, a quarter and a sixteenth of
/// the size round down, and the counts of tiles round up.
const GRID: i32 = 16;
/// The most tiles of [`GRID`] pixels a side of the render size has: past pixel 4096 the title's tiled lighting lists tile 256 of a
/// row as tile 0 of another, so nothing there is lit.
const MAX_TILES: i32 = 256;

/// What `upscaler_mode` asks for: native 1.0 (DLAA), ultra quality 0.77, quality 2/3, balanced 0.58, performance 0.5, ultra
/// performance 1/3 (`larp-game`'s choices, whose values are the scales). None set: the title's own two thirds, as DLSS had it
/// before the modes were wired.
fn wanted_scale() -> f64 {
    match crate::settings::wanted(Target::UpscalerScale) {
        Some(scale) if scale.is_finite() && (0.2..=1.0).contains(&scale) => scale,
        _ => 2.0 / 3.0,
    }
}

/// `scale`, or the largest one that keeps both sides of the render size within [`MAX_TILES`]: one scale for the two, so the
/// picture keeps its shape (the old renderer's limit).
fn lit_scale(width: i32, height: i32, scale: f64) -> f64 {
    let longest = f64::from(width.max(height).max(1));
    scale.min(f64::from(MAX_TILES * GRID) / longest)
}

/// Each side `scale` of the output's, to the nearest line of the title's grid that is not past the output's. Native 1.0x keeps
/// the exact output dimensions (the old renderer's rounding).
fn scaled_size(width: i32, height: i32, scale: f64) -> (i32, i32) {
    let unit = if scale == 1.0 { 1 } else { GRID };
    let side = |output: i32| {
        let lines = (f64::from(output) * scale / f64::from(unit) + 0.5).floor() as i32;
        lines.min(output / unit).max(1) * unit
    };
    (side(width), side(height))
}

/// Render sizes asked of NGX, by (output, scale): the optimal-settings question is not one to ask at every frame reset a second
/// time for the same sizes.
static SIZES: Mutex<Vec<((i32, i32, u32), (i32, i32))>> = Mutex::new(Vec::new());

/// The render sizes NGX recommends for an output of `out` at `quality`, by its optimal settings: none where the core offers no
/// such function, the call fails, or it answers nothing we can read. The parameter names are NGX's (`OutWidth`/`OutHeight` and
/// `PerfQualityValue` in, `OptimalSettings.InWidth`/`InHeight` out); a core that knows them under other names answers nothing
/// readable here and the caller falls back to its own sizes.
fn optimal_size(out: [u32; 2], quality: i32) -> Option<[u32; 2]> {
    let ngx = ngx::loaded()?;
    let get = ngx.optimal_settings?;
    let _held = ngx::lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !ngx::succeeded(result) || params.is_null() {
        return None;
    }
    let map = Map { params, layout: ngx.layout };
    map.set_u32(c"OutWidth", out[0]);
    map.set_u32(c"OutHeight", out[1]);
    map.set_i32(c"PerfQualityValue", quality);
    // SAFETY: the export, with a live map of the core's.
    let result = unsafe { get(params) };
    let size = if ngx::succeeded(result) {
        match (map.get_u32(c"OptimalSettings.InWidth"), map.get_u32(c"OptimalSettings.InHeight")) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some([w, h]),
            _ => None,
        }
    } else {
        None
    };
    // SAFETY: a map from `allocate`.
    unsafe { (ngx.destroy)(params) };
    size
}

/// The render size for an output of `out_width` x `out_height` at the mode the player chose: NGX's recommended sizes where they
/// say what the mode says (within a fiftieth of its scale, and never past the output; native is exactly the output), else
/// [`scaled_size`] of the mode's scale. Asked at the title's frame resets, through its render-size function
/// (`engine::small::fsr_render_size`), so a change of mode takes effect at the next reset, as the title's own settings do.
/// Where DLSS does not answer nothing here is called.
pub(crate) fn render_size_for(out_width: i32, out_height: i32) -> (i32, i32) {
    if out_width <= 0 || out_height <= 0 {
        return (out_width, out_height);
    }
    let scale = wanted_scale();
    let key = (out_width, out_height, (scale as f32).to_bits());
    if let Some(&(_, size)) = SIZES.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(k, _)| *k == key) {
        return size;
    }
    let scaled = scaled_size(out_width, out_height, lit_scale(out_width, out_height, scale));
    let out = [out_width as u32, out_height as u32];
    let quality = sr_quality([scaled.0 as u32, scaled.1 as u32], out);
    let size = optimal_size(out, quality)
        .filter(|in_size| {
            let fits = in_size[0] <= out[0] && in_size[1] <= out[1];
            let says = if scale == 1.0 {
                *in_size == out
            } else {
                (f64::from(in_size[0]) / f64::from(out[0]) - scale).abs() <= 0.02
                    && (f64::from(in_size[1]) / f64::from(out[1]) - scale).abs() <= 0.02
            };
            fits && says
        })
        .map_or(scaled, |[w, h]| (w as i32, h as i32));
    let mut sizes = SIZES.lock().unwrap_or_else(PoisonError::into_inner);
    if sizes.len() >= 8 {
        sizes.clear();
    }
    sizes.push((key, size));
    size
}

/// `ffxDispatch`: DLSS evaluated where the title's frame stands, into the output it named. The title's own FSR shaders never run.
pub(crate) extern "system" fn dispatch(context: *mut *mut c_void, desc: *const u8) -> u32 {
    if context.is_null() || desc.is_null() {
        return FFX_PARAMETER;
    }
    if header_type(desc) != DISPATCH_UPSCALE {
        once_unknown("dispatch", header_type(desc));
        return FFX_UNKNOWN_DESCTYPE;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let ctx_ptr = unsafe { context.read() }.cast::<Context>();
    if ctx_ptr.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: made by `create_context`, alive until the title destroys it; only atomics and one mutex are touched here.
    let ctx = unsafe { &*ctx_ptr };
    // `FfxApiResource`: the resource first, 0x30 bytes each.
    let resource = |offset: usize| read::<usize>(desc, offset);
    let (color, depth, vectors, exposure, output) = (resource(0x18), resource(0x48), resource(0x78), resource(0xA8), resource(0x138));
    let mut jitter: [f32; 2] = [read(desc, 0x168), read(desc, 0x16C)];
    jitter.iter_mut().for_each(|j| {
        if !j.is_finite() {
            *j = 0.0;
        }
    });
    let mut mv_scale: [f32; 2] = [read(desc, 0x170), read(desc, 0x174)];
    mv_scale.iter_mut().for_each(|s| {
        if !s.is_finite() || *s == 0.0 {
            *s = 1.0;
        }
    });
    let render: [u32; 2] = [read(desc, 0x178), read(desc, 0x17C)];
    let upscale: [u32; 2] = [read(desc, 0x180), read(desc, 0x184)];
    let frame_ms = read::<f32>(desc, 0x190);
    let frame_ms = if frame_ms.is_finite() && frame_ms >= 0.0 { frame_ms } else { 16.667 };
    let pre_exposure = read::<f32>(desc, 0x194);
    let pre_exposure = if pre_exposure.is_finite() && pre_exposure > 0.0 { pre_exposure } else { 1.0 };
    let quality = sr_quality(render, upscale);
    let by_itself = sr_auto_exposure(quality);
    let exposure_given = exposure != 0;
    // A gap over a second restarts the history, as a reset does.
    let paused = {
        let mut seen = ctx.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let paused = seen.is_some_and(|t| t.elapsed() > PAUSED);
        *seen = Some(Instant::now());
        paused
    };
    let ask = Ask {
        color,
        depth,
        vectors,
        exposure,
        output,
        jitter,
        mv_scale,
        render,
        upscale,
        pre_exposure,
        frame_ms,
        reset: read::<u8>(desc, 0x198) != 0 || paused,
        flags: ctx.flags,
        max_render: ctx.max_render,
        bind_exposure: exposure_given && !by_itself,
        auto_exposure: ctx.flags & FFX_AUTO_EXPOSURE != 0 || !exposure_given || by_itself,
    };
    let was_active = active();
    match super::hooks::dlss_evaluate(ask) {
        Ok(()) => {
            let n = ctx.dispatches.fetch_add(1, Relaxed) + 1;
            if n == 1 {
                tracing::info!(
                    render = format_args!("{}x{}", render[0], render[1]),
                    upscale = format_args!("{}x{}", upscale[0], upscale[1]),
                    jitter = format_args!("{} {}", jitter[0], jitter[1]),
                    "DLSS: the title's first upscaler dispatch, evaluated by DLSS"
                );
            }
            FFX_OK
        }
        Err(why) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            static SAID_INACTIVE: AtomicBool = AtomicBool::new(false);
            if was_active && !SAID.swap(true, Relaxed) {
                tracing::error!(why, "DLSS: a dispatch could not be evaluated; the title's own upscaler takes over (said once)");
            } else if !was_active && !SAID_INACTIVE.swap(true, Relaxed) {
                tracing::warn!(why, "DLSS: a dispatch arrived while DLSS is not active; nothing is written (said once)");
            }
            if was_active {
                BROKEN.store(true, Relaxed);
            }
            FFX_ERROR
        }
    }
}

/// A feature made for one (render, output) pair: its handle and the parameter map it evaluates with, kept for the run. What a
/// size change leaves behind is not released here (NGX releases on its own schedule in the old renderer; a handle a size); the
/// sizes a run asks for are few.
struct Feature {
    wanted_render: [u32; 2],
    upscale: [u32; 2],
    flags: i32,
    quality: i32,
    handle: usize,
    params: usize,
    evaluated: bool,
}

static FEATURES: Mutex<Vec<Feature>> = Mutex::new(Vec::new());

fn features() -> std::sync::MutexGuard<'static, Vec<Feature>> {
    FEATURES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The create flags for one dispatch, from what its context was made with.
fn create_flags(input: &Inputs) -> i32 {
    let mut flags = 0;
    if input.flags & FFX_HDR != 0 {
        flags |= DLSS_IS_HDR;
    }
    if input.flags & FFX_DISPLAY_RESOLUTION_MV == 0 {
        flags |= DLSS_MV_LOW_RES;
    }
    if input.flags & FFX_MV_JITTERED != 0 {
        flags |= DLSS_MV_JITTERED;
    }
    if input.flags & FFX_DEPTH_INVERTED != 0 {
        flags |= DLSS_DEPTH_INVERTED;
    }
    if input.auto_exposure {
        flags |= DLSS_AUTO_EXPOSURE;
    }
    flags
}

/// One texture's change of layout, for [`turn`].
struct Turn {
    resource: *mut c_void,
    from: D3D12_BARRIER_LAYOUT,
    to: D3D12_BARRIER_LAYOUT,
    before: D3D12_BARRIER_ACCESS,
    after: D3D12_BARRIER_ACCESS,
    sync_before: D3D12_BARRIER_SYNC,
    sync_after: D3D12_BARRIER_SYNC,
}

/// Puts one barrier call of layout changes into `list`. The resources whole: DLSS reads and writes whole textures.
fn turn(list: &ID3D12GraphicsCommandList7, changes: &[Turn]) {
    let barriers: Vec<D3D12_TEXTURE_BARRIER> = changes
        .iter()
        .map(|c| D3D12_TEXTURE_BARRIER {
            SyncBefore: c.sync_before,
            SyncAfter: c.sync_after,
            AccessBefore: c.before,
            AccessAfter: c.after,
            LayoutBefore: c.from,
            LayoutAfter: c.to,
            // SAFETY: the texture's own pointer, kept alive by the recorder's list; it is only lent (nothing counts it), as in `layouts`.
            pResource: unsafe { std::mem::transmute::<usize, std::mem::ManuallyDrop<Option<ID3D12Resource>>>(c.resource as usize) },
            Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() },
            Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
        })
        .collect();
    let group = [D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_TEXTURE,
        NumBarriers: barriers.len() as u32,
        Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: barriers.as_ptr() },
    }];
    // SAFETY: an open list of ours; the barriers live for the call, the resources are kept by the recorder's list.
    unsafe { list.Barrier(&group) };
}

/// What DLSS reads comes from `COMMON`, where the recorder keeps every texture between its lists, and what it writes goes there.
fn srv_turn(resource: *mut c_void, to_srv: bool) -> Turn {
    if to_srv {
        Turn {
            resource,
            from: D3D12_BARRIER_LAYOUT_COMMON,
            to: D3D12_BARRIER_LAYOUT_SHADER_RESOURCE,
            before: D3D12_BARRIER_ACCESS_COMMON,
            after: D3D12_BARRIER_ACCESS_SHADER_RESOURCE,
            sync_before: D3D12_BARRIER_SYNC_ALL,
            sync_after: D3D12_BARRIER_SYNC_ALL_SHADING,
        }
    } else {
        Turn {
            resource,
            from: D3D12_BARRIER_LAYOUT_SHADER_RESOURCE,
            to: D3D12_BARRIER_LAYOUT_COMMON,
            before: D3D12_BARRIER_ACCESS_SHADER_RESOURCE,
            after: D3D12_BARRIER_ACCESS_COMMON,
            sync_before: D3D12_BARRIER_SYNC_ALL_SHADING,
            sync_after: D3D12_BARRIER_SYNC_ALL,
        }
    }
}

/// The output's turn, to unordered access and back.
fn uav_turn(resource: *mut c_void, to_uav: bool) -> Turn {
    const WRITTEN: D3D12_BARRIER_SYNC = D3D12_BARRIER_SYNC(D3D12_BARRIER_SYNC_ALL_SHADING.0 | D3D12_BARRIER_SYNC_CLEAR_UNORDERED_ACCESS_VIEW.0);
    if to_uav {
        Turn {
            resource,
            from: D3D12_BARRIER_LAYOUT_COMMON,
            to: D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
            before: D3D12_BARRIER_ACCESS_COMMON,
            after: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
            sync_before: D3D12_BARRIER_SYNC_ALL,
            sync_after: WRITTEN,
        }
    } else {
        Turn {
            resource,
            from: D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
            to: D3D12_BARRIER_LAYOUT_COMMON,
            before: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
            after: D3D12_BARRIER_ACCESS_COMMON,
            sync_before: WRITTEN,
            sync_after: D3D12_BARRIER_SYNC_ALL,
        }
    }
}

/// Evaluates DLSS on `list`, which is open and ours: the feature for these sizes made if it is not there yet, the pictures put in
/// the layouts DLSS wants and back to `COMMON` after, whatever came of it. NGX's calls are not thread-safe and go under its lock.
pub(crate) fn run(list: &ID3D12GraphicsCommandList7, input: &Inputs) -> Result<(), String> {
    let ngx = ngx::loaded().ok_or("DLSS: NGX is not loaded")?;
    let _held = ngx::lock();
    let mut changes = vec![srv_turn(input.color, true), srv_turn(input.depth, true), srv_turn(input.vectors, true)];
    if input.bind_exposure && !input.exposure.is_null() {
        changes.push(srv_turn(input.exposure, true));
    }
    changes.push(uav_turn(input.output, true));
    turn(list, &changes);
    let done = evaluate(list, ngx, input);
    let back: Vec<Turn> = changes.iter().map(|c| Turn { resource: c.resource, from: c.to, to: c.from, before: c.after, after: c.before, sync_before: c.sync_after, sync_after: c.sync_before }).collect();
    turn(list, &back);
    done
}

/// Makes the feature for `input` on `list` if it is not there yet, sets every parameter of this dispatch, and evaluates it.
fn evaluate(list: &ID3D12GraphicsCommandList7, ngx: &ngx::Ngx, input: &Inputs) -> Result<(), String> {
    let quality = sr_quality(input.render, input.upscale);
    let flags = create_flags(input);
    let wanted_render = [input.max_render[0].max(input.render[0]), input.max_render[1].max(input.render[1])];
    let raw = list.as_raw();
    let mut made = features();
    let at = match made.iter().position(|f| f.wanted_render == wanted_render && f.upscale == input.upscale && f.flags == flags && f.quality == quality) {
        Some(at) => at,
        None => {
            let (handle, params) = create(list, ngx, wanted_render, input.upscale, flags, quality)?;
            made.push(Feature { wanted_render, upscale: input.upscale, flags, quality, handle, params, evaluated: false });
            made.len() - 1
        }
    };
    let feature = &mut made[at];
    let reset = input.reset || !feature.evaluated;
    let map = Map { params: feature.params as *mut ngx::Params, layout: ngx.layout };
    map.set_resource(c"Color", input.color);
    map.set_resource(c"Output", input.output);
    map.set_resource(c"Depth", input.depth);
    map.set_resource(c"MotionVectors", input.vectors);
    map.set_resource(c"ExposureTexture", if input.bind_exposure { input.exposure } else { std::ptr::null_mut() });
    map.set_resource(c"DLSS.Input.Bias.Current.Color.Mask", std::ptr::null_mut());
    map.set_f32(c"Jitter.Offset.X", input.jitter[0]);
    map.set_f32(c"Jitter.Offset.Y", input.jitter[1]);
    map.set_f32(c"MV.Scale.X", input.mv_scale[0]);
    map.set_f32(c"MV.Scale.Y", input.mv_scale[1]);
    map.set_i32(c"Reset", i32::from(reset));
    map.set_f32(c"Sharpness", 0.0);
    map.set_u32(c"DLSS.Render.Subrect.Dimensions.Width", input.render[0]);
    map.set_u32(c"DLSS.Render.Subrect.Dimensions.Height", input.render[1]);
    map.set_f32(c"DLSS.Pre.Exposure", input.pre_exposure);
    map.set_f32(c"DLSS.Exposure.Scale", 1.0);
    map.set_f32(c"FrameTimeDeltaInMsec", input.frame_ms);
    // SAFETY: an open list of ours, a live feature and its map, under NGX's lock.
    let result = unsafe { (ngx.evaluate)(raw, feature.handle as *const c_void, map.params, std::ptr::null()) };
    if !ngx::succeeded(result) {
        return Err(format!("DLSS: evaluating failed ({})", ngx::result_text(result)));
    }
    feature.evaluated = true;
    Ok(())
}

/// Makes one feature on `list` for a render size up to `wanted_render` and an output of `upscale`. Returns its handle and the
/// parameter map made for it, which the caller keeps with the feature.
fn create(list: &ID3D12GraphicsCommandList7, ngx: &ngx::Ngx, wanted_render: [u32; 2], upscale: [u32; 2], flags: i32, quality: i32) -> Result<(usize, usize), String> {
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !ngx::succeeded(result) || params.is_null() {
        return Err(format!("DLSS: allocating a parameter map failed ({})", ngx::result_text(result)));
    }
    let map = Map { params, layout: ngx.layout };
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", wanted_render[0]);
    map.set_u32(c"Height", wanted_render[1]);
    map.set_u32(c"OutWidth", upscale[0]);
    map.set_u32(c"OutHeight", upscale[1]);
    map.set_i32(c"PerfQualityValue", quality);
    map.set_i32(c"DLSS.Feature.Create.Flags", flags);
    map.set_i32(c"DLSS.Enable.Output.Subrects", 0);
    map.set_i32(c"FreeMemOnReleaseFeature", 1);
    for (hint, preset) in [
        (c"DLSS.Hint.Render.Preset.DLAA", PRESET_K),
        (c"DLSS.Hint.Render.Preset.UltraQuality", PRESET_K),
        (c"DLSS.Hint.Render.Preset.Quality", PRESET_K),
        (c"DLSS.Hint.Render.Preset.Balanced", PRESET_K),
        (c"DLSS.Hint.Render.Preset.Performance", PRESET_M),
        (c"DLSS.Hint.Render.Preset.UltraPerformance", PRESET_L),
    ] {
        map.set_u32(hint, preset);
    }
    let mut handle = std::ptr::null_mut();
    let raw = list.as_raw();
    // SAFETY: an open list of ours, a map of the core's and its out pointer.
    let result = unsafe { (ngx.create)(raw, ngx::FEATURE_SUPER_SAMPLING, params, &mut handle) };
    if !ngx::succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        return Err(format!("DLSS: making the feature failed ({})", ngx::result_text(result)));
    }
    tracing::info!(
        render = format_args!("{}x{}", wanted_render[0], wanted_render[1]),
        output = format_args!("{}x{}", upscale[0], upscale[1]),
        perf_quality = quality,
        flags = format_args!("{flags:#x}"),
        "DLSS: feature made"
    );
    Ok((handle as usize, params as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_follows_the_ratio_and_dlaa_is_only_native() {
        assert_eq!(sr_quality([2560, 1440], [2560, 1440]), DLAA);
        assert_eq!(sr_quality([1706, 960], [2560, 1440]), MAX_QUALITY);
        assert_eq!(sr_quality([1280, 720], [2560, 1440]), 0);
        assert_eq!(sr_quality([853, 480], [2560, 1440]), 3);
        // A smaller subrect of a native frame is scaled, never DLAA (which would leave a black band).
        assert_eq!(sr_quality([2500, 1400], [2560, 1440]), MAX_QUALITY);
    }

    #[test]
    fn phases_and_halton_are_the_ones_the_title_renders_with() {
        assert_eq!(jitter_phase_count(1706, 2560), 19);
        assert_eq!(jitter_phase_count(2560, 2560), 16);
        assert!((halton(1, 2) - 0.5).abs() < 1e-6);
        assert!((halton(2, 2) - 0.25).abs() < 1e-6);
        assert!((halton(3, 2) - 0.75).abs() < 1e-6);
        assert!((halton(1, 3) - 1.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn a_modes_size_is_on_the_grid_and_within_the_lighting_limit() {
        // (The old renderer's: native is exact, and past 4096 a side the scale is held to the most tiles the lighting lists.)
        assert_eq!(scaled_size(2560, 1440, 1.0), (2560, 1440));
        assert_eq!(scaled_size(2560, 1440, 2.0 / 3.0), (1712, 960));
        assert_eq!(scaled_size(3840, 2160, 0.77), (2960, 1664));
        assert_eq!(scaled_size(5120, 1440, lit_scale(5120, 1440, 1.0)), (4096, 1152));
        for (w, h) in [(5120, 2160), (7680, 2160)] {
            for scale in [1.0, 0.77, 0.58, 1.0 / 3.0] {
                let (rw, rh) = scaled_size(w, h, lit_scale(w, h, scale));
                assert_eq!((rw % GRID, rh % GRID), (0, 0), "{w}x{h} at {scale}: {rw}x{rh}");
                assert!([(rw - 1) / GRID, (rh - 1) / GRID].iter().all(|&t| t < MAX_TILES), "{w}x{h} at {scale}: {rw}x{rh}");
            }
        }
    }

    #[test]
    fn exposure_follows_the_contract() {
        assert!(sr_auto_exposure(3));
        assert!(!sr_auto_exposure(MAX_QUALITY));
    }
}
