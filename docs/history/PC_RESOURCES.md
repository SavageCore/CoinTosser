# PC engine resource layer, stage (a): the PC renderer owns the hooks (shadow)

Plan: `WORK\ref\clean\native\ENGINE_RESOURCE_LAYER.md` section 4, stage (a). Code:
`crates/hustler-pc/src/res.rs`. Build: `game_scarlett_master.exe` 1.0.2.1. RVAs are
image offsets. Off unless `LARP_PC_RES=1`: with it off the emulation's hooks are
installed exactly as before.

## What is owned now

The PC renderer's functions are the engine-level hooks of five title functions:

| function | RVA | emulation's own | how the emulation installs it |
|---|---|---|---|
| `gbuf_create_resource(buf, init)` | +0x6dc20 | `pieces.rs` `create` | `larp_loader::replace` |
| `tex_lock(lock)` | +0x5121690 | `pieces.rs` `lock` | `replace` |
| `tex_unlock(lock)` | +0x4e8abe0 | `hooks.rs` `tex_unlocking` | `detour` (original in `TEX_UNLOCK`) |
| `gbuf_release(buffer)` | table `buffer_release` | `hooks.rs` `buffer_released` | `detour` (original in `BUFFER_RELEASE`) |
| `gbuf_uav_alias_slot_create_q(slot, key, source)` | +0x6eb570 | `pieces.rs` `uav_alias` | `replace` |

(`gbuf_release_parts`, the memory free, and the ring fill stay the emulation's: the
books are keyed by the buffer object and its release hook is enough.)

**How the emulation is called underneath.** The loader refuses two detours on one
function, so there is one. `hustler_pc::res::hook(which, emulation_fn, base)`
returns the address the emulation passes to the loader as the hook: with
`LARP_PC_RES` off, `emulation_fn` itself; with it on, hustler-pc's own function for
`which`, after storing `emulation_fn`. Each hustler-pc hook reads the engine's
arguments, calls the emulation's function (the same signature, called as the title
would), reads what it left, and records. For the two detours the emulation's hook
still calls the original through the trampoline the loader stored in its own static,
so the chain is: title -> hustler-pc hook -> emulation's hook -> the engine's own
code. Nothing the title or the card sees changes. No title memory is written, no
resource is made, mapped or submitted by this module.

**The only emulation-side edit** (5 call sites, 2 files, no logic): the hook address
passed to the loader is wrapped in `hustler_pc::res::hook(..., base)`:
- `apps/larp/src/pieces.rs` `install`: the `create`, `lock` and `uav_alias` entries of
  `replacements`.
- `apps/larp/src/hooks.rs` `wcheap_final`: the `tex_unlocking` entry of `detours`, and
  `let hook = ... buffer_released` before the release detour.

The emulation's functions stay private; only their addresses are handed over. If
the emulation's own installation refuses (table missing, entry bytes differ), the
hustler-pc hook is installed nowhere and never runs (the "is owned" log line may
still print: it is written when `hook` is asked).

## The books (`Registry`, plain data, unit tested)

Every buffer the creator makes (return value non-zero) is registered:
object, size (count x stride), bind, memory flags (cpu_kind, gpu_kind, owned bit),
CPU address (+0x18), GPU address (+0x38; for a constant view, +0x38 is the record,
so the GPU address is the record's first qword & 0x7fffffffffff: the console form and
the emulation's record both carry the address there, `larp-gpu`
`descriptor::constant_of`), whether an API resource exists (+0x20), kind
(Constant / Placed / Buffer), memory kind (Allocated / Borrowed over `init[2]` /
None), creator (the title's call site, as an RVA, from the return address at the hook:
the hooks are entered by a jump, so `RtlCaptureStackBackTrace` gives the caller),
frame and generation. Two address maps keyed by `(base, object)` (CPU and GPU) answer
`resolve(address, len)` -> object, offset, whether the whole range is inside; aliases
share a base, so lookups scan up to 64 neighbours below the address. An object made
again replaces its old intervals; a release removes them (the entry stays, dead).

