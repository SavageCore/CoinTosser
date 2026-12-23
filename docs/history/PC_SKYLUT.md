# PC sky LUT (milestone M-B2)

The directional-light transmittance LUT pass (`CS_DirectionalLightTransmittanceLUT`,
container `a5b1c338a9607317`) run by the PC Direct3D 12 module instead of the
emulation, patched in at the engine's dispatch function. Off by default; with
the switches off nothing is installed. Same design as the water step
(`docs/PC_WATER.md`): detour, PC list, check. Code: `crates/hustler-pc/src/`
`sky.rs` (hook and state), `skypc.rs` (D3D12), `tables.rs` (which of the
engine's tables is which), `check.rs` (texel comparison), `shaders/sky_lut.hlsl`
and `shaders/sky_lut.dxil` (the PC shader), `skylut_source.rs` (tests that tie
the shader to its sources); interop in `crates/larp-gpu/src/pc_interop.rs`.
The PC path uses **no converted program and none of the emulation's shader
conventions**: the shader and its root signature are ours.

Build: `game_scarlett_master.exe` 1.0.2.1 (`title.rs` `BUILD`). RVAs are image
offsets.

## Switches and log lines

| Switch | Meaning |
|---|---|
| `LARP_PC_SKYLUT=1` | The PC list makes the LUT dispatch; the engine's is not made. The PC list writes the host texture the engine's later passes read. |
| `LARP_PC_SKYLUT_CHECK=1` | Both are made. The PC list writes a target of ours; the texels are compared with the engine's LUT a frame later. Alone it turns the module on. |

Log lines (target `pc skylut`):

- Install: `gctx_dispatch at title+0x56a20 is detoured ...`.
- Once the pass is found: `the program record 0x... is a5b1c338a9607317: its
  (1,1,1) dispatches are the LUT pass`.
- Once, the setup: `set up: our shader <n> bytes with its own root
  signature; tables A (inputs: constants <a> and <b> bytes, raw buffer <c>
  bytes) and B (output); LUT target <w>x<h> format <f>; ...`; or `the engine's
  path stays: <reason>` (every refusal names what it could not find or
  resolve: a table by its records, a view, a size past the 1 MiB each of the
  three buffers may take).
- Every 5 seconds (a counter line, so a run shows where it stops):
  `dispatches seen N, of (1,1,1) S (programs asked about P, program not made
  yet W), of the LUT program L, done by the PC list D, left to the engine
  E`. Reading it: `S 0` means no (1,1,1) dispatch at all (the pass is not
  reached); `L 0` with `P > 0` means none of the (1,1,1) programs is the LUT
  (the identification is wrong, the program that is does not run in this
  scene); `L > 0`, `D 0` means the PC path refused (see the refusal line);
  `W` large means the emulation never made the pipeline.
- Check, every 300 compared frames: `pc skylut check: frames compared F,
  texels compared T, texels equal Q, max difference M, first differing texel
  X, frames missed Z`. "Max difference" is the largest distance between
  32-bit words as unsigned integers (for floats of one sign, units in the
  last place).

## The engine side

**The program set.** `scattering_transmittance_system` is loaded by +0x200ae70
(called from +0x15e3f90) into `DAT_14849b340`; the program ids are found by
hash: `DAT_14849b348` (hash 0x26c64f92), `...349` (0x0c516b53), `...34a`
(0xb5bf75b5). About 31 functions at +0x3272d10 to +0x327b920, +0x1217f00 and
+0x45d429c0 use it. One shader id with many permutations: a pass picks its
program by the record offset it adds to the id's first record (the
`+ 0x420`, `+ 0x558`, ... in the decompiles; a record is 0x18 bytes, so 0x420
is record +44 of the id).

