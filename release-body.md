# Hustler (dev)

Native PC runner for your own Xbox Series copy of GTA VI (build 1.0.2.1). No game files included.

## What's new in v0.1.3

- Night window and globe-lamp lighting fixes (ported from larp-more-better #437).
- `SDL3.dll` is fetched by `configure.cmd` and preloaded before mods load, so gamepad-rumble mods such as ImpulseTriggersVI can hook SDL.
- Ported from LarpSandwich Native v0.1.7-beta: fixed checkerboard/black water after turning Ray Reconstruction off while in-game; fewer mid-drive hitches (4,264 common pipelines are made ahead at startup, fading objects draw solid for a few frames instead of freezing, and pipeline compiles the game is waiting on get higher CPU priority).

## Run it

1. Unzip anywhere.
2. Run `play.cmd`. The first run sets everything up and starts the game:
   - native folder picker for your game folder (remembered in `options.ini`),
   - downloads `D3D12Core.dll` (required), DLSS, Streamline and SDL3 runtimes into `bin\`, verified by hash,
   - builds the shader pack (`render.pack`) from your game copy on this machine,
   - creates `bin\larp.exe` from the game's executable and remembers Series X/S.
   Later runs of `play.cmd` start directly. `configure.cmd` reruns the setup whenever you want to change the folder or re-fetch.
3. The first start compiles about 100,000 graphics programs before the game begins — that takes a while once, and quitting keeps what is prepared. Later starts are fast. `compile-all.cmd` does the same compile without starting the game (run it after a driver update or after moving the folder).

## Notes

- Windows and your own game copy (build 1.0.2.1) are required. `play.cmd` turns Windows Developer Mode off when it finds it on (one administrator prompt; Developer Mode disables the DirectX shader cache fast path, so driver-side compiles would repeat every start) and applies the ASLR mitigations for the `no low addresses` startup error when none are recorded yet. Keep the caches (`cache\pipelines\pc` and `%LOCALAPPDATA%\D3DSCache`).
- Stutter / low-address one-click fixes: `fix-stutter.cmd` (Developer Mode off, old `finished-*`/`ready-*` pipeline markers moved aside, every pipeline recompiled) and `no-low-addresses-fix.cmd` (the ASLR mitigations on demand).
- DLSS Super Resolution / Ray Reconstruction, skodar frame generation and Reflex need an NVIDIA RTX card and the fetched runtimes; frame generation also needs hardware-accelerated GPU scheduling (HAGS) on.
- F9 shows the figures (native and presented fps, render resolution); F10 is Hustler's own settings menu. Settings live in `data\7952987A\settings.ini`.
- Only bundled mod in `bin\mods\`: [Quicksave](https://github.com/SavageCore/larp-quicksave), fetched from its latest release, hash-verified. Drop your own DLLs there too. The GTA+ unlock, the Rockstar account reward and Exit Game are built into Hustler itself, on by default — turn them off in F10 (`gta_plus_unlock`, `rsg_account_reward`, `exit_game_menu`).
- CPU builds: `avx2` (any modern CPU with AVX2), `zen4` and `zen5` — pick yours; the game DLL and pack builder inside are built for that CPU.
- VISE: after installing VISE, run `configure.cmd` once — it clones a VISE profile matching the generated `larp.exe` (its image is 24 KiB larger than the game's, which VISE's stock size+timestamp match rejects, so VISE would otherwise wait forever).
- The Ultimate Edition and Vice City Pack are unlocked by default (`LARP_OWNED` in `options.ini`).
- Nothing is translated while the game runs: the title's own x86-64 code runs natively, with our Direct3D 12 renderer and Windows system services around it.
