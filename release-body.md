# Hustler (dev)

Native PC runner for your own Xbox Series copy of GTA VI (build 1.0.2.1). No game files included.

## Run it

1. Unzip anywhere.
2. Run `play.cmd`. The first run sets everything up and starts the game:
   - native folder picker for your game folder (remembered in `options.ini`),
   - downloads `D3D12Core.dll` (required), DLSS and Streamline runtimes into `bin\`, verified by hash,
   - builds the shader pack (`render.pack`) from your game copy on this machine,
   - creates `bin\larp.exe` from the game's executable and remembers Series X/S.
   Later runs of `play.cmd` start directly. `configure.cmd` reruns the setup whenever you want to change the folder or re-fetch.
3. The first start compiles about 100,000 graphics programs before the game begins — that takes a while once, and quitting keeps what is prepared. Later starts are fast. `compile-all.cmd` does the same compile without starting the game (run it after a driver update or after moving the folder).

## Notes

- Windows and your own game copy (build 1.0.2.1) are required. Keep Windows Developer Mode off and keep the caches (`cache\pipelines\pc` and `%LOCALAPPDATA%\D3DSCache`): Developer Mode disables the DirectX shader cache fast path.
- DLSS Super Resolution / Ray Reconstruction, skodar frame generation and Reflex need an NVIDIA RTX card and the fetched runtimes; frame generation also needs hardware-accelerated GPU scheduling (HAGS) on.
- F9 shows the figures (native and presented fps, render resolution); F10 is Hustler's own settings menu. Settings live in `data\7952987A\settings.ini`.
- Included mods in `bin\mods\`: [Exit Game](https://github.com/SavageCore/larp-exit-game), [GTA+ Unlock](https://github.com/SavageCore/larp-gta-plus-unlock), [RSG Account](https://github.com/SavageCore/larp-rsg-account) and [Quicksave](https://github.com/SavageCore/larp-quicksave) (fetched from their latest releases, hash-verified). Drop your own DLLs there too.
- CPU builds: `avx2` (any modern CPU with AVX2), `zen4` and `zen5` — pick yours; the game DLL and pack builder inside are built for that CPU.
- VISE: after installing VISE, run `configure.cmd` once — it clones a VISE profile matching the generated `larp.exe` (its image is 24 KiB larger than the game's, which VISE's stock size+timestamp match rejects, so VISE would otherwise wait forever).
- The Ultimate Edition and Vice City Pack are unlocked by default (`LARP_OWNED` in `options.ini`).
- Nothing is translated while the game runs: the title's own x86-64 code runs natively, with our Direct3D 12 renderer and Windows system services around it.