**The pass.** The function that owns the LUT dispatch is the sky scattering
function **+0x32754e0** (3,248 bytes; decompile in `gctx_decomp\`-style:
`scratchpad\sky\1432754e0.c`). Near its end it binds an unordered view
(`DAT_14849b448`, the LUT target object `DAT_14849b558`, state declared
unordered 0x105 by +0x144dbce00), sets the program to permutation **+0x420**
of id `DAT_14849b348` (the record pointer is stored at ctx+0x12298), then calls
`gctx_dispatch(ctx, 1, 1, 1)`: one group of 16 threads, 16 texels. The
preceding dispatch of the same function is 8x8 groups over a 2D texture
(`DAT_14849b528`); that one is another program. Unlike the water step this
pass makes **no wrapper-object calls**: it stores into the recording context
directly (slot arrays at ctx+0x39c0, program at ctx+0x10, dirty bits at
ctx+0x20), as all the inline passes do (`GCTX_AND_MB.md` section 3.4). So
there is no proxy; the seam is the dispatch function.

The identification of +0x420 as the LUT program is by shape (a (1,1,1)
dispatch, 1D, 16 threads) and has not been seen running. The module does not
depend on it: it detours the dispatch function and takes any `(1,1,1)` whose
bound program is the one the emulation names `a5b1c338a9607317`.

**The program** (rebuilt HLSL in `WORK\ref\clean\geometry\re\a5b1c338a9607317.compute.hlsl`,
`numthreads(16,1,1)`). It is not constants only. It reads, through two tables
(user dwords ud[1].x and ud[1].y; ud[1].z is the group base, 0):

- table A list offsets 68 and 72 (**records 17 and 18**: the program names a
  table entry by its byte offset in the table's list, 4 bytes a record): constant buffer views (sun and atmosphere
  parameters: radii and angles at +16/+32/+80/+208 of the first, the
  scattering coefficients and density profile at +896..+2332 of the second);
- table A offset 12 (record 3): a raw buffer view (the sun direction at +236, two floats
  at +600);
- table A offset 48 (record 12): a **Texture2D**, sampled with `SampleLevel` through one
  immediate sampler: the transmittance LUT an earlier atmosphere pass writes;
- table B entry 0: `RWTexture1D<float4>`, the output, 16 texels
  (`u = thread * 1/15`).

Its output is the LUT the engine's later sky passes sample. Who reads it
(the lighting and sky passes of the render phase) was not traced; the module
does not need to know: it writes the same host texture.

## The PC shader and its binding

`shaders/sky_lut.hlsl` is the rebuilt program with the table plumbing taken
out: its main is the rebuilt main **line for line** (the test
`our_math_is_the_rebuilt_programs_line_for_line` reads the rebuilt file, maps
the six plumbing expressions to our bindings, drops the two `table_at` lines,
and requires every other line of main to be identical; it skips if that file
is not on the machine). The rebuilt program is the geometry team's, made from
the console program and "proven to give the same values"; this module adds no
math of its own. Our additions are the declarations: `over(float, float)` as
in the shared header, a `Raw` struct with `make_raw` (the base is 0: our
buffers begin where the console's views do), and the bindings below.

Root signature, declared in the shader (`ROOT`) and compiled into it, so the
Rust side creates its root signature **from the shader's own bytes**
(`CreateRootSignature(0, SHADER)`) and the two cannot differ:

| root parameter | binding | what |
|---|---|---|
| 0 | 1 constant, `b0` | group base (the console's `ud[1].z`, 0) |
| 1 | root SRV `t0` | bytes of record 17 (the console's offset 68; raw, `ByteAddressBuffer`) |
| 2 | root SRV `t1` | bytes of record 18 (offset 72) |
| 3 | root SRV `t2` | bytes of record 3 (offset 12) |
| 4 | table, one SRV `t3` | `Texture2D<float4>`: the transmittance LUT |
| 5 | table, one UAV `u0` | `RWTexture1D<float4>`: the output |
| static | sampler `s0` | linear, clamp (see the assumptions) |

The three byte regions are copied from the engine's views into one upload
buffer (1 MiB each, 256-aligned) per dispatch. No heap indexing, no SM 6.6, no
list buffers, no `t252`/`t253`/`t255`: those are the emulation translator's.

**Compiling.** The shader is compiled with the Windows SDK's dxc
(`C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\dxc.exe`, with its
`dxil.dll` beside it so the container is signed):

    dxc -T cs_6_0 -E main -Fo sky_lut.dxil sky_lut.hlsl

(shader model 6.0: the program uses `WaveActiveAnyTrue`). The output,
`shaders/sky_lut.dxil` (8,236 bytes, root signature part inside), is checked
in and embedded with `include_bytes!`, so the build needs no compiler and the
binary carries the shader. The test `the_embedded_shader_is_this_sources_
compile` recompiles the source with that dxc where it is installed and
requires the bytes to be identical, so the two cannot drift; change the
source, rebuild the `.dxil` with the line above, commit both. Why not
compile at build time: a `build.rs` would make every build depend on an SDK
path; why not at run time: the title's machine has no dxc. The repo's own
HLSL compiles (`host.rs` `compile`) use `D3DCompile` (fxc, `cs_5_1`), which
cannot carry this program's wave operation and SM 6 types.

## What is replaced and how

`crates/hustler-pc/src/sky.rs`. `larp_loader::detour` puts `dispatch` over
the first 8 bytes of `gctx_dispatch` (+0x56a20; `push r15; r14; r13; r12`, the
same whole instructions as the water step; the function has 352 callers, so
every dispatch passes through the hook and costs two loads and a compare unless
it is `(1,1,1)`). For a `(1,1,1)` dispatch the program record in ctx+0x10 is
looked up once (cached) by the emulation's name of its container
(`pc_interop::program_hash`, no translation); only the LUT program goes on.

For that dispatch (`State::try_pass`):

1. The two tables are found by the records their layouts hold
   (`tables::find_tables`, layouts at `P+0xe8+8t` of the program record `P`,
   read by `layout.rs`): the inputs table has constant views at records 17 and 18
   and shader views at 12 and 3; the output table has an unordered view at 0.
   (The console program's user dwords name the tables; here the records do,
   which are the program's own numbering.)
2. Each table's records: the prebuilt table at ctx+0x32160+8t if there is one,
   else the engine's own fill (`+0x4d9efd0(ctx+0x12780, layout, table)`) into
   memory of ours: the same records the engine's flush would write.
3. The five records are resolved (`pc_interop::title_record_view`): the
   bytes at the two constant views' title addresses and the raw buffer's
   range (the emulation's host copy of the title's memory, cut to the view's
   first element and size), the host texture of the transmittance view and
   of the output view.
4. PC mode: the unordered view is made over the **host texture** the
   emulation made for the engine's LUT target; one list with the one
   dispatch is submitted on the PC queue and **waited for before the hook
   returns**, so the LUT is written before any later list of the frame can
   read it. The engine's dispatch is not made.
   Check mode: the unordered view is of our own target, copied to a
   readback; the engine's dispatch is made as usual. At the next LUT dispatch
   the engine's LUT texture (the previous frame's, as the emulation's lists
   left it) is copied to a second readback and the two compared texel by
   texel.

## Interop with the emulation (transitional)

All in `crates/larp-gpu/src/pc_interop.rs`, all lookups, none records, binds
or submits on the emulation's behalf. **The converted program is not used.**

1. The host `ID3D12Device` (`host_device`).
2. The emulation's name of the program bound in the context
   (`program_hash`: the first 8 bytes of its container's BLAKE3, no
   translation): only to recognise the LUT dispatch.
3. A 32-byte view record of the title -> what it names
   (`title_record_view`): a constant view's address and size, a buffer view's
   host memory and range, the **host texture** of a shader or unordered
   view. The emulation's host texture of the LUT target is how the PC result
   reaches the later (emulated) passes; the transmittance input is read from
   its host texture too.
4. The engine's own `+0x4d9efd0` (a title function, not the emulation's) to
   fill a table; it is also detoured by the emulation, which notes the
   scratch table (harmless: it is never bound).

Not used: `list/thin.rs`, `heapfeed*`, `heap_events.rs`, `shadow.rs`,
`descriptor/host.rs`, the old binder, the submission and fences, and any
shader the emulation translated.

## Plain title memory (no resource)

A constant view or a buffer view that names plain title memory needs no
emulation resource: the record carries the address and the range. The raw
buffer at record 3 is such a view (a placed buffer view: the address is in the
view description at words 10 and 11, the range from its `FirstElement` and
`NumElements`, 4-byte elements for a raw or typed view, the stride for a
structured one, cut to the resource description's width; a typed view's
element size is assumed 4, the dump prints the words to check). The PC module
copies the bytes straight from title memory into its own upload buffer on
every dispatch (`titlemem.rs`): the range must be committed, readable memory
of the process (`VirtualQuery` over every region it crosses), is cut to 1 MiB,
and is counted (reads, bytes, reads cut to the cap, reads refused, in the
counter line). The two constant views (records 17 and 18, 240 and 3,424 bytes
in the first dump) go the same way. Textures are the only views that need the
emulation: their host copies, made by `title_record_view` if the engine's
dispatch (skipped in PC mode) would have been the first to use them.

## What the first dump showed (h164)

- The program's user slots are [0 1 255 255]: table 0 (19 records, prebuilt at
  the context's table 0) holds the inputs, table 1 (1 record, filled by the
  engine's fill) the output; tables 2 and 3 have none. The finder's choice is
  confirmed.
- Table 0: records 17 and 18 are constant views (240 and 3,424 bytes), record
  3 a shader view of memory with no resource (a buffer, above), record 12 a
  shader view of a texture (view number 0x1804, the same view as record 7),
  records 2 and 5 resource-backed buffer views (16 and 384 bytes) which this
  pass does not read. Records 15 and 16 are unordered views of textures,
  not used by this program.
- Table 1 record 0: an unordered view of a texture (view number 0x16a7), the
  output.
- Both textures resolved to "no host copy" in that run: the emulation had not
  made them when the PC path asked. They are now made on demand.
- The dump has nothing about samplers (the layouts have no sampler group): the
  sampler assumption (linear, clamp) is **not confirmed or refuted** by it;
  only the check can say.

## The true mapping, from the translator's analysis (h166)

The translator's own decoding of the saved console program
(`WORK\ref\clean\shaders\cs\a5b1c338a9607317.cdxil`, read offline by the test
`skylut_program.rs`, `NativeProgram::used`) says what the program reads, by
user-data dword (the table's root parameter) and descriptor offset in the
table; a record is 8 dwords, so record = offset / 8:

| read | table (user dword) | offset (dwords) | record | register | note |
|---|---|---|---|---|---|
| structured buffer SRV | 0 (4) | 24 | 3 | t12 | stride 2044: one 2,044-byte element |
| texture SRV | 0 (4) | 96 | 12 | t25 | 8-dword descriptor |
| constant buffer | 0 (4) | 136 | 17 | b10 | the 240-byte view |
| constant buffer | 0 (4) | 144 | 18 | b11 | the 3,424-byte view |
| unordered texture | 1 (5) | 0 | 0 | u21 | the output |
| sampler | immediate | - | - | slot 18 | one |

(plus 22 immediate-sampler layout slots the program does not read.) This is
exactly the mapping in `tables.rs` (17, 18, 3, 12 and 0): the byte-offset
reading was right, and `the_records_are_the_programs_own` pins it to the saved
program (it skips where that file is not present). The sampler's description
is not in the program's tables, so the linear-clamp assumption stands.

**Why the output was exactly 0.** The program's last stores are `out = over(
integral * (A68[+212] * 0.125), ...)` and `over(a, b)` is 0 when `a` is 0.
The bytes read at record 17 were not constants (`h166` dump: small integers
and a 64-bit host pointer, then 12 u16 index pairs at record 18): memory
nothing wrote constants to on the CPU side, the same words in all three
frames. `A68[+20]` (the angular step) read as 1.4e-45 and the multiplier at
+212 as 0, which zeroes the sum and, through `over`, every channel. The two
constant buffers are written **on the card by earlier passes** (the layer's
notes: "the compute graph's constants are written by programs"), so their
bytes are in the emulation's card copy, not in title memory. (The raw buffer,
record 3, is CPU-written frame data: it changes frame to frame and read
correctly.)

**What the PC path does about it.** It refuses, logged once after the
dump (`CONSTANTS_ARE_GPU_WRITTEN` in `sky.rs`): the two constant views are
written on the card by earlier passes of the same frame (the chain below),
so reading the CPU bytes gives a wrong LUT, and reading a copy the emulation
owns (its shadow of that memory, by GPU address) would route native work
through the translation machinery. The engine's dispatch runs as before.
The code that binds the two views from CPU bytes stays for when their
producers run natively (M-B3). A GPU-address binding was tried and removed.

## The compare dump (check mode, first three compared frames)

`pc skylut compare dump <n>:` lines, about 40 a frame: the engine's 16 texels
and ours (raw word, then decoded as R10G10B10A2 unorm floats); the first 32
words of record 17, record 18 and the raw buffer (hex, then as floats); the
input texture's description and its first two rows of 64 texels' words
(raw, as R10G10B10A2, as half floats, whichever the format is). Added after
h165, where setup worked, the PC list made every dispatch, and the check said
`texels equal 0`.

What the h165 dump already showed: the raw buffer (record 3) is a structured
buffer of **one element of 2,044 bytes** (view words: format 0, buffer, first
element 0, 1 element, stride 0x7fc), the input (record 12) is a 256x64
`R10G10B10A2_UNORM` 2D texture (UAV-capable), the output (table 1 record 0) a
16x1 `R10G10B10A2_UNORM` 1D texture. Nothing in them contradicts the binding.

Static review of the wrong result (what was checked, nothing found wrong in
the shader's bindings):

- **Which constant view is which.** HLSL `g_a68` (t0) is record 17 (68/4,
  240 bytes), `g_a72` (t1) record 18 (3,424 bytes), `g_a12` (t2) record 3:
  `sky.rs` passes them in that order and `skypc.rs` binds t0/t1/t2 to regions
  0, 1 and 2. Offsets read: 16, 32, 80, 208 (+8) in the first, up to 2,332 in
  the second, 236 (+12) and 600 (+8) in the raw buffer: all inside the sizes.
- **Constant packing.** All three are `ByteAddressBuffer`s read with byte
  offsets, as the console program reads them; no HLSL `cbuffer` packing is
  involved (the only cbuffer is the one root constant).
- **Output format.** The program stores `float4`; a typed UAV store converts
  to R10G10B10A2 unorm (values clamp to 0..1, alpha 0). The engine's own path
  does the same store through the same host format, so conversion cannot
  explain a difference.
- **Group mapping.** One group of 16 threads, `Dispatch(1,1,1)`, texel =
  `thread` (group base 0): as the console.
- **Wave operation.** `WaveActiveAnyTrue` over a 16-thread group is a
  uniformity shortcut; both of its outcomes give the same `f123` per lane.
- **Texture and sampler.** t3 is the input, s0 a static linear/clamp sampler.
  A wrong sampler would shift texels slightly; it cannot make every texel
  differ by ~1e9 in the packed word. The suspect that can is an **input
  that is zero when the PC list runs**: with a zero transmittance input every
  sample is 0 and the program's `over()` makes the whole LUT 0 (a dark sun),
  and zero against the engine's non-zero LUT is a word difference of about
  that size. The input is written by an earlier pass of the same frame that
  the emulation has recorded but not executed when the hook runs (the hook
  runs while the title records), and it is read in whatever state the
  emulation left it, across queues, with no barrier. The dump's input rows
  say directly whether it is zero.

## The one-time dump (diagnostic)

At the first LUT dispatch, and again for each new program record (at most
four), `sky.rs` `dump` writes at info, each line prefixed `pc skylut dump:`
(at most 600 lines): the program record (pipeline, flags, the four layout
pointers, the four table user slots, root constant and root view slots,
+0x118, and its words 0x00..0x60 and 0xe0..0x130); the context at dispatch
time (dirty mask, the current and prebuilt table addresses, the first root
views of both groups, 16 root constants); and for each table with a layout: its
header (layout, records, counts per group, user slot, where the records are:
prebuilt, or filled by the engine's fill into scratch) and one line per layout
entry: `t<table> #<n> <group> slot <s> record <r> (layout word): <8 hex words
of the 32-byte record> => <what title_record_view resolves it to: kind,
address and size, or the host texture's dimension, size, mips, DXGI format and
flags, or `other: <why>`, or `none`>`. The dump is made before the table
finder, so it is written even when setup is refused.

## Risks and what is not done

- **Ordering of the inputs.** The input Texture2D (entry 48) is written by an
  earlier emulated pass of the same frame, which has not run when the hook
  runs (the emulation's lists are submitted later). The PC list reads what
  that texture holds then: the previous frame's. If the atmosphere does not
  change between frames this equals the engine's result; when it does the
  check will differ for those frames. The cure is an ordering through the
  emulation's fence or making the input pass native.
- **State of the host textures.** The PC list reads and writes the host
  textures with no barrier (their state is the emulation's); the PC unordered
  write assumes the LUT target is in the unordered state or promotable. A
  debug layer error here is a finding.
- **Views not resolved.** Placed views (memory without a resource), samplers
  and textures with no host copy are not resolved; the setup is refused with
  the record named. A constant or buffer view larger than 1 MiB is refused.
- **The sampler** (assumption). The rebuilt program has one immediate sampler
  `s0` and the notes do not say its words. The PC shader declares linear
  filtering with clamped addressing, LOD 0, the usual choice for a LUT of
  this kind and the first sampler of the emulation's canonical set. If the
  console's is a point sampler the check will differ at the interior texels;
  the fix is one line in `ROOT` and a rebuild.
- **The buffer view's range** (assumption). A buffer view's first element and
  count are read from the console's view words as D3D12's layout
  (`buffer_view_range`, tested); if that is wrong for entry 12 the raw
  buffer is read at the wrong offset and the check differs.
- **The tables by records.** Table A is found by constant views at 68 and 72
  and shader views at 48 and 12 (entry 12 may be a constant view); if the
  engine puts them in other groups the setup says no table has them.
- **Check timing.** The engine's LUT is read a frame after it was written,
  by a copy on the PC queue that is not ordered after the emulation's lists
  either; a frame in which the emulation had not yet run its dispatch compares
  against the frame before and differs (`frames missed` does not count it).
- **Assumed layouts** (unchanged since the water step): the program record
  (P+0xe8, +0x108, +0x120), the layout object, the context offsets (+0x10,
  +0x12780, +0x32160) and the list-word rule are from the study and the
  lowering, not from a running title.
- No frame-synchronous guarantee that the pass is called once per frame: the
  counters line says.

## How to test

1. `cargo test -p hustler-pc` (42 tests: no GPU needed). The ones for this
   milestone: the finding of the two tables by records (`tables.rs`), the
   texel comparison and its 300-frame line (`check.rs`), the counter line
   (`sky.rs`), the embedded shader being a container with its root signature
   and the view descriptions (`skypc.rs`), and `skylut_source.rs`: our main is
   the rebuilt program's line for line, no table plumbing is left, and the
   embedded `.dxil` is the dxc compile of the source (the last two skip where
   the rebuilt file or dxc is missing). `cargo test -p larp-gpu pc_interop`:
   the buffer view range.
2. In the street scene: `LARP_PC_SKYLUT_CHECK=1`. Read the counter line first
   (is the LUT program seen), then the setup line (is anything refused), then
   the check line: `texels equal == texels compared` and `max difference 0`
   is the pass. Then `LARP_PC_SKYLUT=1`: the sun must look as without it.

## State at hand-off

Implemented and compiling: the detour of `gctx_dispatch`, the program test,
the finding of the two tables, the resolution of their five views, our own
shader with its root signature (compiled, embedded, tied to the rebuilt
program by tests), the PC list, in-place LUT write (PC), the check target and
comparison, the counters. **Never run**: no D3D12 call of `skypc.rs` has
executed, and the shader has never run on a GPU. Files: new
`shaders/sky_lut.hlsl`, `shaders/sky_lut.dxil`, `sky.rs`, `skypc.rs`,
`tables.rs`, `skylut_source.rs`; changed `check.rs`, `lib.rs`, `pc.rs`
(helpers made crate-visible), `crates/larp-gpu/src/pc_interop.rs`,
`apps/larp/src/run.rs` (one call).

## M-B3: the sky transmittance chain

What has to run natively, before the LUT dispatch, for the PC path to have its
inputs. Found from the decompiles (Ghidra project, read-only), the call graph
(`calls.tsv`), and the translator's offline analysis of the saved console
programs (`skylut_program.rs`, `print_the_sky_chain_programs`). Marks: P read
directly in a decompile or an analysis, I inferred.

### The frame

The sky render phase is **+0x1258ae0** (entered through the thunk +0x1258ad0
from the phase table entry at +0x200f598, `render_phase` of the title; it
runs on the render thread's recording context with profiler sections 0xb,
0x6b to 0x6f). In order (P):

| # | call in +0x1258ae0 | what |
|---|---|---|
| 1 | +0x3275380 | section 0xb: begins a render target pass on `DAT_14849ad00` (+0x200bf60: viewport from its size, UAV `DAT_14849ad08` declared 0x105), then +0x32733a0, then +0x200c2e0 |
| 2 | +0x3275470 (section 0xb) -> **+0x32754e0** | the pass of the LUT: an 8x8-group dispatch over the 2D texture `DAT_14849b528` (permutation +0x438..+0x468 of the id at `DAT_14849b348`), then the (1,1,1) **LUT dispatch** (permutation +0x420) |
| 3 | +0x3276190 | three small passes (+0x3274dc0, +0x3275060, +0x32751e0) |
| 4 | +0x3278690 | the orchestrator (below), section 0x6d |
| 5 | +0x32769c0 -> +0x3276ac0, +0x3277050 -> +0x3277110, +0x32777a0 | later sky passes |
| 6 | +0x327b920 | section 0x6e |

So the producers of the LUT's inputs are in steps 1 (before it) and 4 (after
it: previous frame's, see the texture below).

### The LUT's inputs and who writes them

All five views are in the program's two tables: table 0 is a global
(prebuilt) table shared with the sky programs; table 1 is made for the pass.

- **Records 17 and 18, the constant buffers b10 (240 bytes) and b11 (3,424
  bytes).** Every sky program reads the same b10 at record 17 (P, the saved
  programs: `CS_Transmittance`, `CS_MultipleScattering`, `CS_SkyView`,
  `CS_SkyMain`, `CS_AerialPerspectiveVolumes` and ours) and b11 at 18 or at
  other records (`CS_AerialPerspectiveVolumes`, `CS_SkyAtmosphereLUT`, ours).
  None of those programs writes them. They are not CPU-written (h166 dump: the
  memory holds other data, identical over three frames, while the CPU-written
  frame buffer at record 3 changes every frame). **Writer: step 1,
  +0x32733a0 (P that it is the only writer in the phase before the LUT; I that
  its UAV buffers are these two):** a *graphics* pass, not a compute one. It
  copies the CPU-written sky and light records (0x88 bytes each, count at
  +0x8421254, frame-indexed array at +0x8420e30 + frame * 0x368e0, built by
  +0x55bb750; uploaded as a structured buffer through the handle
  `DAT_14849b468`), sets three unordered buffers (`DAT_14849ad08`, `DAT_14849b688`,
  `DAT_14849b678`, handles `DAT_14849b3f8/3fa/3fc`), sets a graphics program
  (`+0x55bb990(set, ctx, id 348, +0x40)`: record +64 of the set, a vertex and
  pixel program) and draws indexed with the index buffer `DAT_148769f38`
  (`+0x248ce00`). Its inputs are CPU memory (the frame's sky and light
  records), the index buffer and the set's program: **the chain's CPU-written
  root**. Which two of its three UAV buffers are b10 and b11 is not decided
  (the layer's `holds`/gpu-write notes call them "the compute graph's
  constants"); one run that prints the title addresses of `DAT_14849ad08`,
  `b688`, `b678` (+0x38 of the objects) beside records 17 and 18 decides it.
- **Record 12, the 256x64 R10G10B10A2 input.** The transmittance LUT, a ring of
  textures (`DAT_14849b4b0` UAV objects, `DAT_14849b4c0` textures, indexed by
  the frame number `DAT_14849bb84`). The LUT pass reads one through the
  accessor +0x525c1e0, the orchestrator writes one through the UAV
  `DAT_14849b43a`/`DAT_14849b4b0[n]` with a 2D dispatch over the texture size
  (+0x3278690, permutation +0x5a5 of id 348; P) after the LUT pass of the
  same frame: **the LUT reads the previous frame's** (I that the accessor
  gives the other ring slot; the layout of two slots by `DAT_14849bb84` is P).
  The writer program is `CS_Transmittance` (`53e3931a17a13ac5`, 2x32 threads;
  I from the dispatch shape and the 256x64 target); **it reads only b10**
  (P, analysis) and writes the texture at its table's record 2.

So the chain, minimal for the LUT: **+0x32733a0's draw (b10, b11) ->
`CS_Transmittance` (record 12, one frame ahead) -> the LUT.**

### Everything else in the orchestrator (+0x3278690)

Not needed for the LUT; listed for the scale of the whole system (P unless
marked):

1. a (32,1,1) dispatch, permutation +0x545 of id 348, after setting ~20
   views (the 32-slice table, `DAT_14849b3c4..3d4`, `b43a/b43c`, `b44c/b444/
   b446`);
2. 32 indirect dispatches (`+0x168`, argument buffer `DAT_14849b930`, offsets
   0x3e0 down to 0), programs id 349 + 31 down to + 0: 32 programs in a row
   (the `CS_MultipleScattering` family is I; its 1x1x64 groups fit);
3. the transmittance dispatch above (`CS_Transmittance`, I);
4. a 4x4-group dispatch over `DAT_14849b4e8`'s texture (permutation +0x5a5 of
   id 348 is the transmittance one; this one is +0x545 relative, I);
5. if `+0x35c9270()` is non-zero: 32 more indirect dispatches, programs id
   34a + 31..0, over `DAT_14849b940`, after declaring six views unordered
   (state 5);
6. `+0x3277b10` (permutations +0x13d, +0x155), `+0x32b1170`, and a
   conditional +0x35ceda0.

The saved programs for the rest of the system are the sky family seen in the
rebuilt HLSL folder: `CS_Transmittance` (53e3931a), `CS_MultipleScattering`
(545138fd), `CS_SkyView` (26b8bbb2), `CS_SkyMain` (348e1e8c),
`CS_SkyAtmosphereLUT` (e3d5f313), `CS_AerialPerspectiveVolumes` (a4b6503d),
`CS_SkyRadianceCache*` (9938c251, cf7a9d32, bf59ac28, 7ec32976),
`CS_FarScatter_NoCloudLights` (585ecfc8) and clouds (`CS_CloudMap`,
`CS_CloudDensityField`): each has its rebuilt HLSL in
`WORK\ref\clean\geometry\re\<hash>.compute.hlsl`. What each reads, by table
user dword and record (analysis): `CS_Transmittance` b10 -> one UAV;
`CS_MultipleScattering` b10, one SRV (the transmittance, record 1 of table 1),
two UAVs; `CS_SkyView` b10, two SRVs, four UAVs and a constant buffer;
`CS_SkyMain` (8x8) a dozen SRVs and constants; `CS_AerialPerspectiveVolumes`
b10, b11, two SRVs, ten UAVs.

### The estimate

For the **minimal chain** (what the LUT needs):

1. `CS_Transmittance` natively: its rebuilt HLSL exists; one root signature,
   one binding of b10 and one UAV (256x64 R10G10B10A2, double-buffered by the
   frame as the engine does); the same machinery as the LUT (detour at its
   dispatch site, the program test by container name, tables by records, the
   check against the engine's texture). **About the size of M-B2: a
   session.** It needs b10 (so it waits on 2).
2. The producer of b10 and b11, +0x32733a0: a **graphics** pass (indexed draw,
   a render target, three UAV buffers written by the pixel program). The PC
   module has no graphics path: a root signature, a graphics pipeline from the
   set's vertex and pixel programs (hashes not yet read from the program set:
   record +64 of id 348), the render target, the index buffer, and the CPU
   upload of the 0x88-byte records. Rebuilding the two programs the way
   a5b1c338 was is the lesser part; the graphics path in the PC module is the
   new work. **Two to three sessions**, plus the one run that says which
   buffers are b10 and b11. An alternative that keeps it compute: if the two
   programs are simple (a scatter of light records into the parameter
   buffers), express them as a compute pass of our own; that is a rewrite of
   the program's behaviour, not of its code, and loses the line-for-line
   check.
3. Ordering: the LUT pass reads b10 and b11 and the transmittance texture of
   the same frame/the previous frame. With 1 and 2 native, both inputs are
   ours: no emulation resource is read (the output LUT is still the host
   texture the later emulated passes sample), and the ordering risk of M-B2
   disappears for this pass.

So **minimal chain: about four sessions** (one run to resolve which UAV
buffers are b10/b11; Transmittance one; the parameter draw two to three; the
check of the three against the engine one more). The whole sky system
(about 30 programs, five of them with 32-fold indirect loops, the indirect
argument buffers they depend on, and a conditional second set) is an order of
magnitude more: roughly **12 to 20 sessions** with the rebuilt HLSL present
and one root-signature design per program family, dominated by the indirect
dispatch loops (argument buffers written by earlier passes) and the
multi-UAV volume passes (`CS_AerialPerspectiveVolumes`, ten UAVs).

### What would settle the unknowns (one run)

Dump, at the first LUT dispatch: the title addresses of the three UAV buffer
objects (`DAT_14849ad08`, `DAT_14849b688`, `DAT_14849b678`, field +0x38 and the
objects' sizes) next to the addresses and sizes of records 17 and 18 (already
dumped); the program set's records 0x40 (graphics) and the +0x5a5 and +0x545
records of id 348 as the emulation names their containers
(`program_hash`); and the ring index `DAT_14849bb84` with the texture object
the LUT reads (+0x525c1e0) and the two the orchestrator writes. That turns
every I above into P.

### M-B3 session 2 (stage 1 dump and tracer, stage 2 pieces)

**Correction to the chain above: the pass +0x32733a0 does not write b10 and b11
(P, from the saved programs).** A scan of every saved console vertex and pixel
program (`WORK\ref\clean\shaders\ps`, `vs`, with the translator's analysis,
`NativeProgram::used`) for a program that reads a structured buffer of stride
136 (0x88, the record `+0x1455bb750` builds) and writes three unordered views
finds exactly one: `PS_FogVolumeProxy` (`c3f65a5eb6b8cbb3`, rebuilt HLSL in
`WORK\ref\clean\geometry\re\c3f65a5eb6b8cbb3.pixel.hlsl`): table user dword 9
holds the 136-byte records (t128, record 0) and a 288-byte buffer (t16,
record 1) and three unordered views at records 2, 3, 4 (u18, u17, u19). Its
code writes them only with `InterlockedOr` into `RWTexture3D<uint>` (table entry 12) and
two `RWTexture2D<uint>` (entries 16 and 8): bit masks of fog volume proxies per tile
and slice. The three objects `DAT_14849ad08`, `b688`, `b678` carry mip and
array ranges (+0x12, +0x16), as textures do. So the pass is the fog volume
proxy draw: it writes three integer textures; it does not write 240- or
3,424-byte constant buffers. (The program record +64 of id 348 is **not read**
from the title here: the match is by the saved programs' shapes; the chain
dump below names the program by hash and settles it.) Consequences:

- Nothing in the PC path may treat that draw as the producer of b10/b11, and
  none is built: a graphics path for it would feed integer fog masks the LUT
  does not read. The graphics path stays unwritten until the tracer names a
  graphics producer, if it does.
- Also found: the function that owns the LUT dispatch (+0x32754e0) has a
  dispatch **before** the 8x8 one: `(w+3>>2, h+3>>2, d)` groups over the 3D
  object `DAT_14849b538`, permutation record 45 (+0x438) of id 348,
  probably `CS_ClearScatteringTransmittanceVolumes` (numthreads 4x4x4, the
  only saved sky program with that shape that is not fog or cloud); the 8x8
  one is record 46 (+0x450). Neither is known to write b10/b11 either.
- The `+0x5a5` / `+0x545` of the orchestrator are byte offsets: record 60 and
  record 56 (0x5a5 = 60 x 0x18 + 5, 0x545 = 56 x 0x18 + 5) of id 348, byte 5
  of the record indexing `+0xc60` (the program pointers). The `+64` of the
  parameter draw (`+0x1455bb990`) is a record index into the other array,
  `+0xc78`. The dump prints both ways.
- The orchestrator's dispatch over `(&DAT_14849b4c0)[frame]` is
  `((w+3)>>2, (h+3)>>2, d)` groups: for a 256x64 texture (64, 16, 1). That is
  **not** the shape `CS_Transmittance` (numthreads 2x32) needs (128, 2, 1), so
  that dispatch is another program with 4x4 threads, and which pass writes the
  LUT's record 12 is not decided (the dump names the program of record 60).
  The PC pass here uses (128, 2, 1) because the program is 2x32 and the texture
  256x64; it is a guess about the engine that the check settles.

### Switches (M-B3)

| Switch | Meaning |
|---|---|
| `LARP_PC_SKY=1` | The chain: our `CS_Transmittance` writes our 256x64 ring, the LUT reads the previous frame's, the LUT result goes to the host texture. Without a producer of b10/b11 it refuses (below). |
| `LARP_PC_SKY_CHECK=1` | Both paths; our LUT texels against the engine's (`pc sky check: LUT`), our transmittance texels against the engine's (`pc sky check: transmittance`), every 300 compared frames. |
| `LARP_PC_SKY_PARAMS=title` | Experiment: b10, b11 and the raw buffer are copied from title memory into our upload buffer (the h166 dump says that memory holds no constants; this is to see what the check says, and to have the pass run end to end). |

`LARP_PC_SKYLUT(_CHECK)` still run the M-B2 pass alone, as before. If both
pairs are set the chain wins. One detour (`gctx_dispatch`) serves both.

### Stage 1: the chain dump and the writer tracer

At the first LUT dispatch with `LARP_PC_SKY(_CHECK)=1` (after the M-B2 dump and
the table finder, `chain.rs`), lines `pc skylut chain dump:` (at most 500):

- The memory of records 17 and 18 (title address, size, first 32 bytes).
- The frame ring: `DAT_14849bb84`, `DAT_14849bb90`; the binding handles
  `b3f8/3fa/3fc` (the draw's three UAV slots), `b468` (the 136-byte records),
  `b43a`, `b458`, `b448`.
- For each of the objects the passes around the LUT bind (`ad00`, `ad08`,
  `b688`, `b678`, `b538`, `b530`, `b528`, `b520`, `b540`, `b558`, `b4e8`,
  `b4d0`, `b4e0`, `b4f0`, `b870`, `b7d0`, `b840`, `b950`) and for the four
  elements of the ring arrays `b4b0` (unordered view objects) and `b4c0`
  (textures): the object's words, its resource (+8) and the resource's words,
  +0x12/+0x28/+0x38/+0x3a/+0x3c/+0x3e, and a line `MATCH` for any qword in
  them that lies inside the memory of record 17 or 18 (so: which of these
  objects is b10 or b11). The two init-made buffers `DAT_148492dd0` (3,424
  bytes = b11's size) and `DAT_14849ac40` are dumped inline.
- The program set: `DAT_14849b340`, the three ids, their first records, and for
  records 44, 45, 46, 56, 60, 64 of id 348 (and 0, 31 of the others) the record
  bytes and the program reached by both arrays, with the emulation's names of
  its stages (`vertex <hash>`, `pixel <hash>`, `compute <hash>`): this names the
  parameter draw's program (record 64) and the containers of records 56, 60.
- A scan of the image's data (title+0x8490000..0x84a0000) for any global that
  holds an address inside b10 or b11 (`GLOBAL`) or points to an object whose
  +0x28/+0x38 or whose resource's does (`OWNER`): the named owner of the two
  constant buffers.

Then **the writer tracer**: for the two frames after that dispatch (LUT dispatch
to LUT dispatch), every dispatch of the engine is looked at (the hook is the
detour already there; one atomic load when off): its program's four tables are
resolved (prebuilt, or filled by the engine's own fill into scratch, as the
M-B2 dump does) and each constant, shader or unordered buffer view that meets
the memory of b10 or b11 is logged: `pc skylut writer: WRITES program <hash>
(groups): table t Unordered slot s record r meets b10 (record 17) at +off for n
bytes` (and `reads`, at most 60 distinct), then a summary per period listing
the programs that write and read them. If a compute pass writes the memory of
b10/b11 it is named there. If none does, the writer is a graphics pass or the
CPU (and the owner scan above names the object). One run settles which.

### Stage 2: what is native now

Behind `LARP_PC_SKY(_CHECK)=1`, in `skypc.rs` and `sky.rs`:

- **`CS_Transmittance`** (`53e3931a17a13ac5`): our shader
  `shaders/sky_transmittance.hlsl` / `.dxil` (the rebuilt main line for line,
  table plumbing replaced by one root SRV t0 = b10 bytes and one UAV table;
  `skychain_source.rs` pins source against the rebuilt file and the embedded
  bytes against a dxc compile), our root signature (taken from the shader),
  PSO, and **our ring of two 256x64 R10G10B10A2 textures** (state tracking per
  texture; the LUT's SRV of the previous one and the transmittance UAV of the
  current one are made in our own descriptor heap). One list per LUT dispatch:
  LUT (reads ring[prev], writes the host texture or our check target), then
  `CS_Transmittance` (128, 2, 1) groups into ring[cur]. The engine's frame ring
  is the model: the LUT of frame f reads what the pass of frame f-1 wrote. The
  first frame has nothing to read: the LUT goes to our own target and the
  engine's dispatch runs.
- **The LUT** reads our b10/b11/raw bytes (the upload buffer, root SRVs) and
  our ring texture; no emulation texture is bound.
- **Check**: our LUT against the engine's (as M-B2), and the transmittance:
  our texture of the last pass against the engine's record-12 texture read
  back at the next LUT dispatch (R10G10B10A2 256x64 only, else the mismatch is
  said once).
- **Not built, and why**: (a) the "parameter draw". It writes the wrong thing
  (above), so no graphics path was added. b10/b11 therefore come only from the
  `LARP_PC_SKY_PARAMS=title` experiment; by default the chain says once `pc
  sky: the chain does not run: b10 and b11 ... have no native producer yet`,
  the engine's path stays, and the dump and the tracer still run (so the one
  run that follows is not wasted). The check of our b10/b11 bytes against the
  engine's has nothing to compare until a producer exists (a GPU-written
  result is title-visible only if the engine exposes it; the tracer says
  whether it does).

### Interop added (all lookups, nothing recorded or bound)

`pc_interop::pipeline_stage_hashes(pipeline)`: the emulation's names (stage,
first 8 bytes of the container's BLAKE3) of a pipeline object's stages, graphics
or compute, non-blocking (`peek_host_pipeline`). Used only by the chain dump,
to name programs. Everything else the stage uses was in the list above
(`title_record_view`, `program_hash`, `host_device`, the engine's fill). Not
used: `list/thin.rs`, `heapfeed*`, `heap_events.rs`, `shadow.rs`,
`descriptor/host.rs`, the old binder.

### How to test (M-B3)

1. `cargo test -p hustler-pc` (60 tests, no GPU): the chain dump's span and
   tracer logic and the set-record reader (`chain.rs`), the ring and the
   transmittance dispatch shape and the embedded transmittance container
   (`skypc.rs`), the transmittance shader against the rebuilt program and
   dxc (`skychain_source.rs`), the named check window (`check.rs`); `cargo
   check -p larp`.
2. In the street scene: `LARP_PC_SKY_CHECK=1`. Read: `pc skylut chain dump:`
   (the owner/`MATCH` lines, the program lines of record 64, 60, 56), then
   `pc skylut writer:` lines and the two `writer trace: period` summaries; the
   `pc sky: the chain does not run` line is expected. Then, as an experiment,
   `LARP_PC_SKY_PARAMS=title` with `LARP_PC_SKY_CHECK=1`: `pc sky check: LUT`
   and `pc sky check: transmittance` lines.

### State at hand-off (M-B3)

Written, compiling, unit-tested, **never run**: stage 1 (dump, tracer), the
transmittance pass and ring, the chain LUT, the chain check. Not written: any
producer of b10/b11 (its identity is the open question; the next run answers
it), the graphics path (not needed unless the tracer names a graphics
producer). Files: new `chain.rs`, `skychain_source.rs`,
`shaders/sky_transmittance.hlsl`/`.dxil`; changed `sky.rs`, `skypc.rs`,
`check.rs`, `lib.rs`, `crates/larp-gpu/src/pc_interop.rs`.

### M-B3 session 3: record at the dispatch, copy and run at the engine's publish

**What h167 showed** (`WORK\ref\clean\native\sky_chain_dump_h167.txt`): no dispatch in
two traced frames writes b10 or b11; many programs read them (all at +0 of the
full 240 / 3,424 bytes). b10 is at 0x1a2152580, b11 at 0x1a217ed00; b11's
address is held at +0x18 of the inline object `DAT_148492dd0` (the 3,424-byte
buffer made at init), so b11 belongs to a CPU-mapped buffer object; the bytes
at both addresses at the dispatch are the h166 junk. The hypothesis: the CPU
fills them after the dispatch is recorded and before the engine submits the
list. (Programs of id 348: record 44 `14dab98c0164d04f`, 45 `ce2378e5e8711aad`,
46 `f1bebc473f4923fc`, 56 `a1bf269d5b19f025`, 60 `914e86141fa3b37f`
(= CS_ProcessTransmittanceVolume, 4x4x4, not CS_Transmittance); record 64 is
a graphics program reached by the `+0xc78` array.)

**Where the engine submits (read with radare2 from the exe, nothing run).**
`+0x2481e90` is the consumer loop (1,987 bytes): it pops records of a 96-slot
ring (0x48 bytes, queue base `0x1475df298`), walks the batch's items (0x50
bytes, a ring of its own: the record holds the items pointer, the capacity, the
first index and the count), collects for each item of kind 0 or 1 the list
object (+8), the callback object (+0x18) and its argument (+0x10), and at
`+0x24821dd` calls the **queue's vtable slot 0x118 (ExecuteX)** with the array,
then calls each callback. That call is a vtable call into the emulation's
queue (not detoured, by rule) inside a loop with no engine function boundary
around it. Its producer is a plain engine function, **`+0x1f6330`**
(`push r15..r12`, 10 arguments: `queue, kind, items, capacity, first, count`
and four more): it takes a mutex, writes the record (queue at +0x10, kind,
items at +0x20, capacity +0x28, first +0x2c, count +0x30, the rest) into the
ring and signals the consumer. It runs on the recording side before the
consumer can pop the batch. This is the engine-level seam used here:
**`sky::PUBLISH`, detoured when `LARP_PC_SKY(_CHECK)` is on.**

**What it does.**
1. At the LUT dispatch (`gctx_dispatch` hook, as before) the pass is only
   **recorded**: the title addresses and sizes of records 17, 18 and 3, the host
   textures (output, the engine's transmittance for the check), the groups, a
   snapshot of b10 and b11 as they are at the dispatch, and the list the engine
   records this dispatch in (`gctx+0x127c8`, P by `ENGINE_RENDER_BACKEND.md`;
   whether it is the pointer the publish carries is checked at run time, below).
2. At the publish, if one of the batch's items (kind 0 or 1, +8) is that list
   the pass runs **before the original publish is called**: the bytes of
   records 17, 18 and 3 are copied from title memory into our upload buffer
   (allowed interop: CPU-written title memory), our list (LUT, then
   `CS_Transmittance` into the ring) is submitted on our queue and waited for,
   so the host LUT texture is written before the engine's lists run. If the
   list never shows after 8 publishes the pass runs anyway (counted `late`);
   a pass replaced by the next dispatch is `lost`. The log says once, for the
   first 3 publishes that do not hold the list, which lists they did hold.
3. **The check asked for (stage 1 item 1)**: `pc sky submit check n:` (first
   3 runs) says how many of b10's 240 and b11's 3,424 bytes differ between the
   dispatch and the run, the first differing offset, b10 and b11 as floats at
   the run, b10 as floats at the dispatch, and whether b10 is plausible.
   Plausible = the floats at +32 and +80 (the radii `CS_Transmittance` and the
   LUT take `sqrt(top^2 - bottom^2)` of) are finite with 1 <= bottom < top <
   1e9 (`chain::plausible_b10`; the h166 bytes fail it, an all-zero b10 fails
   it).
4. **Gate**: unless `LARP_PC_SKY_PARAMS=title` forces it, the pass runs only if
   b10 is plausible at the run; otherwise (counted `implausible`, logged for
   the first 3 and every 600th) the chain does not run that frame and the
   engine's own dispatch is made. In PC mode the engine's dispatch is skipped
   at the dispatch only once a run has found plausible bytes (`trusted`), so a
   wrong guess costs no stale LUT; the first frames run the engine's dispatch
   and our pass into our own target. In check mode both always run.
5. If the publish cannot be detoured the pass runs at the dispatch as in
   session 2 (the gate then almost surely refuses).

The old text above ("refuses until a producer is native", "the engine's path
stays") describes session 2: with this restructuring the producer of b10/b11
is the CPU (copied at the publish), if the check confirms it; no GPU producer
is built, and `+0x32733a0` stays what session 2 found (fog masks).

**Counters** (in the five-second line, `pc skylut:` ...): passes recorded, run,
lost, late, implausible.

**Limits (honest).** (a) The hook is the publish, not the consumer's execute
call: between the publish and the consumer's pop the title could still write
(the CPU fill of a dynamic buffer after the list is published); the check at
the run cannot see that. A second look at the consumer is possible only
through the emulation's queue or by hooking a function the consumer calls
(`+0x2482660` is called for marker items only). (b) The list pointer equality
(`gctx+0x127c8` vs the item's +8) is assumed; if wrong the pass runs `late`
after 8 publishes and the log line shows the lists. (c) Our pass reads the
transmittance of its own ring, one frame behind, as before.

**How to test.** `cargo test -p hustler-pc` (62 tests: plausibility, byte
diff, the rest as before); `cargo check -p larp`. In the street scene
`LARP_PC_SKY_CHECK=1`: read `pc sky: the engine's publish ... is detoured`,
the `pc sky submit check` lines (changed bytes, plausible yes/no), the counters
(`run` should equal `recorded`, `lost` 0, `late` 0), then `pc sky check: LUT`
and `pc sky check: transmittance` at 300 frames. `LARP_PC_SKY=1` only after the
check is clean.

**State at hand-off.** Written, compiling, unit-tested, never run: the publish
hook, the deferred pass, the verification, the gate. Files changed: `sky.rs`,
`skypc.rs` (`run` takes `write_host`), `chain.rs` (plausibility, byte diff).

### M-B3 session 4: the constant views' addresses are GPU addresses of the transient arena

**h168 showed** the bytes at records 17/18's decoded address do not change between
dispatch and submit and are junk, so the timing is not the cause; the address
is. What the engine does (read from the exe with radare2, nothing run):

- A constant buffer **object** (`DAT_148492dd0`, made at init by
  `+0x140b69420(&obj, 0xd6, 0x10, 1, initial data, 0x104)`: 214 x 16 = b11's
  3,424 bytes) is bound to a slot by the wrapper's slot 0x98 (`+0x141f794a0`: it
  stores the **object pointer** at `ctx+0x5540 + (handle>>2) * 8`, sets the dirty
  bit and the lazy flag at `ctx+0x70c0`). No address is written then.
