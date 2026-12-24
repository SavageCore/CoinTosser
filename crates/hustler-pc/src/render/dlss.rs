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
//!
//! Ray Reconstruction (`ray_reconstruction = on`, which needs DLSS Super Resolution above) is plumbed the same way and no
//! further, yet: NGX's Ray Reconstruction capability and library are asked for ([`super::ngx`]), the recorder notes the
//! title's G-buffer when it binds it ([`note_targets`], by the old renderer's formats), and a dispatch that finds the
//! guides latches Ray Reconstruction off with the reason why — the guide decode pass and the camera matrices Ray
//! Reconstruction takes are not carried here yet — while Super Resolution below evaluates exactly as before. The setting
//! stays idle in `crate::settings` until Ray Reconstruction actually evaluates.
//!
//! Beer RR (`beer_rr = on`) composes DLSS + Ray Reconstruction + raw reflections on top of that plumbing at read time
//! (`crate::settings`), and [`RrRawRoute`] carries its effective values here. In the old renderer none of raw
//! reflections, the RR/RT blend or RT ultra is an NGX Ray Reconstruction parameter: raw reflections are its guide/hit
//! decode chain, the blend a shader strip it only logs at Ray Reconstruction creation, and RT ultra a denoiser preset
//! of its own — so the parameter-level part here is Ray Reconstruction's existing creation set, and the rest stays
//! pending the guide decode, with Super Resolution falling back exactly as above.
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
/// `NVSDK_NGX_RayReconstruction_Hint_Render_Preset_Default`: NGX picks the model (as the old renderer passes it where
/// no driver version is known to it).
const RR_PRESET_DEFAULT: u32 = 0;

/// The six Ray Reconstruction render-preset hints at `preset`, as the old renderer sets them.
fn rr_preset_hints(preset: u32) -> [(&'static std::ffi::CStr, u32); 6] {
    [
        (c"RayReconstruction.Hint.Render.Preset.DLAA", preset),
        (c"RayReconstruction.Hint.Render.Preset.UltraQuality", preset),
        (c"RayReconstruction.Hint.Render.Preset.Quality", preset),
        (c"RayReconstruction.Hint.Render.Preset.Balanced", preset),
        (c"RayReconstruction.Hint.Render.Preset.Performance", preset),
        (c"RayReconstruction.Hint.Render.Preset.UltraPerformance", preset),
    ]
}
/// A gap between dispatches over this restarts DLSS's history, as in the old renderer.
const PAUSED: Duration = Duration::from_secs(1);

/// DLSS failed once: the pick goes back to the title's own upscaler (see the module's).
static BROKEN: AtomicBool = AtomicBool::new(false);

/// Whether DLSS answers the title's FidelityFX pass now: wanted (`upscaler = dlss`), NGX loaded with Super Resolution there, and
/// nothing has failed yet. Read at every pick, so a change in the settings counts at the next frame reset.
pub(crate) fn active() -> bool {
    !BROKEN.load(Relaxed) && crate::settings::wanted(Target::Upscaler) == Some(1.0) && ngx::available()
}

/// Ray Reconstruction failed (or is known to be unavailable) once: Super Resolution goes on without it.
static RR_BROKEN: AtomicBool = AtomicBool::new(false);

/// Whether the recorder is to note the title's G-buffer binds for Ray Reconstruction ([`note_targets`]): set at a
/// dispatch while Ray Reconstruction is wanted with DLSS and not latched off, so binds go unexamined otherwise.
static RR_WATCHING: AtomicBool = AtomicBool::new(false);

/// Whether the player asked for Ray Reconstruction (`ray_reconstruction = on`, or Beer RR composes it on).
pub(crate) fn rr_wanted() -> bool {
    crate::settings::wanted(Target::RayReconstruction) == Some(1.0)
}

/// Beer RR's raw-reflections route, at its effective values (`crate::settings` composes Beer RR there): raw
/// reflections on, the RR/RT blend off, ray tracing quality on while Beer RR is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RrRawRoute {
    pub(crate) beer_rr: bool,
    pub(crate) raw_reflections: bool,
    pub(crate) rt_blend: bool,
    pub(crate) rt_ultra: bool,
}

impl RrRawRoute {
    fn from_effective(beer_rr: bool, raw_reflections: bool, rt_blend: bool, rt_ultra: bool) -> Self {
        Self { beer_rr, raw_reflections, rt_blend, rt_ultra }
    }
}

