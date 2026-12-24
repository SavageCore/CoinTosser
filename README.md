# Hustler

**Made by CoinTosser.** All credit for Hustler goes to them. This is a cleaned copy of version d137 (their commit `a053b8d5b`), uploaded by skodar.
Hustler stands on VODKA (skuza and its contributors) and larp; see "Where it comes from, and the licence" below.

Changed in this copy (2026-12-23): folder paths of the author's PC were taken out of notes, comments and test code, and `shaders/` (the game's own
shaders, rewritten; nothing that is compiled uses them) and `.github/` were left out. The program's code is as it was.

**It does not run from this repository alone.** It needs your own copy of the game (Xbox Series build 1.0.2.1). Everything else is built or
fetched on this machine, in this order:

Build: `cargo build --release --locked -p hustler-game` (Rust 1.98.1, Visual C++ build tools). Put `hustler.exe` and `hustler_game.dll` from
`target/release` in `bin\`.

Then run `play.cmd`. The first run sets everything up (run `configure.cmd` again whenever you want to redo it):

1. It asks for the game folder with a native folder picker and remembers it in `options.ini` (and `game-dir.txt`, which `play.ps1` also reads).
2. Setup fetches the runtimes into `bin\` — Microsoft's `D3D12Core.dll` (1.620.2, required), NVIDIA's DLSS and Streamline runtimes, SDL3 and Intel's XeSS frame-generation runtime for
   those features — each by its own `scripts\get-*.ps1`, verified by hash into `bin\D3D12\`, `bin\dlss\`, `bin\streamline\`, `bin\` (SDL3) and `bin\xess\`.
3. It builds the shader pack from your game copy when `bin\render.pack` is missing: `cargo build --release -p pack-builder`, then
   `target\release\pack-builder.exe "<game folder>" --out bin --pipelines bin\render.pipelines` scans the game and translates every shader
   program on this machine (`--pipelines` copies the recorded pipeline listing beside it; without a listing the game compiles pipelines at
   first use instead of before play). The listing itself is a recording of the pipelines the engine was seen to create
   (`docs/PC_RENDER.md`, "Pipelines before play"), not derivable from the game files.
4. It makes `bin\larp.exe` from your game with `hustler.exe pc-program`, remembers the Series, and starts the game.

`play.cmd` is the launch from then on; `configure.cmd` reruns the setup whenever you want to change the folder or re-fetch. The first start prepares about 100,000 graphics programs before the game begins; that takes a
while once. Optional pre-warm without playing: `compile-all.cmd` compiles every known pipeline on all CPU threads, then exits — run it after
a driver update or after moving the folder. `play.cmd` turns Windows Developer Mode off when it finds it on (one administrator prompt; Developer Mode disables the DirectX shader cache fast path, so driver-side compiles would repeat every start), and applies the ASLR mitigations for the `no low addresses` startup error when none are recorded yet. The one-click full versions are `fix-stutter.cmd` (Developer Mode off, old `finished-*`/`ready-*` pipeline markers moved aside, every pipeline recompiled) and `no-low-addresses-fix.cmd` (the ASLR mitigations on demand). Do not delete the caches (`cache\pipelines\pc` here and
`%LOCALAPPDATA%\D3DSCache`).

Hustler makes a PC program of one title's Xbox Series executable, from a copy you supply. The title's own code runs as it is, since both machines
have the same kind of processor. What it asked the console for is Windows code of ours: its renderer makes ordinary Direct3D 12 calls, and its
memory, files, window, input, sound and saves are those of a PC program. No console is imitated, and nothing is translated while it runs.

This repository contains no game files, game code, game assets, saves, caches or proprietary SDK binaries.

| | |
|---|---|
| `apps/game` | `hustler_game.dll`, in which the title's PC program begins, and `hustler.exe`, which makes that program: `hustler pc-program <the title's executable> <the program>` |
| `crates/hustler-pc` | the renderer, and what the title asks of its system: `docs/PC_RENDER.md`, `docs/PC_SYSTEM.md` |
| `crates/hustler-input` | controllers, keyboard and mouse |
| `crates/hustler-sound` | waves, streams and reverb |
| `crates/larp-*` in the workspace | parts below these that know of no console: executables and how their code is changed, the title's containers and settings, texture and sound formats |
| `tools/pack-builder` | makes `render.pack` from your game copy (and copies `render.pipelines` beside it when given one) |

`docs/history` has what is over: how the way here went, and what was tried.

## What has changed

<!-- Maintainers: keep this section current — update it in the same commit as any user-visible change. -->

Against the d137 source copy above (plus skodar's D3D12 note; his prebuilt-binaries commit is not
taken — binaries do not belong in git):

- **DLSS Super Resolution, Native to Ultra Performance** — NGX evaluated at the title's
  FidelityFX pass, with the mode ladder (DLAA at native) through NGX optimal sizes and a
  scaled-size fallback.
- **Ray Reconstruction and Beer RR** — decoded G-buffer guides, camera matrices from the title's
  viewport record, and bias masks; `beer_rr` composites raw reflections on, RT blend off, RT
  ultra, and with raw on the reflections are traced at the drawn size (every ray).
- **Skodar frame generation** — Streamline's proxy swap chain (DLSS-G plus Reflex through
  Streamline), eight-present retention of the tagged copies. Needs hardware-accelerated GPU
  scheduling.
