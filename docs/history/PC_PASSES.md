# PC passes P1 and P2 (native compute passes found by the survey)

Two compute passes of the engine that the PC renderer (`crates/hustler-pc`) runs itself, found by
`LARP_PC_SURVEY` (`WORK\ref\clean\native\pc_survey_h178.txt`) as the passes whose inputs are all visible
without the emulation. Same design as the sky LUT (`docs/PC_SKYLUT.md`): a detour of the engine's dispatch
function found by program, our HLSL compiled to signed DXIL with its own root signature, the PC list run at
the engine's publish, a check mode that compares a frame later. Off by default; with the switches off
nothing is installed. Code: `crates/hustler-pc/src/passes.rs` (hooks, recording, running, check),
`passespc.rs` (Direct3D 12), `shaders/p1_batch_init.{hlsl,dxil}`, `shaders/p2_disturbers.{hlsl,dxil}`;
tests that tie the shaders to their sources: `passes_source.rs`, `passes_program.rs`.

Build: `game_scarlett_master.exe` 1.0.2.1 (`title.rs` `BUILD`). RVAs are image offsets.

## HARD BOUNDARY

The `larp-*` crates are an Xbox emulation. **Nothing here is routed through, tunes or extends** `list/thin.rs`,
`heapfeed*`, `apps/larp/src/heap_events.rs`, `shadow.rs`, `descriptor/host.rs` or the old binder; the passes
make no list, bind, barrier or submit on the emulation's behalf, and use no shader the emulation translated.
The translator (`crates/larp-shader`) is used **offline only**, in tests, to read the saved console programs
(`passes_program.rs`). The read-only interop with the emulation is listed in "Interop" below (it is the same
kind as the sky pass's; no new function).

## Switches

| Switch | Meaning |
|---|---|
| `LARP_PC_P1=1` | P1: the PC list makes the dispatch; the engine's is not made. |
| `LARP_PC_P1_CHECK=1` | P1: our pass runs into a buffer of ours and the shape of the result is logged; no comparison with the engine. |
| `LARP_PC_P2=1`, `LARP_PC_P2_CHECK=1` | The same for P2. |

(`_CHECK` wins if both are set for a pass, as in the other modules.) The two passes are independent. They
**can now be combined with `LARP_PC_SKYLUT*`, `LARP_PC_SKY*` and `LARP_PC_SURVEY`**: the dispatch functions and the
graphics root flush have one detour each with subscribers (`dispatch_hub.rs`, `docs/PC_PASS_PIPELINE.md`; the earlier
"one detour per function" exclusion is gone). `LARP_PC_RES` is independent and may be on. `LARP_PC_PASSES=all|list`
sets the modes too (`docs/PC_PASS_PIPELINE.md`). (M-A, `docs/PC_SUBMISSION.md`:
the publish `+0x1f6330` is no longer a detour of its own here: `passes.rs` and `sky.rs` subscribe to the shared hub
`submit_hub.rs`, so `LARP_PC_SUBMIT_SHADOW=1` may run beside either. The dispatch exclusion above stays.)

## Log lines (targets `pc p1`, `pc p2`, `pc passes`)

- Install: `pc p1: gctx_dispatch at title+0x56a20 is detoured ...`, `pc p2: cctx_dispatch at title+0x13e340 ...`,
  `pc passes: the engine's publish of command lists at title+0x1f6330 is detoured ...`.
- Once the program is found: `pc pN: the program record 0x... is <hash>: its dispatches are the pass`.
- Once, the setup: `pc pN: set up: our shader <n> bytes with its own root signature; <mode>; ...` with what
  the pass will read and write (P1: view size and address, stride, groups, P2: count, the
  disturbers view, texture size and format, the constants' address and first words). A refusal is
  `pc pN: the engine's path stays: <why>` (permanent for the run; every refusal names what it could not
  find, resolve or run).
- Every 5 seconds, per pass (a counter line, so a run shows where it stops): `pc pN: dispatches seen D
  (programs asked about A, program not made yet W), of this program S, recorded R, run X, engine's dispatch
  skipped K, left to the engine E, late L, views not resolved yet V`, then the title-memory copy counters.
  Reading it: `S 0` with `A > 0`: the program does not run in this scene (or the identification is wrong);
  `S > 0`, `R 0`: refused (see the refusal line) or the views were lazy (`V`); `R > 0`, `X 0`: the lists never
  showed at the publish (`L`); `K > 0`: PC mode skipped the engine's dispatch.
- Check, every 300 compared runs:
- `pc p1 check N: our result: ...` (first three runs; a shape, not a comparison).
- P2: `pc p2: the constants changed between the dispatch and the publish ...` (up to 3 times; the publish's
  bytes are the ones used).

## The seam

`gctx_dispatch` (+0x56a20) for P1 and `cctx_dispatch` (+0x13e340) for P2 are detoured (the same eight
whole-push entries as the sky and the survey). Each dispatch costs a read of the context's program record,
its pipeline pointer and a thread-local lookup; only a program the emulation names `9146291b38ea9ce1` (gctx) or
`1a61a99e8379f7d6` (cctx) (`pc_interop::program_hash`, no translation; cached per thread by program record and
pipeline) goes on. For such a dispatch:

1. **Recorded** (`Global::record_p1` / `record_p2`), with no call into the engine (no table fill: the step-5
   lesson of `docs/PC_RESOURCES.md`):
   - the program record's layouts and user slots (`P+0xe8`, `P+0x108`) find the table that holds the pass's
     records (`find_table`); the 32-byte record of each is the prebuilt table's (`ctx+0x32160` gctx,
     `ctx+0x31ce0` cctx) or the slot object's (`survey::slot_record`, read-only);
   - the one root constant dword at `ctx+0x475a0` (the program's count at `P+0x10f` must be 1);
   - views through `pc_interop::title_record_view`; the list the dispatch is recorded into
     (`ctx+0x127c8` gctx, `ctx+0x12348` cctx).
   A slot whose lazy flag is set (its record exists only after the engine's resolver) is refused for this
   dispatch (counted `views not resolved yet`; the engine's dispatch is made). **Check mode makes the engine's
   dispatch first and records after it**, when the engine's flush has resolved them.
2. **Run at the publish** (`publish` detour, +0x1f6330, the producer of the submit ring; same 0x50-byte items
   as `sky.rs`): the pass waits for the batch that holds its list; the CPU-written memory (P2's 32 bytes from
   the arena, its disturbers) is **copied then** (`titlemem::copy`), the PC list is run on a compute queue of
   ours and waited for, so the result is in place before the engine's submit thread can pop the batch. A
   list that does not show runs after 8 publishes (`late`). If the publish cannot be detoured the pass runs at
   its dispatch.
3. PC mode: the engine's dispatch is skipped once the pass is recorded (all its views resolved, the PC
   resources made: setup failures are found before anything is skipped).

## P1: `9146291b38ea9ce1` (CS_BatchCullInitArgs)

gctx compute, 16x1x1 groups of 64 threads, 2 calls a frame, no inputs but one root constant dword; one
unordered raw buffer (32,768 bytes in the survey). The console program, as the translator's analysis of the
saved `.cdxil` reads it (pinned by `passes_program.rs`): table of user dword 4 with an unordered view at
record 0 (`u8`), root constant in user dword 5 (`b500`), stored four words `(0, 1, 1, 0)` at byte
`stride * ((group + ud6) * 64 + thread)`. The root constant is the stride (32 in the survey: 1,024 threads
x 32 = 32,768). `ud6`, the group base, is 0 as in the sky pass. What the buffer is for (arguments of later
indirect dispatches, which the survey does not see) was not traced.

Our shader (`shaders/p1_batch_init.hlsl`, `cs_6_0`) is the rebuilt program's one store, with the table
plumbing replaced and one range check added: the console's buffer view ends where its range does and a store
past it is dropped, while a root UAV has no end, so the view's byte count is a root constant and
`if (put + 16u <= view_bytes)` guards the store (`p1_is_the_rebuilt_programs_store_with_a_range_check` pins
both the store and the guard).

| root parameter | binding |
|---|---|
| 0 | 3 constants at `b0`: stride (the console's `ud[1].y`), group base (`ud[1].z`, 0), the console view's byte count |
| 1 | root UAV `u0`: the output, a raw buffer, bound at the view's first byte |

Where it writes: **only a PC-owned resource** (`res.rs`, `LARP_PC_RES=1`: a PC copy of an init-data buffer;
`res::pc_buffer_at(address, len)` gives its GPU address in the host device's upload pool). The console's output
view names the buffer's memory (`title_record_view`: `Buffer { address, bytes }`, a title address). If no PC-owned
resource holds it, PC mode **refuses cleanly**: `pc p1: output buffer has no PC-owned resource yet; waits for the
resource layer to own it` (logged once; the engine's dispatch is made; counted `no_resource`; the pass starts by
itself once the resource layer owns the buffer). The emulation's card copies of title buffers are not looked up,
read or written, in either mode.

Check mode needs no resource: our pass runs into a 4 MiB buffer of ours and the shape of our result is logged
(first three runs): `pc p1 check N: our result: <slots> slots of 4 words at stride <S> bytes (<S/4> words per
stride); first slot [0, 1, 1, 0]; all slots identical: true`. **Nothing is compared with the engine's buffer.**

**Risk once a resource exists.** The engine's consumers must read the PC-owned resource (the resource layer's
stage (b), not done); until then a PC write there is invisible to the emulation's lists. The culling passes also
add to word 0 after this pass writes 0, so a later comparison would see non-zero there.

## P2: `1a61a99e8379f7d6` (CS_DisturbersContribution)

cctx (async compute) dispatch, 64x64x1 groups, 1 call a frame, writes a 512x512 R8G8B8A8_UNORM texture. Each
group is an 8x8 tile (the program flattens it to 64 threads with a lane ticket; `numthreads(64,1,1)`,
`[WaveSize(32)]`). The translator's analysis (pinned by `the_records_are_the_programs_own`): table of user
dword 4 with a structured buffer SRV at record 0 (stride 112: the disturbers), an unordered texture at record
1 (read at the thread's texel: the accumulation so far; the survey calls it an output, the program only
loads it), an unordered texture at record 2 (the output), a constant view at record 3 (32 bytes); a root
constant in user dword 5: the number of disturbers.

**What the survey's "neutral" SRV is.** `neutral` is the survey's class for a null record or a sampler
(`Class::Neutral` from `In::Null` / `In::Sampler`): the table's record 0 held no view, the engine's default
(null) descriptor. A null view reads as zero. With a root constant of 0 the loop never reads it: `ud[1].y ==
0` is the program's first branch and the output is the texture it adds to, texel for texel. The survey does
not carry the root constant's value (only a hash), so whether the count is 0 in the street scene is **not
known**; the PC path handles any count (a null view with a count above 0 is refused, as inconsistent with the
survey). Our null view is a null descriptor (`CreateShaderResourceView(None, ...)`) with a raw-buffer
description.

Our shader (`shaders/p2_disturbers.hlsl`, `cs_6_6`: the program uses `[WaveSize(32)]`) is the rebuilt program
**line for line** (`p2_math_is_the_rebuilt_programs_line_for_line` reads the rebuilt file, maps the six
plumbing expressions to our bindings, and requires every other line, about 340, to be identical; skips if
that file is not on the machine). Our additions are the declarations (`Raw`/`make_raw` with base 0, `held`,
`over`, `lead_of`) copied from the shared headers.

| root parameter | binding |
|---|---|
| 0 | 1 constant at `b0`: the count (the console's `ud[1].y`, the root constant) |
| 1 | root SRV `t2`: the 32 bytes of constants (record 3), copied from the engine's transient arena at the publish |
| 2 | descriptor table: SRV `t0` (record 0, a raw view over the copy of the disturbers, or null), UAV `u0` (record 2, the output), UAV `u1` (record 1, the texture it adds to) |

The texture it adds to is bound as an **unordered** view, not a shader view: the console declares it unordered
(state 0x105), so it is in the same state as the output and no barrier is needed; this needs typed unordered
loads of the format (checked at setup: `UAV_TYPED_LOAD`/`STORE` of R8G8B8A8_UNORM).

Where it writes: record 2 resolves to the emulation's **host texture** (`title_record_view` ->
`UnorderedTexture`), the same texture the engine's later passes read, as for the sky LUT. The constants'
address is in the arena's GPU address space (identity-mapped, `chain::Arena::to_cpu`).

Needs of the device (checked at setup, reported as a refusal): shader model 6.6, 32-lane waves (min <= 32 <=
max), typed UAV load. The program is written for 32-lane waves (a lane ticket, 32-bit lane masks); on
hardware whose waves are 64 only, the pipeline would not create and the engine's path stays.

Check: ours goes to a texture of ours (copied to a readback); the engine's output texture is copied (in the
state the emulation left it) at the next run and compared texel by texel with the previous run's result
(`check::compare_texels`). Same caveat as the sky's: the engine's lists have not run when the PC pass does, so
the texture it adds to is what the emulation holds then.

## Interop with the emulation (read-only, transitional)

All in `crates/larp-gpu/src/pc_interop.rs`; lookups only. None records, binds, submits or changes state of
the emulation's lists. **Listed as the task asks:**

1. `host_device()`: the host `ID3D12Device`.
2. `program_hash(pipeline)`: the emulation's name of the program bound in the context (the first 8 bytes of
   its container's BLAKE3, no translation).
3. `title_record_view(record)`: what a 32-byte view record names: a constant view's address, a buffer view's
   address and range, the host texture of an unordered view (made on demand if no pass used it yet, as for
   the sky). It makes a host texture if there is none; nothing else.
4. `survey` (diagnostic, existing): `title_record_survey`, `pipeline_stage_hashes`, `res::survey_lookup`.

Not used: `list/thin.rs`, `heapfeed*`, `heap_events.rs`, `shadow.rs`, `descriptor/host.rs`,
the old binder, the submission and fences, any translated shader, the engine's table fill (`+0x4d9efd0`).

## Why these two are native-friendly, and what is still not

- All inputs are CPU-visible: the stride and count are words in the context, the constants are in the
  transient arena (CPU-written per draw), the disturbers are CPU-written or null.
- P2's output is where the emulation keeps it, a host texture; P1's would be a PC-owned resource (waiting for the resource layer).
  The ordering against the emulation's own lists is not enforced (no barriers, no fences with the emulation's
  queues): P2 reads, and P1 writes, in whatever state the emulation left them.

## The survey's busy-skipped calls

The survey kept one `Mutex<State>` taken with `try_lock` on the title threads; its 4-second window skipped 31,832
calls (`busy-skipped calls`, nearly all of them), so it saw whole frames of only the programs that ran alone. Now
each title thread observes into a buffer of its own (`survey.rs` `LOCAL`, registered in `Global::locals`),
never contended but for the instant of a merge; the frame counters are atomics (`FRAME`, `FRAMES_DONE`,
`LUT_SEEN`, `TIMER_BASE`) advanced by compare-and-swap by whichever thread sees the LUT dispatch (or the 33 ms
timer), and **that tick merges every thread's buffer into the result** (`State::absorb`, `Prog::absorb`:
calls, per-frame counts, groups, queues, sites, inputs, outputs and root values add or union; the books'
buffers and textures union). The report's header now reads `calls skipped 0 (each title thread keeps its own
buffer, merged at the frame tick)`. Test: `survey::tests::two_threads_buffers_merge_into_one_result`. The
survey's hooks are unchanged otherwise (read-only), and `survey::off`, `Reader` and `slot_record` are now
`pub(crate)` so these passes read the context the same way.

## How to test

1. `cargo test -p hustler-pc` (114 tests with the new ones, no game): the mapping pinned to the saved programs
   (`passes_program.rs`), the rebuilt programs tied to our sources and to the dxc compile
   (`passes_source.rs`; skip where the files or `dxc.exe` are not on the machine), the slot comparison and the
   windows' 300-frame lines, the counters' line, the survey merge, and **the two shaders run on this
   machine's GPU** (`passespc.rs`: P1 writes `(0,1,1,0)` at every stride, honours a group base and the range
   check; P2 with a null disturbers view and count 0, and with one inactive disturber, reproduces the texture it
   adds to texel for texel, in our target and written to a given texture; skipped where there is no device or
   the device cannot run the pass). `cargo check -p larp`.
2. In the street scene, P1: `LARP_PC_P1_CHECK=1`. Read the counter line (S > 0), the setup line, then the shape line (1,024 identical slots of `[0, 1, 1, 0]` at stride 32). `LARP_PC_P1=1` is expected to refuse (the log line above) until the resource layer owns the buffer.
3. P2: `LARP_PC_P2_CHECK=1`: counter line, setup line (which count and view), then `texels equal ==
   texels compared`, `max difference 0`; then `LARP_PC_P2=1`.
4. Rebuilding a shader: `dxc -T cs_6_0 -E main -Fo p1_batch_init.dxil p1_batch_init.hlsl`, `dxc -T cs_6_6 -E main
   -Fo p2_disturbers.dxil p2_disturbers.hlsl` (Windows SDK 10.0.26100 `dxc.exe` with `dxil.dll` beside it), from
   `crates/hustler-pc/shaders`; the tests fail when source and `.dxil` differ.

## State at hand-off

Implemented, compiling, unit-tested, and the shaders run on a GPU in the tests. **Never run in the game**: no
detour of this module has executed in the title; the table/record reads of `record_p1`/`record_p2` (the
layout, prebuilt tables and `ctx+0x475a0` root constants for a cctx) are from the survey's reading of the
same context and `GCTX_AND_MB.md`, not from a run of these passes. Open until a run: whether the cctx's lists
come through the publish (else P2 runs `late`), when P1's output buffer gets a PC-owned resource, the ordering hazard of
P1 in PC mode, P2's count value, and the engine-side order of the texture P2 adds to.

Files: new `crates/hustler-pc/src/passes.rs`, `passespc.rs`, `passes_source.rs`, `passes_program.rs`,
`shaders/p1_batch_init.{hlsl,dxil}`, `shaders/p2_disturbers.{hlsl,dxil}`, `docs/PC_PASSES.md`; changed
`crates/hustler-pc/src/lib.rs` (modules, the install gate), `survey.rs` (per-thread buffers, `pub(crate)`
reader and `slot_record`) (`crates/larp-gpu/src/pc_interop.rs` is unchanged).