/// The Beer RR route as the player effectively set it.
fn rr_raw_route() -> RrRawRoute {
    let on = |target: Target| crate::settings::wanted(target) == Some(1.0);
    RrRawRoute::from_effective(on(Target::BeerRr), on(Target::RrRaw), on(Target::RrRtBlend), on(Target::RtUltra))
}

/// Whether the recorder notes G-buffer binds now ([`RR_WATCHING`]).
pub(crate) fn watching() -> bool {
    RR_WATCHING.load(Relaxed)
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
    /// The dispatch's near and far planes, as the title states them (0x19C, 0x1A0).
    pub(crate) planes: [f32; 2],
    /// The dispatch's vertical field of view, in radians (0x1A4).
    pub(crate) fov: f32,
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
    /// The title's depth object, as named in the dispatch: what a noted G-buffer pairs by.
    pub(crate) depth_object: usize,
    /// The title's motion-vector object, likewise.
    pub(crate) vectors_object: usize,
    pub(crate) planes: [f32; 2],
    pub(crate) fov: f32,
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

// ---- The title's G-buffer, noted for Ray Reconstruction ----------------------------------------------------------------------------------
//
// The old renderer's evidence (`larp-gpu`'s `gbuffer`): its opaque deferred pass binds six colour targets
// `[29, 28, 28, 28, 34, 28]` with depth — formats below — and slots 0 (diffuse albedo), 1 (normals with smoothness)
// and 2 (specular albedo) are the guides, slot 4 the motion vectors the dispatch names. The recorder notes such a
// bind ([`note_targets`], called in `super::recorder` where the targets are bound), and a dispatch takes the guides
// of the fresh pass that wrote its own motion vectors and depth. What is missing in Hustler is everything after the
// identification: the decode of the three slots into the textures Ray Reconstruction takes, and the camera matrices
// (see [`note_rr_blocker`]).

/// DXGI formats of the title's deferred pass (old renderer's).
const RGBA8_UNORM: u32 = 28;
const RGBA8_UNORM_SRGB: u32 = 29;
const RG16_FLOAT: u32 = 34;
/// The G-buffer's colour targets, and the slot of its motion vectors.
const COLOUR_TARGETS: usize = 6;
const MOTION_SLOT: usize = 4;
/// The slots the guides are read from: albedo, normals with smoothness, specular.
const GUIDE_SLOTS: [usize; 3] = [0, 1, 2];
/// Frames a G-buffer seen stays good for the upscaling (old renderer's).
const FRESH_FRAMES: u64 = 1;
/// G-buffers kept sight of, as the old renderer keeps them.
const KEPT_GBUFFERS: usize = 8;

/// Whether a bound target set (eight colour formats, then depth's presence) is the title's G-buffer: RGBA8 (sRGB or
/// not) in slots 0 to 3 and 5, RG16F in slot 4, nothing in 6 and 7, with depth.
fn is_gbuffer(formats: &[u32; 9]) -> bool {
    let rgba8 = |f: u32| f == RGBA8_UNORM || f == RGBA8_UNORM_SRGB;
    (0..COLOUR_TARGETS).all(|s| if s == MOTION_SLOT { formats[s] == RG16_FLOAT } else { rgba8(formats[s]) })
        && formats[COLOUR_TARGETS..8].iter().all(|&f| f == 0)
        && formats[8] != 0
}

/// Whether a G-buffer seen at frame `seen` of `size` can guide an upscaling at frame `now` of a `render` scene.
fn usable(seen: u64, now: u64, size: [u32; 2], render: [u32; 2]) -> Result<(), &'static str> {
    if now.saturating_sub(seen) > FRESH_FRAMES {
        return Err("no G-buffer bound in the last frames");
    }
    if size[0] < render[0] || size[1] < render[1] {
        return Err("the G-buffer is smaller than the scene");
    }
    Ok(())
}

/// Each guide covers the active render rectangle.
fn guides_cover(sizes: [[u32; 2]; 3], render: [u32; 2]) -> bool {
    sizes.iter().all(|[w, h]| *w >= render[0] && *h >= render[1])
}

/// A G-buffer pass pairs with a dispatch when the motion vectors and depth it bound are the dispatch's own objects.
fn pairs(seen: (usize, usize), dispatch: (usize, usize)) -> bool {
    seen.0 != 0 && seen.1 != 0 && seen == dispatch
}