- **XeSS frame generation** — `frame_generator = xess` in F10 replaces the window's swap chain
  with Intel's (2x on NVIDIA/AMD, more on Intel Arc), live. Needs `libxess_fg.dll` +
  `libxell.dll` in `xess\` beside `hustler.exe` (or `LARP_XESS_PATH`).
- **NVIDIA Reflex** — NVAPI low-latency/boost sleep and latency markers around tick, submit and
  present; deferred to Streamline's Reflex while skodar generation runs.
- **Native by default** — the title draws at the full output size unless `LARP_PC_SCALE` says
  otherwise (the DLSS mode above is a separate knob and is unchanged).
- **Pipelines before play, held at loading** — every known pipeline is compiled before the title
  starts (quitting keeps what is prepared), and while pipelines are being made at the load screen
  the title is held there until the queue has been empty for three seconds. A compiling banner
  shows over the picture meanwhile, and `compile-all.cmd` runs the same compile without launching.
- **Blocky shadows fixed** — kept pipeline blobs are named by their static-sampler places, so a
  blob written under a different place assignment is never read back.
- **The shader pack is made here** — `tools/pack-builder` rebuilds `render.pack` from your game
  copy (see the gaps below); no hand-carried prebuilt pack is needed.
- **HDR10 with RenoDX tone mapping** — with `hdr = on` (Windows HDR is switched on while the game
  runs, if the display has it), the picture can be tone mapped and graded before the HUD with
  RenoDRT/RenoDX-style mappers and the `hdr_*` settings (peak and paper-white nits, exposure,
  highlights/shadows, contrast, saturation, black floor, vignette, and the RenoDX rows). The join
  is compiled into the composite programs when the pack is built (`tools/build-hdr-join.ps1`
  regenerates it), so an existing pack needs rebuilding once for these settings to do anything;
  with `hdr_tonemap = off` (or HDR off) the picture is the game's own, as before.
- **F9 figures** — the title's own rate leads, with the presented rate in brackets while frame
  generation runs; the full page also shows the internal render size.
- **Setup scripts** — `play.cmd` configures on first run (native folder picker into
  `options.ini`, per-runtime fetchers in `scripts\get-*.ps1`, pack build, `pc-program` make,
  Series choice) and launches directly after; the Ultimate Edition and Vice City Pack are
  unlocked by default, and configure clones the VISE profile keyed to the generated `larp.exe`
  so VISE attaches. The GTA+ unlock, the Rockstar account reward and the pause menu's Exit
  Game item are built into Hustler itself (`gta_plus_unlock`, `rsg_account_reward`,
  `exit_game_menu`, on by default in F10); no mod DLLs are shipped for them.
- **Release CI** — a tag on `dev` builds and publishes per-CPU zips (GitHub; `avx2`, `zen4`,
  `zen5`). Quicksave is the only bundled mod, fetched from its latest release and hash-verified;
  no supplied pack and no NVIDIA binaries in git.

VISE note: the generated `larp.exe` carries the game's COFF timestamp, but `pc-program`'s extra
sections make its image 24 KiB larger than the game's, and VISE's stock profile matches on size +
timestamp — so without help VISE waits forever for a matching image. `configure.ps1` clones the
stock profile keyed to the generated exe (same build, hooks and natives; the title keeps its RVAs)
whenever VISE profiles are present and none matches. So after installing VISE by any means, run
`configure.cmd` once to create that clone; if a later VISE install wipes `bin\profiles\`, run it again.

### Known gaps

- 58 listed compute programs are not yet translated by the local pack builder (translator limits:
  memory-by-address `u253` programs, descriptor-as-data programs, and one lane-pair group-barrier
  program — the ray-tracing/structure-building ones whose supplied-pack code was hand-written).
  Their pipelines do not draw; a supplied pack still covers them via `LARP_PC_RENDER_PACK`.
  Closing this in `larp-shader` is the next pack-builder work.
- The RR hit-distance input and the mask responsivity mode are not ported (bias masks only; hit
  distance binds null, as in the old renderer's no-hit path). RR evaluates on the decoded guides,
  with traced raw reflections when raw is on.
- Skodar's camera constants are projection-only with assumed FOV/near/far (no title camera is
  extracted), so generated frames are weakest at disocclusions.
- The other frame-generator choices (`dlss`, `fsr`, `xess`) are visible in the menu but not wired
  in this program; Reflex 2 Frame Warp is not ported.
- Pipelines first created in play (outside the recorded list and the bundled list of pipelines
  other PCs drew with) still compile at first use, with waits up to five seconds; a fade whose
  masked form is not ready yet draws whole meanwhile instead of waiting. Non-lassing-sampler
  pipelines are recompiled each run.
- `render.pipelines` is a recording, not generated locally: supply one with `--pipelines`, or the
  renderer learns its own list on this PC as it runs.
- 8×8 blocky lamp/headlight tiles at night persist (also seen on other runners; separate issue).
- A black band/shadow along the bottom of the screen, worst while driving, is reported and under
  investigation; no matching fix has been identified in other runners yet.

## Where it comes from, and the licence

Hustler began as a fork of [VODKA](https://github.com/skuza-oss/vodka) (from its v0.7.0, by skuza and its contributors), which is itself a fork of
`larp`, an Xbox Series compatibility layer. The parts of that layer which stood in for the console (`apps/larp`, `crates/larp-gpu`, `larp-hle`,
`larp-shader`, `larp-pipeline`, `larp-ultrawide`) are still in the tree, to look things up; nothing of them is compiled except `larp-shader`, which
`tools/pack-builder` uses to translate your game's shaders. `README-VODKA.md` and
`CHANGELOG.md` describe them. VODKA's launcher (`launcher/`), its installer and release scripts (`scripts/`) and its Linux scripts (`linux/`) are
neither built nor used.

Licence: GPL-3.0-or-later, as VODKA and larp (see `LICENSE`). The credits for VODKA's and larp's code stay with their authors: the source files keep
their notices, and the comments that name where a change came from (VODKA issues, vodka-rdna, larp pull requests) are kept as they are.