Counted: locks (failed; on objects not registered, e.g. textures), unlocks (with no
pointer; unregistered), aliases (failed), releases (of unknown objects), creator
failures, and per creator / locker call site.

## What is logged (target `pc res`, at info)

- Install: `pc res: <function> is owned by the PC renderer; the emulation's own
  function (<addr>) is called underneath`.
- **Flagged buffers**: the sky tracer's two spans (records 17 and 18: b10, b11) are
  handed to `res::sky_spans` when `sky.rs` stage 1 runs (first LUT dispatch, needs
  `LARP_PC_SKY(_CHECK)=1` or `LARP_PC_SKYLUT(_CHECK)=1`). A buffer whose GPU or CPU
  address equals a span's start is flagged `exact`; one that contains the span
  `inside`; an alias over a flagged buffer is flagged too. Buffers made before the
  spans are known are flagged then (`found in the books: object ... created by ...`);
  if none matches, one line says so with the buffer count (which settles "the memory
  is not an engine buffer at all"). For a flagged buffer, up to 60 lines: creation
  (fields above), each lock (pointer, how far from +0x18, offset, size, mode, caller
  RVA), each unlock (**the first 16 words at the lock's pointer read after the
  unlock, as hex and as floats**), each alias (source and alias objects), the release.
  `LARP_PC_RES_WATCH=1a2152580,1a217ed00` (hex) flags those addresses from the very
  start, so the creation and every early lock are logged even before the spans exist
  (b10/b11 are made at init; the h167-h170 addresses).
- **Every 300 frames** (frame = one LUT dispatch, counted by `sky.rs`; with no sky
  switch the line comes every 5 seconds, marked `(no frame source: seconds)`):
  `pc res: frame N: buffers registered R, live L, released X (unknown U), creates
  failed F; locks K (failed, on unregistered objects), unlocks (no pointer,
  unregistered); aliases A (failed); address map C cpu / G gpu intervals; sky tracer
  views decoded T: found, partly, not found`. The views are the constant and buffer
  records the sky dispatch tracer decodes (`chain.rs` `Tracer::dispatch`, which runs
  for two frames after the first LUT dispatch), each looked up in the map; the first 20
  not found (and each partial) are logged by address.

## How to test

1. `cargo test -p hustler-pc` (74 tests; 9 new in `res.rs`: map by both addresses,
   release, aliases sharing an address, lock/unlock counts, sky flagging, late spans,
   the tracer's views, an object made again, kinds, the off switch);
   `cargo check -p larp`. (`capture::...the_six_calls...` is order-dependent on a
   static and failed once when run alone; unrelated to this change.)
2. In the street scene (the owner runs it): `LARP_PC_RES=1 LARP_PC_SKY_CHECK=1`, plus
   `LARP_PC_RES_WATCH=1a2152580,1a217ed00` for the early history. Read, in order:
   the five `is owned` lines (all five must appear; a missing one means the
   emulation's installation refused it); the periodic `pc res: frame ...` line (R vs
   X + L: created = released + live; "not found" views should be 0); the
   `b10 (record 17)` / `b11 (record 18)` lines: creation (kind, memory, cpu vs gpu),
   locks and unlocks. **Answers of the run** (plan section 6, U1): never locked
   (`locks 0` on b10/b11) -> GPU-written constants (alias UAV producers); locked at a
   pointer other than +0x18 -> the lock's pointer is the source; first 16 words
   plausible after the unlock -> read them there. Rendering must look as without the
   switch; a frame-time difference is the cost of the books (about two lookups per
   lock under one mutex plus a stack-walk of one frame).

## Stage (a) run h172 and step 2: initial data owned by the PC renderer

**What h172 showed** (`WORK\ref\clean\native\res_stage_a_h172.txt`): all five hooks
owned, no crash, picture unchanged. b10 (object 0x7ff953557c10, 240 B) and b11
(0x7ff9533d2dd0, 3,424 B) are in the books, created at frame 0 by title+0xb694cf,
Constant, Allocated, bind 0x104; **no lock, unlock or alias** on either. So their
bytes can only arrive with the creation (initial data) or from the GPU.

**The "gpu 0x258045495676" was a wrong decode.** The record at +0x38 of a constant
view is the *emulation's handle*, not an address: its first dword is the tag
0x45495676 ("EIVv") and the dword above it an id (0x2580, 0x6d00 here). The decode
(`record_address`) now returns "no address" for the tag and uses the CPU address
(+0x18, which h169-h171 showed equal to the address the tracer decodes from the
table record) as the GPU address, and says so in the log line. The first four qwords
of every constant view's record are printed in its creation line (`record words
[...]`), for flagged buffers.

**Initial data** (`rage_buffer_init_data`: +0 source, +8 bytes, +0x10 memory to place
the buffer at; pieces.rs `create_buffer`, plan 1.1). The creator hook reads it
before the emulation's call. Every creation line (flagged buffers) now says whether
initial data was given, how many bytes, its **first 16 words as floats**, and, for a
constant view, whether the memory after the creation starts with it.

**`LARP_PC_RES_INIT`** (needs `LARP_PC_RES=1`; default off):
- `1`: a PC-owned copy of the initial data for every buffer with a constant view
  (bind bit 2) that was made with initial data.
- `all`: for every buffer made with initial data (caps: 100,000 buffers, 256 MB;
  refusals counted in the periodic line).
The copy is a `Vec<u8>` (padded with zeros to the buffer's size rounded to 16),
kept in the address map entry of its engine object, so it is found by the engine
object, by its CPU address or by its GPU address. It is put on the **host device**
(upload heap, `respool.rs`: 4 MiB blocks, 256-byte aligned bump slots, a block is
dropped when its last slot goes) at creation for constant views if the device exists
yet, else the first time a pass asks (`pc_buffer`). Upload heap, not default: the
data is small, written once and read by passes; a default-heap copy needs a copy
queue that stage (a) does not have. It is freed when the engine releases the buffer
(`gbuf_release` hook) or makes the object again. GPU-use fencing against that free
is the caller's (stage (b)); the sky chain copies the bytes and does not hold the
address.

**Lookup for hustler-pc passes** (`res.rs`, all `None` when the switch is off or
nothing was copied): `pc_buffer(object) -> PcBuffer { object, size, gpu_va:
Option<u64> }`, `pc_buffer_at(engine address, len) -> (PcBuffer, offset)`,
`pc_bytes(object)`, `pc_range(engine address, len)`.

**The sky chain** (`sky.rs` `constants`): at the LUT dispatch the two PC-owned copies
are found by the slot object (`ctx+0x5540+slot*8`), else by the record's address,
and carried in `Pending.pc`. When the pass runs, if both exist they come **ahead of
every other candidate**; the first time, their first 32 words as floats and the
plausibility verdict are logged (`pc sky constants: PC-owned initial data: ...`).
The gate is kept: they are used only if b10 is plausible (`chain::plausible_b10`) or
`LARP_PC_SKY_PARAMS=title`; otherwise the old candidates and the gate follow.

**How to test (step 2).** `cargo test -p hustler-pc` (82 tests: the init switch and
what it copies, the record decode, the copy following its object, the creation line
with and without initial data, the pool). In the street scene:
`LARP_PC_RES=1 LARP_PC_RES_INIT=1 LARP_PC_RES_WATCH=1a2152580,1a217ed00
LARP_PC_SKY_CHECK=1`. Read the b10/b11 creation lines: `initial data given: N bytes,
first 16 words as floats [...]` and `the memory after the creation starts with it`;
the `pc sky constants: PC-owned initial data` line: if b10 is **plausible** the chain
runs on these bytes; if it is junk, the creation data itself is junk and the real
constants are written by the GPU (alias UAV producers, plan section 7) and the next
work item is that producer.

## Step 3 (after h173): who writes b10 and b11 if no lock does (`catch.rs`)

**h173 showed**: b10 and b11 are made with initial data, but that data is the "junk"
words; the engine's LUT is right, so the GPU sees other bytes later; no `tex_lock`,
`tex_unlock` or alias touched them. Two hypotheses: (1) the engine writes the sky
constants each frame through the API resource's Map pointer (object +0x20, vtable
slot 0x40) without `tex_lock`, into memory the emulation's Map hands out; (2) a GPU
program writes them (alias UAV). This step makes (1) observable and settles it with
one run.

**`LARP_PC_RES_CATCH=1`** (needs `LARP_PC_RES=1`; off: nothing is installed, no
handler is registered). For every watched buffer (`LARP_PC_RES_WATCH` addresses, or
the sky tracer's b10/b11 spans) the places its bytes can be written through are
guarded with `PAGE_GUARD`: the pointer the emulation's Map returns for the object
(`resource_map_address`, read-only lookup), the same for the API resource at +0x20,
and the title's +0x18; the pages are armed at creation (watch addresses) or when the
spans arrive (sky stage 1), once per object. Log: `pc res: CATCH armed b10 (record
17): object ..., 240 bytes: <page> guarded (place 0); ...` (a place with no pointer,
or a page that is not committed readable memory, says so).

The vectored handler (first in the chain, `AddVectoredExceptionHandler(1, ..)`,
registered at the first arming) takes only (a) `STATUS_GUARD_PAGE_VIOLATION` on an
armed page and (b) the `EXCEPTION_SINGLE_STEP` it requested itself (a per-thread
pending list); everything else is passed on (`EXCEPTION_CONTINUE_SEARCH`), including
the emulation's own access-violation handlers (a page that is also read-only because
of the emulation's write watch works: the guard fires first, the instruction is
retried with the trap flag set, the emulation's handler opens its block, the step
puts our guard back). In the handler: no allocation, no lock, no logging. A hit is
written to a fixed 64-slot ring with: read or write (and whether the write is inside
the watched bytes or elsewhere in the page), the faulting RIP, **three return
addresses** (unwound from the exception's context with `RtlVirtualUnwind`, stack
bounds from the TEB), the address, the instruction's first 8 bytes and its **access
size** where decodable (`access_size`: mov, movs/movaps/movups/movdqa/movdqu, movq/
movd, movnti, VEX forms; else "unknown"). `drain` (at the frame tick, also from
`res::frame`) writes them: `pc res: CATCH WRITE into b10 (record 17) at +16 through
the Map pointer of its API resource (+0x20): address ..., access size 16 bytes, rip
title+0x..., returns [title+0x... ...], instruction bytes ..., thread ...`.

Caps: 40 writes into the watched bytes, 3,000 faults of any kind; then the guards are
removed (`guards removed (cap reached)`) while the handler goes on consuming
violations already in flight. Reads of a guarded page also fault (a guard cannot tell
reads from writes in advance): the first 6 reads and the first 8 writes elsewhere in
the page are recorded, the rest counted. A page whose guard flag someone else's
`VirtualProtect` dropped is guarded again at each frame tick and counted (`guard flag
lost`). The status line `pc res: CATCH: N pages and M ranges armed; faults F (reads,
writes into the watched bytes, writes elsewhere in an armed page), steps re-armed,
guard flag lost` comes with the 300-frame line.

**How to read the run.** WRITE lines into b10/b11: the RIP and returns name the
engine function that writes the constants (read its decompile next); the place tag
says whether it wrote through the object's Map pointer, the API resource's, or
+0x18. Zero writes with reads present and `guard flag lost` zero: nothing on the CPU
writes these pages, hypothesis (2) (GPU producer) stands. A large `guard flag lost`
means the emulation re-protects the pages (its write watch): then compare with the
probe below.

**Probe** (always with `LARP_PC_RES=1` once spans exist; independent of the catch):
once at the LUT dispatch and once at the publish, for each flagged buffer, the 64
bytes at each place (Map of the object, Map of its API resource, +0x18) as words and
floats, with "EQUAL to / DIFFERENT from the initial data". `pc res: probe at the LUT
dispatch: b10 (record 17) Map of the object 0x...: 64 bytes as words [...] as floats
[...]; EQUAL to the initial data`. A difference between the two stages or from the
initial data shows that something wrote the bytes in between.

**Tests.** `cargo test -p hustler-pc`: 86 (`catch.rs`: store sizes, the hit line, the
handler passing on what is not its own, the switch off arming nothing). The handler
itself never ran in a test (it needs a guarded page and a fault; its first run is the
street scene). Added dependency: `windows-sys` (already in the lock) for the exception
types.
## Step 4 (after h174): the writer tracer sees graphics draws, root views and aliases

**h174 showed** (`res_catch_h174.txt`): no write into b10's or b11's bytes by the CPU
(only zeroing stores elsewhere in the same page, title+0x54b6cd0/+0x54b6cd8, and reads
by our own exe: the emulation mirroring the page). The probes said "no pointer / not
readable" because the pages were guarded at that moment. So a GPU program overwrites
them, and the compute-only writer tracer found only readers.

**Probe and the guard.** The probe now takes the catch guard off the pages it reads and
puts it back (`catch::unguarded`), so it shows bytes; and `titlemem::readable` no longer
refuses a page whose guard flag is the catch diagnostic's own (an access to it is taken
by the handler and goes on), so the sky chain's own reads do not fail while a page is
armed. The catch status line (`pc res: CATCH: N pages and M ranges armed; faults ...;
guard flag lost ...`) is now also printed with each probe and every 60 frames, not only
at 300.

**Graphics draws** (`chain.rs` `Tracer::draw`, `sky.rs` `draw_flush`). With the chain
on (`LARP_PC_SKY(_CHECK)=1`) the engine's graphics root flush `+0x32130(ctx, mask)` is
detoured (same eight-byte entry as the dispatch; the emulation does not hook it; log
`pc skylut: the graphics root flush at title+0x32130 is detoured`). It is the function
every draw with root state passes before its draw (`GCTX_AND_MB.md` 5.3): the hook runs
before the engine's, and only while the tracer looks (two frames after the first LUT
dispatch, one atomic load otherwise; `try_lock` of the module state, so it never waits
on the pass). For each call:
- the root layout (`ctx+0x12328`): per table t in 0..4 with a used slot (byte at
  root+0x50+t not 0xff), layout object at root+0x30+8t; only tables whose layout has
  unordered views are looked at (counts[1] != 0); the table is the prebuilt one
  (`ctx+0x32160+8t`) or the engine's own fill into scratch (as the compute tracer);
- each unordered record is decoded (`title_record_view`: a buffer view's address and
  range) and compared with **all the places of the watched buffers** (below);
- the root views: group A (start byte root+0x58, count +0x59, addresses `ctx+0xda40`)
  and group B (+0x5a, +0x5b, `ctx+0xda80`): any address inside a watched range is
  logged (the graphics array is not known to be SRV/CBV or UAV: both are reported);
- the program is named by its stages' hashes (`ctx+0x12330` is read as a program record
  whose +0x120 is the pipeline object, as for compute and as the chain dump reads the
  graphics record 64; if that is wrong the line says `record 0x...` or no names), and
  the **title call sites** (three frames above the hook, RVAs) are in the line:
  `pc skylut writer: DRAW WRITES program vertex <h>, pixel <h>: table 1 Unordered slot
  s record r meets b10 (record 17) at +0 for 240 bytes; called from [0x... 0x... 0x...]`
  and `... ROOT VIEW group A slot s address ... is inside b10 ... at +o`.
  Cap 60,000 draws per period (`graphics draws looked at (N past the cap)` in the
  period summary).

**Compute dispatches too.** The old tracer matched unordered buffer views of the
dispatch's four tables by the record's address only. It now also uses the extra places
and checks the compute root views (`ctx+0xdac0` / `+0xdb00`, program record +0x110
to +0x113).

**Places and aliases.** `res::extra_spans` adds, for every flagged buffer, its CPU and
GPU address (when they differ from the record's address), the Map pointers of the
object and of its API resource, and the same addresses of every live buffer that is an
**alias** of a flagged one (`gbuf_uav_alias_slot_create_q` over b10/b11, found by the
alias hook: `alias_of`). A UAV view of an alias made at the source's piece address or
Map pointer is then matched even if it is not the record's address. Refreshed at each
period start.

**How to read the next run.** A `DRAW WRITES` / `ROOT VIEW` / `WRITES` line names the
program, the table and record, which place of which buffer it meets, and the engine
call sites; the program's hash then goes to the rebuilt-HLSL folder. If nothing writes in
two traced frames, the writer is not a draw or dispatch that binds these addresses in
those frames: then look at the period summary (draws looked at; extra places watched)
and at the probe lines (bytes at the Map pointers at the LUT dispatch and at the
publish, with the guard off) for a difference from the initial data.

Tests: 89 (`cargo test -p hustler-pc`): root views in and out of a span (and not twice),
the extra places and aliases, the graphics flush's entry bytes. The draw hook and the
handler have never run.
## Step 5 (h175 crash): what the assert is, and what the hooks no longer do

**The crash.** `unhandled exception 0x80000003 at image+0x31f50`, stack `+0x31f50 <-
+0x4e319db <- +0x4e311fe <- +0x4d5a53 <- hustler.exe+0x97e7d <- +0x12224f <- ... render
phase`. Read from the exe (radare2, nothing run):
- `+0x31f50` is an `int3` right after `call +0x4b40` in the failure path of a
  **lock-free pool allocator** (`+0x31e30`, the function `+0x4e319c0` calls with size
  0x7fc, class 4; tables at 0x1477ae1d0..0x1477ae4c8, class = r12): when the CAS loop
  finds the pool full it checks a counter against the thread's block (`[tls]+4`),
  waits (`+0x55db8cc`), and on the unchanged path calls the fatal/assert function and
  `int3`. On the console the `int3` is a debug break and the code retries after it
  (`+0x31f51`: `call +0x4d9dab0; jmp` back to the loop); on PC with no debugger it is an
  unhandled breakpoint. So: **the pool of 0x7fc-byte blocks ran out** and could not
  be reclaimed in time. 0x7fc = 2,044 is also the element size of the sky frame
  structure (record 3), but this pool is the global-table block pool.
- `+0x4d5a53` is in `+0x4d5880`, one of the two **global-table bind functions the
  emulation already detours** (`larp-game` `global_tables.binds[0]`); `hustler.exe+
  0x97e7d` is the emulation's hook of it (`hooks.rs`), not ours. The function copies the
  frame's global tables (62 blocks of 2,044 bytes at 0x148fcaec0) into freshly allocated
  pool blocks (`+0x4e310f0`). None of our hooks is on this stack.

**What could make that pool run dry** (hypotheses, none proved): (a) the engine's
reclaim of these blocks is tied to its own frame/fence progress, so anything that slows
the thread that reclaims, or lets the producer run ahead, makes it run dry (the crash
is only seen with our hooks, 2 of 2 in h175, 1 of 6 in h169-h174); (b) **our tracers
called the engine's table fill** (`+0x4d9efd0`) into scratch memory for every
unprebuilt table of every traced dispatch and (new in h175) every traced draw. That fill
runs the engine's lazy resolvers: it allocates transient-arena memory and clears the
lazy flags of the slots it resolves, i.e. it changes engine state (and makes the draw
use constants resolved at our time, not at the draw's). That is the one place the tracers
touched engine allocators.

**Changes.**
1. **No engine fill in the tracers.** `chain.rs`: a table the engine prebuilt is read as
   it is; otherwise only the unordered group is read, straight from the slot objects
   (`uav_record`: `ctx+0x39c0[slot]`, record pointer at +0x18, `GCTX_AND_MB.md` 1.4)
   with no call into the engine. Shader and constant views of a table the engine did
   not prebuild are no longer listed (only writers matter). The LUT pass itself
   (`try_pass`, the chain dump) still calls the fill, once per frame, for records 17 and
   18: that needs the resolved constant views.
2. **The graphics root flush hook is a transparent thunk** (`sky.rs` `draw_flush`, a
   naked function). With the tracer off (all frames but two) it is `cmp byte ptr [ON],
   0; je original; jmp [original]`: no call, no frame, registers, flags, stack and return
   address exactly as the engine's caller left them. With the tracer on it saves rax,
   rcx, rdx, r8 to r11, the flags and **ymm0 to ymm15 whole**, calls the Rust
   `draw_flush_pre(ctx, mask, return address)` at a 16-byte-aligned stack with shadow
   space, restores, and jumps (not calls) to the engine's function. Unit test
   `the_flush_thunk_hands_the_engines_function_the_callers_registers_and_result`
   (r10/r11, rcx/rdx and the result, on and off). The Rust version it replaces called the
   original as a normal function: any caller that kept a value in a volatile register
   across the call (what an interprocedural register allocator does for functions it
   knows) would be disturbed. The call site shown is now one return address, not three
   (no unwind data for a naked thunk).
3. **`try_lock` on title threads** in the dispatch and publish tracer sections (they
   used a blocking lock, which a title thread would hold while the LUT pass
   waits for the GPU).
4. No branch in the exe targets bytes 1 to 7 of the entry of `+0x32130`, `+0x32520`,
   `+0x56a20` or `+0x1f6330` (scanned all call/jmp/jcc rel32), so the eight displaced
   bytes of each detour can not be entered half way.

**Audit of the other detours** (read, not run): `dispatch`, `publish`, `step` (water),
the five res hooks: Rust `extern "system"` functions that preserve rbx rbp rdi rsi
r12-r15 and xmm6-15 (compiler guarantee), keep the 16-byte alignment and shadow space the
ABI gives, call the original with the exact arguments and return its result (void
for dispatch/publish/step, the byte-result `u64` for create/lock/alias, `rax` passed back
for unlock/release), do not touch TLS, last error or MXCSR (no float-mode change; the
catch handler changes the trap flag only for one instruction), and catch panics. What
they do **not** guarantee is the register state a caller kept in volatile registers
(rax, rcx-rdx, r8-r11, xmm0-5, ymm uppers) across the call; the dispatch hook (352
callers) and the replacements the emulation already makes behave under that, the flush
is the new one and now has the thunk. Remaining blocking uses on title threads: the
registry mutex of `res.rs` (a short critical section; the device block creation of
`LARP_PC_RES_INIT=1` runs under it, once per constant view), `tracing` writes, and
`RtlCaptureStackBackTrace` per hook call.

**If it still crashes** with the thunk and no fills: bisect by switch, in this order
(each is independent): `LARP_PC_RES_CATCH` off; `LARP_PC_RES_INIT` off; `LARP_PC_RES`
off (sky only); `LARP_PC_SKY_CHECK` off. The pool is the engine's; the emulation's
global-table hook is on the stack, so a run with only the emulation (no hustler-pc
switch) for the same scene is the baseline.
## State at hand-off

Written, compiling, unit-tested (91 tests); steps 2 to 5 never run. Not done by design
(later stages): the engine is still handed the emulation's memory (stage (b)); view
records and the table fill are untouched (stage (c)); allocator objects and the
transient arena are not hooked; textures are not registered. Files: `crates/hustler-pc/`
`src/res.rs`, `respool.rs`, `catch.rs`, `chain.rs`, `sky.rs`, `titlemem.rs`, `lib.rs`,
`Cargo.toml`; `apps/larp/src/pieces.rs`, `hooks.rs` (the five hook addresses wrapped in
`res::hook`, unchanged since stage (a)); `docs/PC_RESOURCES.md`, `docs/PC_SKYLUT.md`.