#[derive(Clone, Copy)]
struct Sighting {
    frame: u64,
    size: [u32; 2],
    own: bool,
}

fn area(size: [u32; 2]) -> u64 {
    u64::from(size[0]) * u64::from(size[1])
}

/// Which sighting guides an upscaling: its own fresh pass first (smallest that fits), else the freshest largest
/// fresh pass, as the old renderer picks.
fn pick(seen: &[Sighting], now: u64, render: [u32; 2]) -> Result<usize, &'static str> {
    let fresh = |s: &Sighting| usable(s.frame, now, s.size, render).is_ok();
    let best = seen
        .iter()
        .enumerate()
        .filter(|(_, s)| s.own && fresh(s))
        .min_by_key(|(_, s)| (now.saturating_sub(s.frame), area(s.size)));
    if let Some((at, _)) = best {
        return Ok(at);
    }
    if seen.is_empty() {
        return Err("no G-buffer bound yet");
    }
    if let Some(s) = seen.iter().filter(|s| s.own).max_by_key(|s| s.frame) {
        return usable(s.frame, now, s.size, render).and(Err("no G-buffer bound in the last frames"));
    }
    seen.iter()
        .enumerate()
        .filter(|(_, s)| fresh(s))
        .min_by_key(|(_, s)| (now.saturating_sub(s.frame), std::cmp::Reverse(area(s.size))))
        .map(|(at, _)| at)
        .ok_or("no G-buffer pass wrote the dispatch's motion vectors and depth")
}

/// One colour target as the recorder bound it: its texture, the title's object behind the view, and the format the
/// view binds it in (the view's own format where it has one, else the texture's description's).
pub(crate) struct BoundTarget {
    pub(crate) tex: Arc<Tex>,
    pub(crate) object: usize,
    pub(crate) format: u32,
}

/// A G-buffer bind the recorder noted: the guide textures, whether the albedo target was bound sRGB, its size and frame.
struct Seen {
    guides: [Arc<Tex>; 3],
    sizes: [[u32; 2]; 3],
    albedo_srgb: bool,
    frame: u64,
    vectors: usize,
    depth: usize,
}

static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());

fn keep(all: &mut Vec<Seen>, seen: Seen) {
    if let Some(at) = all.iter().position(|s| s.sizes[0] == seen.sizes[0] && s.vectors == seen.vectors && s.depth == seen.depth) {
        all[at] = seen;
        return;
    }
    if all.len() >= KEPT_GBUFFERS
        && let Some((at, frame, size)) = all.iter().enumerate().min_by_key(|(_, s)| (s.frame, area(s.sizes[0]))).map(|(at, s)| (at, s.frame, area(s.sizes[0])))
    {
        // A smaller pass of the same frame never evicts a larger one kept (the old renderer's).
        if frame == seen.frame && size > area(seen.sizes[0]) {
            return;
        }
        all.swap_remove(at);
    }
    all.push(seen);
}

/// Colour (and depth) targets were bound (`super::recorder`): kept, where they are the G-buffer ([`is_gbuffer`]),
/// with the frame they were bound in. Nothing is kept while [`watching`] is false.
pub(crate) fn note_targets(colours: &[BoundTarget], depth: Option<usize>) {
    if !watching() {
        return;
    }
    let mut formats = [0u32; 9];
    for (i, t) in colours.iter().take(8).enumerate() {
        formats[i] = t.format;
    }
    formats[8] = u32::from(depth.is_some());
    if !is_gbuffer(&formats) {
        return;
    }
    let mut guides = Vec::with_capacity(3);
    let mut sizes = [[0u32; 2]; 3];
    for (slot, size) in GUIDE_SLOTS.iter().zip(&mut sizes) {
        let Some(t) = colours.get(*slot) else { return };
        let Ok(width) = u32::try_from(t.tex.title.width) else { return };
        *size = [width, t.tex.title.height];
        guides.push(t.tex.clone());
    }
    let Some(vectors) = colours.get(MOTION_SLOT).map(|t| t.object) else { return };
    let seen = Seen {
        guides: [guides[0].clone(), guides[1].clone(), guides[2].clone()],
        sizes,
        albedo_srgb: formats[0] == RGBA8_UNORM_SRGB,
        frame: super::frames::now(),
        vectors,
        depth: depth.unwrap_or(0),
    };
    let mut all = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if all.is_empty() {
        tracing::info!(size = format_args!("{}x{}", seen.sizes[0][0], seen.sizes[0][1]), formats = format_args!("{formats:?}"), "DLSS Ray Reconstruction: the title's G-buffer found (its guides would come from it)");
    }
    keep(&mut all, seen);
}