- At the table fill (`+0x4d9efd0`, which reads the constant slots at
  `ctx-0xd240`) the lazy flag makes it call the resolver
  `+0x4d9f500(B, slot, source, size)`: `+0x4d9f3e0` **allocates `size` bytes from
  the transient arena**, the object's current bytes are **copied** into it
  (`+0x145f40560`), then the CBV slot object and the 32-byte record are written
  with the address `[0x1475df138] + (cpu_pointer - [0x1475df1b8])` (+ bit 52 =
  stride 16; the second qword is `size >> 4 | 0x2403c00000000`): **an address in
  the arena's GPU address space**: its GPU base `DAT_1475df138` plus the offset
  from its CPU base `DAT_1475df1b8`. `+0x4da8e70` writes the same layout for
  inline uploads (`base + offset`).
- `larp-gpu` decodes that record exactly (`descriptor::constant_of`: the low 47
  bits are the address, the next 15 the size; bit 52 and the stride are
  dropped) as `View::Constant(address, size)`, and its host path finds the
  shadow **by that address** (`shadow::try_find(address)`, "a title GPU address
  inside the buffer is the same offset in its copy"): the emulation treats it as
  a GPU address, a key into its host copy of the arena, never as a CPU pointer.
  `hooks.rs` names the arena's CPU side `transient.pool_base` (title+0x75DF1B8).
  The words of h167/h168 decode as stated (`a2152580 40780001`: address
  0x1a2152580, size code 0x78 << 15 = 240).

So `title_record_view`'s `Constant { address }` is a **GPU address**. The PC path
read it as a CPU address and got memory that is not the arena (a struct of
pointers, small integers: h166 to h168). The CPU wrote the constants at
`cpu_base + (address - gpu_base)`.

**The fix** (`chain.rs` `Arena`, `sky.rs`): the arena's two bases and its size
(pages x page size at `0x75DF1C8` and `0x75DF1CC`) are read from the image; a
constant view's address inside `[gpu_base, gpu_base + size)` becomes the CPU
address `cpu_base + (address - gpu_base)`; outside it, it is read as it is. The
recorded regions, snapshots, the copy at the run and the verification use the
translated address (the tracer's spans stay in GPU addresses, as the views it
compares them with). If the two bases are equal the translation is the identity
and the junk is something else (the dump says).

**In the next run** (`LARP_PC_SKY_CHECK=1`): after the chain dump, a block `-- the
arena the constant views' addresses are in --`: the arena's raw globals (GPU
base, CPU base, pages, page size, size field) and for b10 and b11 whether the
view address is in the arena, the CPU address, the first 16 words and floats there
and, for b10, the plausibility verdict. Expected if this is the cause: plausible
floats for b10 (radii at +32 and +80) and `pc sky submit check` saying `b10
plausible: yes`. If the bases are equal and the bytes are still junk, the next
suspects are the page/size (printed) and that the copy into the arena happens
later than the publish (the verification says whether the bytes changed).

