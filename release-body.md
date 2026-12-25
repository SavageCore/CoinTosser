# Hustler (dev)

Native PC runner for your own Xbox Series copy of GTA VI (build 1.0.2.1). No game files included.

## What's new in v0.1.5

- HDR switching is safe with any pack: a shader pack built before the HDR join now keeps HDR off for that run (with a warning in the log) instead of showing a black world. Rebuild the pack with `configure.cmd` to use HDR tone mapping — `play.cmd` also warns you when the pack predates the build.
- Fixed pack building from the release package: the hand-written replacement shaders now ship precompiled in `bin\shader-replace\`, and pack building degrades gracefully (no panic) where no replacements folder exists.
- `LARP_LOAD_DLLS`/`VICTORY_LOAD_DLLS` listed DLLs now load (used by benchmark harnesses such as VIrage).

## What's new in v0.1.4

- Sun-shadow shader fixes (the blocky 16×16 dark squares) and the pack take-over that goes with them — ported from LarpSandwich Native's shader work (v0.1.2–v0.1.6), all replacement shaders now compiled from source in the pack builder.
- HDR10 with RenoDX tone mapping (F10 → Picture: `hdr` and the `hdr_*` settings), ported from LarpSandwich Native.
- XeSS frame generation as a choice (`frame_generator = xess` in F10, beside NVIDIA's skodar), ported from LarpSandwich Native; `configure.cmd` fetches Intel's runtime into `bin\xess\`.
- The dynamic weather/season fixes (sov87/larp-weather-fix) are now on by default (`LARP_WEATHER_FIX=0` turns them off).
- `options.ini` `skip_intro` (default on), `play.cmd` Developer Mode/ASLR auto-fixes, and the one-click `fix-stutter.cmd` / `no-low-addresses-fix.cmd` scripts.
- **Upgrading:** delete `bin\render.pack`, then run `configure.cmd` once, so the pack rebuilds with the new sun-shadow shaders and the HDR join.

## Run it

1. Unzip anywhere.
2. Run `play.cmd`. The first run sets everything up and starts the game:
   - native folder picker for your game folder (remembered in `options.ini`),
   - downloads `D3D12Core.dll` (required), DLSS, Streamline, SDL3 and XeSS runtimes into `bin\`, verified by hash,
   - builds the shader pack (`render.pack`) from your game copy on this machine,
   - creates `bin\larp.exe` from the game's executable and remembers Series X/S.
   Later runs of `play.cmd` start directly. `configure.cmd` reruns the setup whenever you want to change the folder or re-fetch.
3. The first start compiles about 100,000 graphics programs before the game begins — that takes a while once, and quitting keeps what is prepared. Later starts are fast. `compile-all.cmd` does the same compile without starting the game (run it after a driver update or after moving the folder).

## Notes

- Windows and your own game copy (build 1.0.2.1) are required. `play.cmd` turns Windows Developer Mode off when it finds it on (one administrator prompt; Developer Mode disables the DirectX shader cache fast path, so driver-side compiles would repeat every start) and applies the ASLR mitigations for the `no low addresses` startup error when none are recorded yet. Keep the caches (`cache\pipelines\pc` and `%LOCALAPPDATA%\D3DSCache`).
- Stutter / low-address one-click fixes: `fix-stutter.cmd` (Developer Mode off, old `finished-*`/`ready-*` pipeline markers moved aside, every pipeline recompiled) and `no-low-addresses-fix.cmd` (the ASLR mitigations on demand).
- DLSS Super Resolution / Ray Reconstruction, skodar frame generation and Reflex need an NVIDIA RTX card and the fetched runtimes; frame generation also needs hardware-accelerated GPU scheduling (HAGS) on. XeSS frame generation (`frame_generator = xess` in F10) runs on any DirectX 12 card with the fetched Intel runtime in `bin\xess\` (times-3/times-4 generation needs an Intel Arc card).
- F9 shows the figures (native and presented fps, render resolution); F10 is Hustler's own settings menu. Settings live in `data\7952987A\settings.ini`.
- Only bundled mod in `bin\mods\`: [Quicksave](https://github.com/SavageCore/larp-quicksave), fetched from its latest release, hash-verified. Drop your own DLLs there too. The GTA+ unlock, the Rockstar account reward and Exit Game are built into Hustler itself, on by default — turn them off in F10 (`gta_plus_unlock`, `rsg_account_reward`, `exit_game_menu`).
- CPU builds: `avx2` (any modern CPU with AVX2), `zen4` and `zen5` — pick yours; the game DLL and pack builder inside are built for that CPU.
- VISE: after installing VISE, run `configure.cmd` once — it clones a VISE profile matching the generated `larp.exe` (its image is 24 KiB larger than the game's, which VISE's stock size+timestamp match rejects, so VISE would otherwise wait forever).
- The Ultimate Edition and Vice City Pack are unlocked by default (`LARP_OWNED` in `options.ini`).
- Nothing is translated while the game runs: the title's own x86-64 code runs natively, with our Direct3D 12 renderer and Windows system services around it.