/// The G-buffer guides for a `render`-sized dispatch naming motion vectors `vectors` and depth `depth`; why not, if
/// there are none fresh and covering it.
pub(crate) struct Guides {
    /// Diffuse albedo, normals with smoothness, specular albedo, as the title bound them (not yet decoded).
    pub(crate) targets: [Arc<Tex>; 3],
    /// The albedo target was bound sRGB.
    pub(crate) albedo_srgb: bool,
    /// The albedo target's size.
    pub(crate) size: [u32; 2],
}

fn guides_for(render: [u32; 2], vectors: usize, depth: usize) -> Result<Guides, &'static str> {
    let all = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let sightings: Vec<Sighting> = all
        .iter()
        .map(|s| Sighting { frame: s.frame, size: s.sizes[0], own: pairs((s.vectors, s.depth), (vectors, depth)) })
        .collect();
    let at = pick(&sightings, super::frames::now(), render)?;
    let seen = &all[at];
    if !guides_cover(seen.sizes, render) {
        return Err("a guide is missing or smaller than the scene");
    }
    Ok(Guides { targets: seen.guides.clone(), albedo_srgb: seen.albedo_srgb, size: seen.sizes[0] })
}

/// Ray Reconstruction's step at a dispatch, said (and latched) once: its library and capability first, then the
/// guides, then what is not ported. `(latch, why)`: a latch ends the asking for this run; a missing guide does not.
fn rr_blocker(ngx: &ngx::Ngx, input: &Inputs, route: RrRawRoute) -> Option<(bool, String)> {
    if !ngx.rr_available() {
        let cap = &ngx.capability;
        return Some((
            true,
            format!(
                "DLSS Ray Reconstruction unavailable (SuperSamplingDenoising.Available {:?}, NeedsUpdatedDriver {:?}, \
                 FeatureInitResult {}; nvngx_dlssd.dll beside the program in dlss\\ or streamline\\: {})",
                cap.rr_available,
                cap.rr_needs_updated_driver,
                ngx::init_result_text(cap.rr_init_result),
                ngx::rr_dll_present(),
            ),
        ));
    }
    match guides_for(input.render, input.vectors_object, input.depth_object) {
        Err(why) => Some((false, why.to_owned())),
        Ok(guides) => Some((
            true,
            format!(
                "the title's G-buffer guides were identified ({}x{} at render {}x{}, albedo sRGB {}, guide textures {:?}) \
                 but the guide decode pass and the camera matrices (WorldToViewMatrix, ViewToClipMatrix) are not ported to \
                 Hustler yet; the dispatch's planes {:?} and fov {} give the projection only; the Beer RR route (beer_rr {}, \
                 raw reflections {}, RR/RT blend {}, RT ultra {}) is guide-decode/shader-level in the old renderer and stays \
                 pending that decode here",
                guides.size[0],
                guides.size[1],
                input.render[0],
                input.render[1],
                guides.albedo_srgb,
                guides.targets.iter().map(|t| t.id).collect::<Vec<_>>(),
                input.planes,
                input.fov,
                route.beer_rr,
                route.raw_reflections,
                route.rt_blend,
                route.rt_ultra,
            ),
        )),
    }
}

/// The last Ray Reconstruction fallback reason said.
static RR_FELL_BACK: Mutex<Option<String>> = Mutex::new(None);