Not changed: the engine's path, the emulation, any translation file.
`cargo test -p hustler-pc`: 63 tests (`a_constant_view_in_the_arena_maps_to_its_cpu_pointer`).

### M-B3 session 5: where the constants really are (h169 and the copy-path tracer)

**h169**: the arena's two bases are equal (0x50880000, 216 pages of 128 KiB), so the
session-4 translation is the identity; b10 and b11 (0x1a2152580, 0x1a217ed00)
are not in the arena at all. The bytes are still junk and unchanged at the
publish. Also seen in h169: record 5 of the same table is a buffer view of 384
bytes at **0x1a2152670 = b10's address + 240**: b10 is the first 240 bytes of a
sub-allocation, followed directly by that 384-byte buffer.

**Static findings (radare2 on the exe, nothing run).**
- The engine has **no recording-level copy path**. The list is touched in seven
  flush/draw functions only (`ENGINE_RENDER_BACKEND.md` 1.1); a scan of the
  exe for the list-object loads (`[ctx+0x127c8]`, 73 sites) finds no call of
  the list's copy slots (CopyBufferRegion is 0x78; the translator's source
  inventory also names zero sites), and the 96 wrapper methods (the type-0
  vtable at `0x1461ecfc0`) call into the list through slots 0x1a0, 0x1a8 and
  0x1f0 only. So no copy or immediate write is recorded through the list API
  that a detour of an engine function could see. What can write buffer memory
  without the CPU is a **dispatch** (the engine's `CS_Copy*` / fill programs,
  covered by the dispatch tracer), and what writes it with the CPU between
  lists is the submit stream's **callback items** (kind 1 of the 0x50-byte items;
  `+0x2481e90` calls `[item+0x18]->vtable[0](item+0x10)` in stream order).