/// Notes (once per reason) and, where permanent, latches Ray Reconstruction off. Super Resolution is untouched.
fn note_rr_blocker(ngx: &ngx::Ngx, input: &Inputs, route: RrRawRoute) {
    if !rr_wanted() || RR_BROKEN.load(Relaxed) {
        return;
    }
    let Some((latch, why)) = rr_blocker(ngx, input, route) else { return };
    {
        let mut said = RR_FELL_BACK.lock().unwrap_or_else(|e| e.into_inner());
        if said.as_deref() != Some(why.as_str()) {
            *said = Some(why.clone());
            tracing::info!(why, "DLSS Ray Reconstruction: Super Resolution fallback");
        }
    }
    if latch && !RR_BROKEN.swap(true, Relaxed) {
        RR_WATCHING.store(false, Relaxed);
        tracing::warn!(why, "DLSS Ray Reconstruction: latched off for this run; Super Resolution is unchanged");
    }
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
        planes: [read(desc, 0x19C), read(desc, 0x1A0)],
        fov: read(desc, 0x1A4),
    };
    let was_active = active();
    RR_WATCHING.store(rr_wanted() && was_active && !RR_BROKEN.load(Relaxed), Relaxed);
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
    let route = rr_raw_route();
    note_rr_blocker(ngx, input, route);
    let quality = sr_quality(input.render, input.upscale);
    let flags = create_flags(input);
    let wanted_render = [input.max_render[0].max(input.render[0]), input.max_render[1].max(input.render[1])];
    let raw = list.as_raw();
    let mut made = features();
    let at = match made.iter().position(|f| f.wanted_render == wanted_render && f.upscale == input.upscale && f.flags == flags && f.quality == quality) {
        Some(at) => at,
        None => {
            let (handle, params) = create(list, ngx, wanted_render, input.upscale, flags, quality, ngx::FEATURE_SUPER_SAMPLING, false, route)?;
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

/// Makes one feature (`feature`: Super Resolution or Ray Reconstruction, `rr` saying which parameters it takes) on
/// `list` for a render size up to `wanted_render` and an output of `upscale`. Returns its handle and the parameter
/// map made for it, which the caller keeps with the feature.
///
/// Ray Reconstruction's creation parameters are exactly the old renderer's (`DLSS.Denoise.Mode`,
/// `DLSS.Roughness.Mode`, `DLSS.Use.HW.Depth` and the preset hints — `larp-gpu` `dlss.rs` at its Ray Reconstruction
/// branch): it sets no further NGX parameter for raw reflections, the RR/RT blend or RT ultra, which there are
/// guide-decode/shader-level (the blend is only logged at creation). So `route` adds no parameter here; it is logged
/// with the feature and stays pending the guide decode slice, exactly as [`rr_blocker`] says at a dispatch.
fn create(
    list: &ID3D12GraphicsCommandList7,
    ngx: &ngx::Ngx,
    wanted_render: [u32; 2],
    upscale: [u32; 2],
    flags: i32,
    quality: i32,
    feature: i32,
    rr: bool,
    route: RrRawRoute,
) -> Result<(usize, usize), String> {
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
    if rr {
        map.set_i32(c"DLSS.Denoise.Mode", 1);
        map.set_u32(c"DLSS.Roughness.Mode", 1);
        map.set_u32(c"DLSS.Use.HW.Depth", 1);
        for (hint, preset) in rr_preset_hints(RR_PRESET_DEFAULT) {
            map.set_u32(hint, preset);
        }
    } else {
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
    }
    let mut handle = std::ptr::null_mut();
    let raw = list.as_raw();
    // SAFETY: an open list of ours, a map of the core's and its out pointer.
    let result = unsafe { (ngx.create)(raw, feature, params, &mut handle) };
    if !ngx::succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        return Err(format!("DLSS: making the feature failed ({})", ngx::result_text(result)));
    }
    if rr {
        tracing::info!(
            beer_rr = route.beer_rr,
            rr_raw = route.raw_reflections,
            rr_rt_blend = route.rt_blend,
            rt_ultra = route.rt_ultra,
            "DLSS Ray Reconstruction: Beer RR route carried at creation; raw reflections, the blend and RT ultra are \
             guide-decode/shader-level in the old renderer and pending the guide decode here"
        );
    }
    tracing::info!(
        render = format_args!("{}x{}", wanted_render[0], wanted_render[1]),
        output = format_args!("{}x{}", upscale[0], upscale[1]),
        perf_quality = quality,
        flags = format_args!("{flags:#x}"),
        ray_reconstruction = rr,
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

    #[test]
    fn the_gbuffer_is_recognised_by_its_formats() {
        let mut f = [29, 28, 28, 28, 34, 28, 0, 0, 45];
        assert!(is_gbuffer(&f));
        f[0] = 28;
        assert!(is_gbuffer(&f));
        // Without depth, a seventh target, RG16F last, the decals' six RGBA8, the lit scene's targets: not it.
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 0, 0, 0]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 28, 0, 45]));
        assert!(!is_gbuffer(&[28, 28, 28, 28, 28, 34, 0, 0, 45]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 28, 28, 0, 0, 45]));
        assert!(!is_gbuffer(&[10, 42, 0, 0, 0, 0, 0, 0, 45]));
    }

    #[test]
    fn a_gbuffer_guides_while_fresh_and_large_enough() {
        assert!(usable(100, 100, [1707, 960], [1707, 960]).is_ok());
        assert!(usable(100, 100 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_ok());
        assert!(usable(100, 101 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_err());
        assert!(usable(100, 100, [1280, 720], [1707, 960]).is_err());
        assert!(guides_cover([[2560, 1440]; 3], [2560, 1440]));
        assert!(!guides_cover([[2560, 1440], [2559, 1440], [2560, 1440]], [2560, 1440]));
        assert!(!guides_cover([[2560, 1440], [2560, 1440], [2560, 1439]], [2560, 1440]));
    }

    #[test]
    fn a_pass_pairs_only_by_the_dispatchs_vectors_and_depth() {
        assert!(pairs((0x40, 0x80), (0x40, 0x80)));
        assert!(!pairs((0x40, 0x81), (0x40, 0x80)));
        assert!(!pairs((0x41, 0x80), (0x40, 0x80)));
        assert!(!pairs((0x41, 0x81), (0x40, 0x80)));
        assert!(!pairs((0, 0x80), (0, 0x80)));
    }

    #[test]
    fn an_own_pass_beats_a_newer_or_larger_pass_that_is_not_own() {
        let render = [1707, 960];
        let at = |frame, size, own| Sighting { frame, size, own };
        assert_eq!(pick(&[at(100, [2560, 1440], false), at(100, [1707, 960], true)], 100, render), Ok(1));
        assert_eq!(pick(&[at(100, [3840, 2160], false), at(100, [2560, 1440], true)], 100, render), Ok(1));
        assert_eq!(pick(&[at(99, [2560, 1440], true), at(100, [2560, 1440], false)], 100, render), Ok(0));
        assert_eq!(pick(&[at(100, [2560, 1440], false), at(99, [1707, 960], true), at(100, [512, 512], false)], 100, render), Ok(1));
    }

    #[test]
    fn without_any_own_pass_the_freshest_largest_fitting_pass_is_taken() {
        let render = [1707, 960];
        let at = |frame, size, own| Sighting { frame, size, own };
        let probe = at(100, [512, 512], false);
        let mirror = at(100, [1707, 960], false);
        let resolve = at(100, [2560, 1440], false);
        let last = at(99, [3840, 2160], false);
        assert_eq!(pick(&[probe, mirror, resolve, last], 100, render), Ok(2));
        assert_eq!(pick(&[probe, last], 100, render), Ok(1));
        assert!(pick(&[probe], 100, render).is_err());
        assert!(pick(&[at(98, [2560, 1440], false)], 100, render).is_err());
        assert!(pick(&[resolve, at(98, [2560, 1440], true)], 100, render).is_err());
        assert!(pick(&[resolve, at(100, [1280, 720], true)], 100, render).is_err());
    }

    #[test]
    fn beer_rr_route_is_raw_on_blend_off_and_rt_ultra_on() {
        // (Beer RR effective: `crate::settings` composes dlss + RR + raw on, blend off, ultra on.)
        let beer = RrRawRoute::from_effective(true, true, false, true);
        assert!(beer.beer_rr && beer.raw_reflections && !beer.rt_blend && beer.rt_ultra);
        let plain = RrRawRoute::from_effective(false, false, true, false);
        assert!(!plain.beer_rr && !plain.raw_reflections && plain.rt_blend && !plain.rt_ultra);
        // (No NGX parameter beyond the old renderer's Ray Reconstruction set: hints stay the NGX default model.)
        assert!(rr_preset_hints(RR_PRESET_DEFAULT).iter().all(|&(_, preset)| preset == RR_PRESET_DEFAULT));
    }

    #[test]
    fn ray_reconstruction_hints_default_to_the_ngxs_own_model() {
        let hints = rr_preset_hints(RR_PRESET_DEFAULT);
        assert_eq!(hints.len(), 6);
        assert!(hints.iter().all(|&(_, preset)| preset == RR_PRESET_DEFAULT));
        assert_eq!(hints[0].0.to_str().unwrap(), "RayReconstruction.Hint.Render.Preset.DLAA");
        assert_eq!(hints[5].0.to_str().unwrap(), "RayReconstruction.Hint.Render.Preset.UltraPerformance");
    }
}