- The functions that write the constant records and fill the arena (`+0x4da8e70`,
  `+0x4d9f500`, `+0x4d9f3e0`, the CPU-side lock/unlock functions `tex_lock`,
  `tex_unlock`, `gbuf_ring_lock_write`) are the ones the emulation's front end
  already detours (record words begin with its `45495676`, and
  `larp-game/hooks.rs` names them), so a second detour of ours on them would
  fail the loader's entry-byte check; they are not detoured here.
- A buffer object's `+0x18` is its memory and `+0x38` its GPU address; "same
  value on the console", but `larp-gpu`'s `Backing::Handle` says a GPU address
  may answer a handle and not memory. Whether record 17's address is such a
  value is what the ownership dump below is for.

**What the next run adds** (`LARP_PC_SKY_CHECK=1`, after the arena block):
1. `-- who owns the memory of b10 and b11 --`: for the LUT's two constant
   slots, the object the context's CBV slot array holds (`ctx+0x5540+slot*8`),
   its lazy flag and slot storage, its first 0x80 bytes, and for each pointer
   field what the process says of the memory it names (`VirtualQuery`: region,
   allocation base, protection, **type: MEM_MAPPED means a view of a mapping,
   so another address may show the same pages**); for each span the same,
   the 64 bytes before it, and its first 240 / 256 bytes whole.
2. The writer tracer now also logs, for each **writing** dispatch, what it reads
   (its other buffer views and the first source's first 16 words as floats),
   and for the traced frames the **published items**: kind, +8, +0x10, +0x18 and
   the callback function (`title+offset`) of each item of the first 8 batches,
   and a per-period summary `items the engine published: N batches, [kind k
   callback title+X xN, ...]`. If the constants are written by a callback in
   the stream, its function is named there (read it offline).
3. Unchanged: dispatch writers/readers by program hash.

**Not done.** No detour on a copy path (none exists at the list level, and the
CPU-side functions are the emulation's). Item 3 of the request (read the
constants from a found CPU source at the publish) has no source yet; the
arena translation and the publish-time copy stay as they are, and the gate
still refuses on junk.

**Hypotheses the run separates.** (a) MEM_MAPPED with another view of the same
pages: the CPU writes through another address (the allocation base ties the
views). (b) The slot's object/handle names a different CPU pointer than the
record (the ownership lines). (c) A callback in the stream fills it after the
publish (the item summary). (d) A writing dispatch (the tracer, now with its
sources).

`cargo test -p hustler-pc`: 64 tests.

### M-B3 session 6: the slot objects, where the CPU writes (h170)

**h170 object layout** (the engine's buffer object behind a constant slot; the
words of `0x7ff953557c10` for b10 and `0x7ff9533d2dd0` for b11, and `tex_lock`
`+0x145121690`, read with radare2): +0x00 a table pointer into the emulation's
DLL; +0x08 u32 element count (0xf; 0xd6) and +0x0c u16 element size (0x10), their
product the size (240; 3,424: the record's); +0x10 u16 flags; +0x14 u32 offset
(0); **+0x18 the buffer's memory address = the record's address** (b10
0x1a2152580, MEM_PRIVATE, junk); **+0x20 an API object** (nonzero here);
**+0x38 the GPU address** (0x41e29f80 / 0x41e2aa00, MEM_MAPPED, a view based
0x41de0000).

**What the engine's CPU writers use** (`tex_lock`, the buffer path, read from the
disassembly): it takes the buffer object `B = [lock+0x30]`; if `[B+0x20]` is
**zero** the lock pointer is `[B+0x38] + [B+0x14]` (+0x38 is then the CPU
pointer, as on the console); if `[B+0x20]` is **nonzero** it calls that object's
vtable slot 0x40 (`Map(subresource, &{0, size}, &pointer)`) and the lock pointer
is the **mapped pointer** + `[B+0x14]`. So for these objects (+0x20 nonzero)
the CPU writes through the API object's Map, not through +0x38 and not
through +0x18. `larp-gpu`'s `Map` (`resource.rs`) returns the resource's data
pointer (committed memory, the title address for a resource at an address, the
handle for a loaded handle). Which of those it is for these two objects is not
readable from the exe: the next run says.

**What is done** (as asked, widened by the decompile): at the dispatch the slot
object is found through `ctx+0x5540+slot*8` (accepted as the record's owner if
its size, +0x08 x (+0x0c & 0xfff), equals the record's), and **four places** are
recorded for each of b10 and b11, in this order: (1) **object+0x38** (the
request); (2) **the Map of the object at +0x20** and (3) of the object itself,
asked of the layer by `pc_interop::resource_map_address` (a read-only lookup: the
table pointer is compared with the layer's resource table first, then the
resource's data pointer is returned; no call is made on the object; this is the
pointer the title's lock gets, i.e. the memory the CPU writes the constants
into); (4) object+0x18 = the record's address. +0x20's raw value is never read
as data. At the publish the bytes of every place are read; **the first whose
b10 is plausible** is used for both constants (the same kind of place for b11);
once, `pc sky constants: b10 candidate i <kind> at <addr>: first 32 words as
floats [...]; plausible: ...`, the same for b11, and `places tried ...; used:
...`. If none is plausible the gate refuses as before (with
`LARP_PC_SKY_PARAMS=title`, object+0x38 is used regardless).

**title+0x61e0690** (the callback the tracer named for every published item, kind 0) is a vtable: `[0] = 0x1455accc0`, then `0x142474970`, `0x1422106e0`, `0x145eb2130`. Its first entry is a short lock-free routine (a compare-exchange loop on `[rcx+0x10]` that pushes the node it is given onto an intrusive free list): the completion callback that returns the list's recording buffer to a pool after the submit thread has executed it. The same object (`0x101791ca0`) is in every item. It runs after the execute and writes no constants; it does not matter for ordering.

`cargo test -p hustler-pc`: 65 tests (`a_buffer_objects_size_and_candidate_
sources_are_read_from_its_fields`).

### Note (resource layer, step 2)

b10 and b11 are engine buffers (h172: made at frame 0, never locked or aliased), so their bytes arrive with creation or from the GPU. With LARP_PC_RES=1 LARP_PC_RES_INIT=1 hustler-pc keeps PC-owned copies of the initial data the engine creates them with (docs/PC_RESOURCES.md); the chain (sky.rs constants) takes b10/b11 from those copies ahead of the other candidates, still behind the plausibility gate.

### Session 7: the inputs dump and the CPU evaluator

**The gate changed.** The radii test (`chain::plausible_b10`) was a guess about which words matter; it is now only a logged remark. Check mode (`LARP_PC_SKY_CHECK`) is never gated: both paths run and the comparison is the safety. PC mode (`LARP_PC_SKY`) refuses a run only if a word the two shaders read from b10 (`chain::B10_READS`: `sky_lut.hlsl` +16, +20, +32, +80, +208, +212; `sky_transmittance.hlsl` +32..+144) is NaN or infinity (`chain::shader_reads_ok`); turn PC mode on only after a check run reports equal texels.

**Step 1: `LARP_PC_SKY_INPUTS=<folder>`** (with `LARP_PC_SKY_CHECK=1`). Every check run keeps the inputs it bound (b10, b11, raw as the pass copied them, the texture the LUT sampled, copied out inside the run's own list; in the chain also the engine's record-12 texture, read just before). At the next run, when the engine's LUT of the previous run can be read and is not all zero (after 120 tries it is written anyway), these files are written once, then nothing more is captured: `b10.bin` (240 B), `b11.bin` (3,424 B), `raw.bin` (2,044 B), `tex.bin` (the texture as bound: our ring slot in the chain, the engine's host texture otherwise; R10G10B10A2 words, tightly packed row by row, 256 x 4 bytes a row), `tex_engine.bin` (the engine's record-12 texture at the run; chain only), `engine_lut.bin` and `ours_lut.bin` (16 words each: the engine's texels and the PC pass's, both from the same run), `inputs.json` (run, chain, groups, root constant (group base 0), title address and view size of each record, each texture's width, height, DXGI format, original row pitch and pitch in the file, the sampler). The bytes are those of `titlemem::copy`, which already reads armed guard pages through the catcher; log line `pc sky inputs:`.

**Step 2: `python tools/sky_lut_eval.py <folder> [--trace <thread>]`** evaluates `sky_lut.hlsl` main for the 16 threads (float32 after every operation, fused mad, byte-address loads that read 0 past the end, `WaveActiveAnyTrue` over the 16 lanes, linear-clamp and point samplers, R10G10B10A2 encode) on every texture present (`tex`, `tex_engine`), prints the values the shader reads, the texture's range, a summary line per texture x sampler (exact texels, worst difference in 10-bit steps) and the 16-texel table of the best against `engine_lut.bin` and `ours_lut.bin`. `--selftest` runs it on synthetic inputs.

Reading it: (1) the CPU result on `b10.bin` equals `ours_lut.bin` (zeros) and differs from the engine's: the bound bytes are the cause (the shader reads +20 as the sun's angular size, +32 and +80 as radii, +212 as a multiplier, all of which are 0 or denormal in the creation data); (2) it equals the engine's: the shader and its inputs are right and the PC path binds or samples wrongly; (3) `tex.bin` all zero: the chain's ring (our `CS_Transmittance` from the same b10) makes the LUT 0 by itself; try `tex_engine`. No bug was found in the shader or the bindings by reading them against the rebuilt program (root parameter order, t0/t1/t2 = records 17/18/3, byte offsets, output format). The \gpu 0x...45495676\ seen in h172 was the emulation's record handle, not an address.
