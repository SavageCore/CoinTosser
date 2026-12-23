# The PC pass pipeline: one dispatch hub, a pass registry, `LARP_PC_PASSES`

Moves the engine's passes to the PC renderer in batches. Builds on the in-stream machinery (`docs/PC_INSTREAM.md`:
P2 bit-exact in the real frame, queues/submit worker `docs/PC_QUEUES.md`, `docs/PC_SUBMISSION.md`). Code:
`crates/hustler-pc/src/dispatch_hub.rs` (the shared hooks), `passreg.rs` (the registry), `shaders/z*.hlsl`.

## HARD BOUNDARY (unchanged)

Nothing here routes through, tunes or extends `list/thin.rs`, `heapfeed*`, `apps/larp/src/heap_events.rs`,
`shadow.rs`, `descriptor/host.rs` or the old binder. The interop with the emulation is the read-only list of
`docs/PC_PASSES.md` (`host_device`, `program_hash`, `title_record_view`, `title_record_texture`) plus the in-stream seam
of `docs/PC_INSTREAM.md`; no new function. `larp-shader` is used offline only (tests that pin each program's table
records, `passes_program.rs`).

## 1. One hub for the dispatch hooks (`dispatch_hub.rs`)

The loader allows one detour per engine function, so the survey, the sky passes and P1/P2 could not run together. Now
each of `gctx_dispatch` (+0x56a20), `cctx_dispatch` (+0x13e340) and the graphics root flush (+0x32130) is detoured **once**,
with the first subscriber; the others subscribe (as they do to the publish, `submit_hub.rs`).

| | |
|---|---|
| order | survey, sky, passes (P1/P2), registry (`Slot`) |
| a subscriber | `fn(&Call) -> bool`; `true` = skip the engine's dispatch. `Call` has `ctx`, `groups`, `queue`, `sites` (title call sites, only while the survey collects) and `Call::engine()` (make the engine's dispatch now, at most once: check modes record after it) |
| the engine's dispatch | made after the subscribers unless one asked to skip and none had made it |
| graphics root flush | a naked thunk; two compares (`survey::ON`, `chain::ON`) and a jump while nobody observes; otherwise it calls the survey's and the sky tracer's observers with the engine's registers intact |
| cost of a dispatch that is not ours | the hub, one lock-free `progid` probe per subscriber that identifies programs (`passes`, `passreg`, `sky`): tens of ns |

The old exclusion (`LARP_PC_P1/P2` or the sky or the survey, never together) is gone: `lib.rs` `install_skylut` now installs
the passes, the registry, the survey and the sky side by side.

### Survey with the passes

`LARP_PC_SURVEY=1` observes through the hub: it records only inside its window (`LARP_PC_SURVEY_AFTER` / `_TRIGGER` /
`_FRAMES`); outside it a dispatch costs one load (`PHASE`), a waiting survey polls its start every 512 calls, the flush
thunk is two compares. It never skips a dispatch, so it runs with P1, P2, the sky and the registry's passes in PC mode (the
survey then sees the engine's dispatches that the passes skip, since it is first in the order, and the report is the same as
without them). **Draws**: the graphics root flush is the same hub thunk (`survey::draw_pre`, read-only; the draw's
tables, root views and targets are read only while collecting, per-thread buffers merged at the frame tick as in
`docs/PC_PASSES.md`). In `WORK\ref\clean\native\pc_survey_h178.txt` (the old base) `draw flushes 0` came from the busy-skipped
calls of the single locked state; the per-thread buffers are in at this base, so a survey run now counts draws: look for
`draw flushes N` with N > 0 in its header. If it still says 0 the flush function is not what the title's draws call (then
that is a finding, not a hook bug: the thunk is the sky tracer's, proven in `dispatch_hub::tests`).

## 2. The pass registry (`passreg.rs`)

**Adding a pass = an HLSL file + a `Spec` + a check.**

1. `shaders/<name>.hlsl`: the rebuilt program's math (`WORK\ref\clean\geometry\re\<id>.compute.hlsl`, "proven to give
   the same values"), our bindings, its own `[RootSignature(...)]`, and range checks where a console view ends and a root
   UAV does not. Compile to a signed `.dxil` (`dxc -T cs_6_0 -E main -Fo ...`, Windows SDK 10.0.26100 with `dxil.dll`).
2. A `Spec` in `passreg.rs`: `id` (the program's hash), `queue` (gctx or cctx), `kind` (the in-stream counters), `outs`
   (the console table's unordered records it writes: texture or buffer), `params` (our root signature in order: root
   constants from `Const::{GroupBase, RootConstant, ViewBytes(n)}`, `RootUav(n)`, a descriptor `Table([...])` of texture
   views), `shaders` (by `Variant`: integer/float texture compile, or any), `plan` (refuses what the survey did not see),
   `expect` (the bytes a buffer output must hold after a run: the check's reference) and the check window's label.
3. Tests: the program's table records pinned to the translator's analysis (`passes_program.rs`), the shader tied to the
   rebuilt program and to its dxc compile (`passes_source.rs`), the reference (`passreg::tests`), a GPU test per pass.

Everything else is shared: switch parsing, identification at the hub (`progid.rs`), recording at the dispatch (program
record -> table -> 32-byte records -> `title_record_texture` / `title_record_view`; root constant at `ctx+0x475a0`; the
recording list at `ctx+0x127c8` / `+0x12348`), registration with the in-stream hub, slots (8), layout brackets of title
textures, the deferral to the end job when a layout is undefined at the cut, the check and the counters (the in-stream
hub's `pc <name> in stream:` lines, per `Kind`) and the registry's own line every 5 seconds.

Output rules:

* **texture**: the emulation's host texture (read-only lookup), unordered view in a table of ours, bracketed by the layouts
  the lists in front left it in (`instream::bracket`). Check: ours into a texture of ours, the engine's output copied behind
  the submission, compared texel by texel when the fence has passed (nothing waits).
* **buffer**: a **PC-owned resource only** (`res.rs`, `LARP_PC_RES=1`: P1's rule). Without one the pass refuses cleanly
  (`... has no PC-owned resource yet; waits for the resource layer to own it`, counted `no PC-owned resource`, the engine's
  dispatch is made) and starts by itself when the resource layer owns the buffer. Check mode needs no resource: ours runs
  into a buffer of ours and is compared with the spec's `expect` bytes (the engine's buffer is an emulation copy that is
  not looked up). A passing buffer check proves the shader and the binding; it does not prove the engine's buffer equals it.
* the engine's dispatch is skipped only after an in-stream run has succeeded (`Hub::may_skip`), as for P2.

The registry passes **run only in the stream**: they need `LARP_PC_QUEUES=1 LARP_PC_SUBMIT=1 LARP_PC_INSTREAM=1`
(without them the install logs `needs LARP_PC_INSTREAM=1 ...` and the engine's path stays).

## 3. The passes

Survey (`pc_survey_h178.txt`, tier A: no inputs but root constants, outputs not read by any surveyed pass), shaders from the
rebuilt programs, records pinned by `passes_program.rs` (table in user dword 4, no root constants):

| name | switch | program | queue, groups | writes | shader |
|---|---|---|---|---|---|
| `resetmax` | `LARP_PC_RESETMAX` | `91a2a69f10bd3d4b` CS_ResetMaxDisplacement | cctx, 1x1x1 (2 calls/frame) | record 0: a 1x1 texture of a 32-bit format (two textures), one texel of zeros | `z91_reset_max.hlsl` (two compiles: integer and float formats, picked by the host texture's format) |
| `appendclear` | `LARP_PC_APPENDCLEAR` | `ce684a9201818f3f` CS_Emit_AppendClearCountBuffer | gctx, 8x1x1 of 64 (2 calls/frame) | record 0: 4096 B raw buffer, `(2048, 0)` per thread at 8 B; record 1: a 4 B typed buffer zeroed | `z_ce68_append_clear.hlsl` |
| `meshlets` | `LARP_PC_MESHLETS` | `1f32b2302bce7ce4` CS_InitTotalCulledMeshlets | gctx, 1x1x1 (4 calls/frame) | record 0: a 4 B typed buffer zeroed | `z_1f32_total_meshlets.hlsl` |
| `p1` | `LARP_PC_P1` | `9146291b38ea9ce1` CS_BatchCullInitArgs | gctx, 16x1x1 | record 0: 32768 B, `(0,1,1,0)` per thread at stride | `p1_batch_init.hlsl` (unchanged) |

P1 moved into the registry (in the stream, with check against its reference); its old publish path
(`docs/PC_PASSES.md`) is used only when `LARP_PC_INSTREAM` is off. P2 keeps its own module (`instream_p2.rs`: CPU inputs
copied at ExecuteX), is counted in the same hub, and takes `LARP_PC_PASSES` too.

Assumptions to confirm in a run (each is a `plan` refusal if wrong, logged with the numbers):

* the group base (`ud[1].w` of `ce684a...`, `ud[1].z` of P1) is 0 (a root constant of ours, 0 now);
* the typed buffers are 4-byte elements with a 4-byte view (as surveyed; else refused);
* `resetmax`: the engine's texture, compared behind the **submission's last list**, may already be changed by later passes
  of the same submission (they accumulate into the texture this pass resets); a non-zero difference there is that, not
  the shader (the texel's value after the cut is zero by construction; the unit test pins that).

## 4. Switches

| Switch | Meaning |
|---|---|
| `LARP_PC_<NAME>=1`, `LARP_PC_<NAME>_CHECK=1` | per pass (`NAME` = `P1`, `P2`, `RESETMAX`, `APPENDCLEAR`, `MESHLETS`); `_CHECK` wins; a set `=0` turns the pass off even against `LARP_PC_PASSES` |
| `LARP_PC_PASSES=all` (or `1`, `on`) | every pass in PC mode (the in-stream ones only when `LARP_PC_INSTREAM` is up) |
| `LARP_PC_PASSES=check` (or `all_check`) | every pass in check mode |
| `LARP_PC_PASSES=p2,resetmax:check,meshlets` | the passes named; `:check` for a check |

Base for any of them: `LARP_PC_QUEUES=1 LARP_PC_SUBMIT=1 LARP_PC_INSTREAM=1`; `LARP_PC_RES=1` for the buffer passes in PC mode
(and for the survey's books). Survey beside them: `LARP_PC_SURVEY=1` (`LARP_PC_RES=1`).

## 5. How to run (owner)

1. All checks at once: `LARP_PC_QUEUES=1 LARP_PC_SUBMIT=1 LARP_PC_INSTREAM=1 LARP_PC_PASSES=check` (add `LARP_PC_SURVEY=1
   LARP_PC_RES=1` to see them together). Expect the install lines `... dispatch is observed through the dispatch hub`,
   per pass `pc <name>: the program record ... is <id>`, `pc <name>: set up: ...`, then per 300 compared frames
   `pc <name> check (in stream): frames compared ..., texels compared == texels equal, max difference 0`, and
   `pc <name> in stream: passes recorded R, ... executed in stream X ...; lost 0`.
2. `LARP_PC_PASSES=all`: the engine's dispatches are skipped once proven (`engine's dispatch skipped K`). The buffer passes
   refuse (`no PC-owned resource`) until `LARP_PC_RES=1` owns their buffers; the texture pass and P2 replace the engine's.
3. Read first: `pc <name>: dispatches of this program S, recorded R, ... left to the engine E, views not resolved yet V,
   no PC-owned resource N` (every 5 s). `S 0`: the program does not run in the scene; `R 0` with a refusal line: see the
   refusal; `V > 0`: lazy views (check mode resolves them by making the engine's dispatch first).

## 6. Tests (`cargo test -p hustler-pc`; no game; GPU ones skip without a device)

* `dispatch_hub::tests`: the engine's dispatch made at most once, the entries and order, the register-preserving
  flush thunk (moved here from `sky.rs`, both observer flags).
* `passreg::tests`: registry consistency (ids, switches, parameters, signed containers with root signatures), list
  and per-pass switch resolution, counters line, references vs the rebuilt stores, refusals, format class, buffer compare;
  on the GPU: P1, append-clear and meshlets write the PC-owned buffers in stream (only the reference's bytes change), the
  buffer check path (own buffers, compared when the fence has passed, 3 frames), the texture pass in both compiles
  from a common layout and from an undefined layout (deferred to the end job), the texture check against the engine's
  texture, the slot ring.
* `passes_program`, `passes_source`: the three programs' table records pinned to the translator's analysis; each shader's
  main tied line by line (or store by store with the range checks named) to its rebuilt program and its `.dxil` to the dxc
  compile (skipped where the files are not on the machine).
* Not covered: the hub's hooks in the running title (`cargo check -p larp -p larp-gpu --tests` builds the callers).

## 7. Files

New: `crates/hustler-pc/src/dispatch_hub.rs`, `passreg.rs`, `shaders/z91_reset_max.hlsl` (+ `_uint.dxil`, `_float.dxil`),
`z_ce68_append_clear.{hlsl,dxil}`, `z_1f32_total_meshlets.{hlsl,dxil}`, this document. Changed: `survey.rs`, `sky.rs`,
`passes.rs` (subscribers instead of detours; `LARP_PC_PASSES`; `find_table`/`root_constant`/`Found` `pub(crate)`),
`instream.rs` (three more kinds), `lib.rs` (`install_skylut` installs everything side by side; modules),
`passes_program.rs`, `passes_source.rs`, `docs/PC_PASSES.md`, `docs/PC_INSTREAM.md` (the exclusion notes).

## 8. After h187: cost counters and the P2 stop

What the h187 logs (`passes_s187check_h187.txt`, `passes_s187all_h187.txt`) show, and what changed:

* **P2 stopped recording in PC mode** (`recorded 724 ... skipped 723, left to the engine` rising): one dispatch read the root constant as
  70776352 with a null disturbers view (`pc p2: the engine's path stays: the root constant says 70776352 disturbers but their view is null`),
  and every refusal of `record` set `failed` for the run. Not slots, not a lost proven flag. Now only a failure to make the PC resources is
  permanent; a refusal about what one dispatch held (P1, P2 and the registry) leaves that dispatch to the engine, is counted (`refused`),
  logged for the first few, and the next dispatch is looked at again. The same permanent failure ended `meshlets`
  (`the list the dispatch is recorded into is not readable`, 3516 dispatches, 0 recorded) in the `all` run.
* **Refusals were not cheap**: P1 and append-clear in PC mode without a PC-owned resource repeated the whole recording (tables, views,
  `res::pc_buffer_at` under the resource layer's one global lock) at every dispatch (27,210 P1 dispatches in the `all` run). After a refusal
  the next dispatches of that pass are now passed over without a look, with a back-off that grows to 127 (`passed over in a back-off` in the
  pass line); the engine's dispatch is made as before.
* **Where the time may be** (the logs cannot say; the counters now do): the registry's `record + register` averaged ~5 ms per dispatch
  of a pass in the check run (the in-stream `register` line is 2 adds per pass: 46,232 x 2,584 us), i.e. a title thread blocked about 2 ms
  in reads of the emulation (`title_record_view`/`title_record_texture`) or the resource books. Check mode also runs ~26 passes a frame
  (P1 16, meshlets 4, appendclear 2, resetmax 2...) each cut with `SYNC_ALL` global barriers before and after, which drain the queue: that, not
  the hooks, is the likely cost of the check run (10.7 fps), and `LARP_PC_PASSES=check` is not a speed test. In the `all` run only
  resetmax and P2 ran on the GPU, so its 17 fps is CPU on the title threads: refusals (above), the books' lock, or `LARP_PC_RES_INIT=all`
  itself (compare with the same switches and only P2).
* The graphics root flush thunk is **not installed** unless `LARP_PC_SURVEY=1` or the sky chain asks for it; in the h187 runs it was not.

New counters (in the in-stream report every `LARP_PC_QUEUES_EVERY` frames, after the `pc submit` line):

* `pc dispatch hub: gctx: N sampled (1 in 64 per thread, about 64 N calls), call X us on average of which the engine's own dispatch Y us,
  subscribers survey / sky / passes / registry ..., longest call ...` (and cctx). The hub's own cost is X - Y. A dispatch that is not ours
  should cost well under 1 us here; if X - Y is large, the subscribers' slots say whose.
* `pc passreg: where the time goes on the title's thread, per dispatch of a registry pass: waiting for the pass's state; reading tables and
  views and refusing; of the dispatches that were refused; making the PC resources; registering; look-up of a PC-owned buffer in the resource
  layer`. Large `look-up` = the resource books' lock; large `reading` with a small look-up = the emulation's view lookups.
* the pass line gains `refused (this dispatch only) R, passed over in a back-off B`; P1/P2's line (`passes.rs`) is unchanged, its refusals are
  logged as `this dispatch is left to the engine (refusal n; ...)`.

Next run: `LARP_PC_PASSES=p2` with the same base and `RES_INIT=all` (what P2 alone costs there), then `=p2,resetmax`, then `all`; read the three lines above.

## 9. After h188: nothing slow on a title thread

h188 (`passes_s188{p2,p2rm,all}_h188.txt`): the cctx hub averaged 47.6 us a call of which the engine 0.29 us, the passes subscriber 47.2 us,
longest 44 ms; `reading tables and views and refusing` 4163 us on average; `waiting for the pass's state` 309 us (40 ms at most). The
time was the emulation's locks taken on title threads: `program_hash` (identification) and the view lookups (`descriptor::view` takes the global
`VIEWS` lock; a texture's `host_copy` may make the host texture). Changes (`bg.rs`, `viewcache.rs`, `progid.rs`):

* **Identification off the title thread.** A dispatch whose (program record, pipeline) is not in the table is "not ours" for that dispatch and is
  queued (`bg::identify`: one `try_lock` and a push; a busy queue drops the request and the next dispatch asks again) to the background thread
  `pc-passes-bg`, which runs `program_hash` and publishes the verdict into the table. Passes (P1/P2) and the registry each register their
  identification function with `bg`. The sky's `verdict` path is unchanged (it is not installed in these runs).
* **Churn.** The table is also keyed by the pipeline object (`Table::get_pipeline`). A record the engine re-made with a pipeline object already
  identified is `Identity::Remade`: known at once (and stored for the record), verified in the background (an object's address can be reused).
  The bg line counts `a record whose pipeline pointer the engine changed N times, of which the new pipeline object was known already M` and
  logs the first eight (record, old and new pipeline). That answers why the pipelines churn; if M is near N the churn costs nothing now.
* **Views from a cache.** The recording reads the record's 32 bytes from the context (memory) and looks the view up by its words
  (`tag, i, generation`): a hit (a persistent output's view is the same every frame) is a `try_lock` and a probe; a miss queues the bytes for the background
  thread (it calls `title_record_texture` / `title_record_view` on a copy of the record, aligned) and the dispatch is left to the engine, counted
  `views not resolved yet`. A **constant** view is not looked up at all: it is decoded from the record's words (`pc_interop::title_record_constant`,
  new, pure: a per-draw constant has a new record every time and could never hit). P2 (`record_p2`) reads its views the same way.
  Refusals are decided from the cache and the context's memory: no emulation call remains in a recording.
* **No waits.** The pass's state (registry) and the passes' state (P1/P2) are taken with `try_lock`; a thread that finds them taken leaves its
  dispatch to the engine (`state busy`). The passes' per-dispatch shared counter is per-thread, added in batches of 64; the line's clock is a `try_lock`.

Counters that prove the hot path (in the in-stream report; the cctx/gctx hub line is as before):

* registry line: `hot path of this subscriber: a dispatch that is not ours (1 in 64 sampled, clock read included) N x X ns ..., a dispatch of a
  pass (all) N x Y ns ...` and, for P1/P2, the same inside their line: `hot path of this hook: ...`. Expected: others under 100 ns, ours under 2 us.
  (Unit tests: the negative path 42 ns and a view-cache hit 332 ns, both unoptimised.)
* `pc passes background thread: identified, churn, views resolved, requests dropped, slowest job` and `pc view cache: views resolved, hits, misses,
  map busy`. The slowest job is where the 40 ms went; it is no longer anybody's frame.

Cost of the change: a pass is first seen one dispatch (identification) and one dispatch (views) late, and a view not yet resolved when a
frame's dispatch comes means that frame's dispatch is the engine's. A pass already proven keeps its skips from `may_skip`; a run that fails at the cut
resets the streak as before.

## 10. After h189: the recording's remaining cost, and where it comes from

h189 (`passes_s189{all,check}_h189.txt`): no emulation call is left in a registry recording (the view cache hit 8395 times, 9 misses, `pc_buffer_at` 1 us), yet
`reading tables and views and refusing` still averaged 4578 us (refused ones 16944 us), and P2's whole recording `36,336,501 ns` on average
(89 ms at most). What is common to the two and costly is **`VirtualQuery`**: `Reader` (the context, program record, layouts, slot objects,
records) and `titlemem` (the arena, the constants, `chain::peek`) ask the OS about each region they touch. `VirtualQuery` finds a region's
extent by walking the pages that share its attributes, so on the engine's large heaps and mappings one call is milliseconds, and a recording
makes tens. The not-ours path never calls it (volatile loads, 75-100 ns), which fits the logs. This is the finding of reading the code; the
logs have no per-step time, so the next run's counters settle it (below). Changes:

* **`memcache.rs`**: the pages (4 KB) of title memory found readable are remembered in a lock-free table. The passes' recording (`Reader::fast`)
  asks only that table: a known page is one load; a page not seen is queued for the background thread and the dispatch is left to the engine
  (counted `views not resolved yet`). The background thread checks queued pages and every known page again once a second. `titlemem::readable`
  (arena constants, disturbers, `chain::peek`) uses the same table and asks the OS on the calling thread only for a page it has not seen (the
  staging at ExecuteX cannot wait). The exact check stays as `titlemem::readable_exact`; the survey's own `Reader::new()` still calls the OS.
  The trade is said in the module: a page readable up to a second ago is read; the reads are of the engine's own live objects.
* **Steps timed**: `pc passreg recording steps`: context read; table and layout walk; slot record of an output; view cache probe; PC-owned buffer
  look-up; plan, shape and PC resources; list pointer (one counter each, ns), then `pc memory pages: ... OS queries on a title thread N x X ns ...,
  on the background thread ...`. If the title thread's OS-query line is near zero and a step is still milliseconds, that step is the cost.
* P2 (`record_p1`/`record_p2`) read through the same fast reader, and its constants' page is checked in the cache before the copy.

What to read next run: the `recording steps` line (which step), `OS queries on a title thread` (0 or a few per new page), the hot-path pair in the
registry and P2 lines (ours should now be microseconds).

## 11. The ocean group (`LARP_PC_OCEAN`, `LARP_PC_OCEAN_CHECK`; code `ocean.rs`, `shaders/ocean_*.hlsl`)

Names (program_names.json): `a21771c118679418` CS_GeneratePowerSpectrum, `ddff4833d895caf0` CS_InverseFFT_X, `811d22a5c9d794db`
CS_InverseFFT_Y, `5355f05a838bb7e0` CS_ApplyOceanDisplacement, `1cb095c7bc126063` CS_ApplyDisplacement. Switches `LARP_PC_OCEAN=1` /
`LARP_PC_OCEAN_CHECK=1` (check wins), and `ocean` in `LARP_PC_PASSES=all|check|list`; off by default; needs `LARP_PC_QUEUES/SUBMIT/INSTREAM`.

### What is in the group, and what is not

* **Stage 1 (spectrum) is not ported. Stopped there, as asked.** Its input r0 is a "placed texture view (memory with no resource)":
  `pc_interop::title_record_view` answers `TitleView::Other("a placed texture view (memory with no resource)")` for it (`View::Placed`
  with a non-buffer resource), no address, size, format or tiling. Missing: a read-only interop answer for a placed texture (address,
  dimensions, format, and the console's tiling so the bytes can be laid out for D3D12), i.e. the texture-creator coverage the survey calls tier B.
* **Stages 2 to 5 are ported** (12 dispatches a frame in the survey: 4 + 4 + 1 + 3), each from its rebuilt program line for line, own root
  signature, signed DXIL. Their first input is the engine's own stage-1 output (a real texture, `title_record_texture`), read as it stands.
* **The survey's chain is a graph, not a line** (h178, one frame): stage 2 x4 reads 3 textures (one twice) and writes 6 (fmt 10 + fmt 34 pairs);
  stage 3 x4 reads those and writes 6; stage 4 x1 reads one fmt-10 output of stage 3 and writes fmt 34 + fmt 54; stage 5 x3 reads fmt-10 and fmt-34
  outputs of stage 3 and writes three fmt-41 textures. (DXGI: 10 RGBA16F, 16 RG32F, 34 RG16F, 41 R32F, 54 R16F.) Only the order the engine
  records them in is used; the data flow is by texture identity.
* **Bindings** (table in user dword 4, records = offset / 8 dwords, pinned by `passes_program.rs`): FFT_X srv 0, uav 1, 2, cbv 3 (112 B);
  FFT_Y srv 0, 1, uav 2, 3; ApplyOceanDisplacement srv 0, uav 1, 2, cbv 3; ApplyDisplacement srv 0, 1, uav 2, cbv 3. No program has a root
  constant (so the cctx root-constant offset, `off::ROOT_CONSTS_ASYNC` = ctx+0x47120 from the commit I took in, is not read; any later
  member that needs one must use it, never 0x475a0). The two displacement programs have an **immediate sampler** (in the program, not a table
  entry): trilinear, wrap, no bias, lod 0..12 (the translator's static sampler `filter 21, address 1,1,1`), which is the static sampler of our root signature.
* **History:** CS_ApplyOceanDisplacement reads its own output (A4, the R16F texture) of the frame before when `constants.w == 0`. No other member does.

### Which program writes the two 1x1 textures of `91a2a69f10bd3d4b` (CS_ResetMaxDisplacement)

`ee153b918d4ef2c9` **CS_ExtractHeightAndVelXYZAndDivVel** (2 calls in the survey, 32x32 and 16x16 groups, 9 inputs, 10 outputs): its rebuilt
program ends in `RWTexture2D<uint> A24 = ...entry 24; InterlockedMax(A24[uint2(0u, 0u)], u503);` and the survey lists both 1x1 fmt-42 textures
(`0x1df60f93640`, `0x1df60f95a20`) as outputs of both programs. So the reset runs first (it is `in front of the submission's first list` in the registry),
the maximum is accumulated by ee153b after it, and **resetmax cannot join a group that runs at the end of the submission**: a deferred reset would
zero the maximum after ee153b made it. It stays the registry's pass at the cut. Putting it in a group needs ee153b in the group too (a program
of 10 outputs, not ported). For the beach check: the 1x1 textures' last writer is ee153b, so they can only be compared once it is ours.

### The order rule, as implemented (`Logic`, tested)

The job runs **at the end of the submission** (always `Ran::Deferred` from the cut, then `at_end`): ours needs the engine's stage 1 done, which sits
in the same list as the dispatches, so a run in front of the list would read last frame's spectrum. Consequences, as rules:

1. One job per frame: a thread's run of members in one title list (`thread_local` frame; a member of another list, or after that list was
   submitted, starts a new frame). Recorded in the engine's order; between a producer and its consumer the texture changes layout (UAV to SRV and back,
   enhanced barriers for the engine's textures, legacy transitions for ours); every engine texture goes back to the layout the lists left it in.
2. **Decision per member** (`Logic::member`): ours, unless it reads an output of a member the engine runs (then the engine's too, and its outputs are the engine's); after a
   member that could not be recorded (a view or page not resolved yet, a count or shape that is not the surveyed one) every later member of the frame is the engine's (`unrecorded`).
3. **Partial frames.** Ours executes after the engine's lists of the submission, so an engine-run member that reads (or may read) an output of ours
   would run before it exists. In a **replacing** frame (the engine's dispatches of ours skipped) that frame is **broken**: counted, logged, the group's
   streak goes to 0 (back to the engine for three clean frames), the job is not run for it (it would only add wrong data). In a dry-run or check frame nothing was skipped
   and nothing breaks. The first frame's skip decision cannot know the future (the engine's dispatch is skipped as it arrives), so a broken replacing
   frame cannot be undone: it is the one frame the engine's later member reads stale data. This is the residual cost of deciding at the dispatch; the
   dry run (3 frames) and the resolved-view rule make it rare, and it is counted (`frames broken`).
4. **Proof:** the group replaces only after 3 consecutive frames ran (dry run: ours into textures of ours, the engine's dispatches made) and only while
   the audit has found nothing. Any failed or broken frame returns the whole group to the engine.
5. **Audit (readers and writers in the same window).** While a frame is open (first member recorded until its list is submitted) every other async
   dispatch has its table read from the cached views; a texture it reads (shader view) that the group writes **refuses the group for good** (the check goes on, logged);
   one it also holds as an unordered view (may write) marks that texture "not counted as compared" and refuses too. A view not resolved yet is counted (`gaps`). This is a
   window, not a proof (draws on the graphics queue are other queues, ordered by the title's fences after the submission; other lists of the same
   submission recorded outside the window are not seen). **From the survey data:** no surveyed compute pass reads the five finals (`0x1df60f96200/96580/96820`, `0x1df21fe94c0`, `0x1df60f95240`),
   but the survey saw no draw (`draw flushes 0`), and `f64bac83df2ea939` (async, 4096 groups, 30 inputs) reads six 256x256 fmt-41 and two fmt-34 `0x300005/4` textures of exactly the class of the finals,
   at other addresses in that frame (the previous frame's, or another cascade's). It is the one to watch: if the audit shows it reading a final in the same window the group is refused. `98fe5b1547cc06de` and the two
   CS_MinMax programs read 512x512 textures (not the group's).
6. **History:** the check seeds our history texture from the engine's own output of the frame before (copied behind the submission), so each frame compares independently; the first
   frame's history output is left out of the counters (`left out`).

### Check mode (`LARP_PC_OCEAN_CHECK=1`), per the coordinator's design

One **persistent twin of ours per engine texture the group writes** (keyed by the engine's texture, not by pass); the members run in recorded order writing twins and reading twins for what an
earlier member wrote (the stage-1 outputs are the engine's: **"each stage reads OUR previous stage's output; the first stage's inputs are the engine's"** is in every log line);
at the end of the submission each twin is compared with its engine texture (both hold the last write: reuse inside the submission is no problem; a texture written twice is compared once).
Every output, intermediate and final, is compared with the engine's own texture, never with expected bytes. Per program the line (every 300 compared outputs) gives frames, texels compared, equal,
max difference, first differing, **texels non-zero in the engine's output**, **outputs that were ALL ZERO in the engine's texture (proves nothing)**, outputs left out; the first all-zero outputs are logged as such
(`... was ALL ZERO in the engine's copy this frame ... its match counts for nothing`). A frame is one compared output (a program with two outputs counts two per frame).

### PC mode

Dry run of 3 frames (ours into twins, the engine's dispatches made), then replacing: the engine's dispatches of ours skipped, ours writes the engine's own textures (host textures through
`title_record_texture`) in order at the end of the submission. The line `pc ocean: ...` (in the in-stream report) gives dispatches seen, frames, replacing frames, members ours / engine, skipped,
broken, streak, readers, gaps and the hot-path timings.

### Interop reads (all read-only; no new function but one pure decode)

`pc_interop::host_device`, `program_hash` (background thread), `title_record_texture` (cached, background thread), `title_record_constant` (pure decode of a constant view's record words, added in an earlier
step), and, through `viewcache`, `title_record_view` for the audit's non-texture views. Nothing from `list/thin.rs`, `heapfeed*`, `shadow.rs`, `descriptor/host.rs`, `heap_events.rs` or the binder; the table fill is never called; no
`VirtualQuery` on a title thread (the page cache), no wait on a title thread (the stage at ExecuteX copies the 112-byte constants of each member with `titlemem::copy`).

### Tests

`ocean::tests`: the rules (`Logic`: whole chain ours; engine member's output makes later readers the engine's; unrecorded member takes the rest; a replacing frame is broken when the engine may read ours, a dry run
is not; an unrecorded first member), the proof gate, the program table, layouts, the statistics line. **On the GPU** `the_group_runs_in_order_and_the_check_matches_a_replacing_run_on_this_gpu`: the four programs
over textures of the survey's formats: a replacing run writes the "engine's" textures (every one non-zero, the last stage's depends on the first's), then a check run of the same frame writes twins and every output of every program
compares equal with them, with non-zero engine outputs and the history output left out. `passes_program` (table records pinned), `passes_source` (each shader tied to its rebuilt program line for line, and to its dxc compile).

### What could not be verified without the game (assumptions, said plainly)

* Bit-exactness against the engine's own dispatches (sin/cos/exp2/trilinear sampling on the real GPU): only the check run settles it. The test above proves self-consistency of the two paths, not equality with the engine.
* That the five programs' dispatches arrive in one list per frame and in the order the data flow needs; the 112-byte constants are read at ExecuteX from the arena address the constant view named at the dispatch (as P2).
* That the engine's stage-1 outputs are intact at the end of the submission (not reused by a later pass in the same submission); the audit sees later readers/writers it can resolve, not all.
* That fmt 34 is `R16G16_FLOAT` and fmt 54 `R16_FLOAT` (DXGI numbering): the PC resources use the host textures' own formats, so only the typed-UAV support of those formats is needed (checked per texture).
* The `ee153b918d4ef2c9` writer of the 1x1 textures is from the rebuilt source and the survey, not from a run.
* The cherry-pick of `d6757df13` (cctx root-constant offset) is in the worktree uncommitted, as asked; the group itself reads no root constant.

## 12. Stage 1 joins the group; ee153b918d4ef2c9 does not (yet)

### A. CS_GeneratePowerSpectrum (`a21771c118679418`) is ours; its noise texture is made from the title's bytes

* **Decode** (`pc_interop::title_record_placed`, `PlacedTexture::from_descriptions`): the record names `View::Placed(false, resource, desc)`, the answer of
  `descriptor::view` for the record (the same route `title_record_view` takes; no change in `descriptor.rs`). Address = `desc[10] | desc[11] << 32`; resource words:
  `[0]` dimension (3 = 2D), `[4..5]` width, `[6]` height, `[7]` slices | mips << 16, `[8]` format, `[11]` the layout word, `[12]` flags. The console's layout arithmetic is
  `larp-formats`' texture layouts (`texture::Layout`, the file-format library the brief allowed, listed here): size, swizzle mode, and `detile`/`tile`. No host texture, no texture cache, no
  emulation texels. Tests: `pc_interop::placed_tests` (the decode; tiled memory detiles back to the rows that were tiled, for 4 layout modes).
* **What the program reads** (rebuilt source + the table): `A0.Load(u,v).x` and `A0.Load(v,u).x` of a **256x256** texture (record 0), constants record 2 (112 B, arena), one RG32F output (record 1), 16x16x1
  groups, 3 dispatches a frame. That it is noise, and its format, are **inferences**: the format is read from the record at run time. **Only a run tells what it is. The line that says it** (once, on the
  background thread, and again if the bytes change):
  `pc ocean: stage 1's noise texture at 0x...: 256x256 format F (E bytes an element), M mips, swizzle mode S, B bytes in title memory; CPU-readable: yes; first channel as float32: min ..., max ..., mean ..., D distinct elements of N (first read)`.
  If the memory is not CPU-readable, all zero, or one value, the same line ends `NOT NOISE: <why>: the data is not what stage 1 reads (GPU-made, in the emulation only); stage 1 stays the engine's` and
  `pc ocean: stage 1 is refused: <why>` follows. **Then stage 1 is the engine's, exactly as before this step** (not in the group: stage 2 reads the engine's stage-1 outputs; the emulation's copy is never fetched). The
  refusal is re-judged at each look, so noise that arrives later makes stage 1 usable (`stage 1's noise is usable now`).
* **Making our texture** (never on a title thread): the first dispatch of stage 1 queues the record for the background thread (`viewcache` `Want::Noise`); it reads the bytes (`titlemem`, exact check),
  detiles mip 0, judges them, makes a 256x256 texture of ours in the record's format (shader-load support checked), and keeps the linear bytes. The title thread only pokes it every 250 ms
  (`bg::noise`: one `try_lock`); the background thread hashes the title's bytes (FNV over 8-byte words) and re-detiles only when the hash changed (version +1). **The upload** (a copy from an upload buffer) is the first thing the
  group's job does when the version is newer than what the texture holds: the GPU is touched only by the worker, in the job's own list.
* **Group change:** stage 1 is `PROGS[4]` (appended so the other indexes stay), first member of a frame; its outputs (3 dispatches: three RG32F textures) are compared like the others; **stage 2 reads our stage 1's twins**
  (a texture a member of the frame wrote is read from its twin; only the noise and anything no member wrote is the engine's). The check log lines say so.
* **Position:** the job stays **at the end of the submission**. The front is not shown right: ours must write the engine's textures only after the title's barrier that makes them usable (their tracked layouts are undefined in front of
  the list in the engine's frames, as P2's 1,785 of 1,785 deferrals showed), and the outputs' readers in the same submission are unknown (audit). Without the engine's stage 1 the end position is no longer *needed* for the input, which is the only change.
* **Rules changed:** (1) `ocean::NOISE_REFUSED` makes stage 1 invisible to the frame logic (`handle` returns at once: the engine's dispatch, no `Logic` entry), so a refused stage 1 does not take the rest of the frame
  (`unrecorded`) with it; (2) the job uploads the noise before the first member; (3) check statistics are per program of five.

### B. CS_ExtractHeightAndVelXYZAndDivVel (`ee153b918d4ef2c9`) is **not** ported; what is out of reach, exactly

The program itself is portable (rebuilt source, 10 KB, no samplers, no waves; 3 shader views `A0` `Texture2D<uint4>` record 0, `A4`, `A8` `Texture2D<float4>` records 1, 2; unordered views records 3, 4, 5, 6 (the `RWTexture2D<uint>` 1x1 with
`InterlockedMax`), 7; three constant views, records 8, 9, 10; LDS 1024 words with a halo of 16 around the 16x16 tile). It does not fit the group as it stands, for reasons in the survey data:

1. **Its outputs are read by later async passes** (h178 survey, "read by"): `0x1df60f947c0` (512x512 fmt 41) by `bdf438d5731d36cc` and `9809b8d965b04935`; `0x1df60f94fa0` (512x512 fmt 16) by `a2f1004f8d6d7aad` and `9809b8d965b04935`;
   `0x1df60f95320` (512x512 fmt 41) by `a2f1004f8d6d7aad` (and `98fe5b1547cc06de` writes the last two as well). A job at the end of the submission would run after those readers: the same wrong-position problem the audit exists for (it would refuse the
   group). A job in front of the list would run before its inputs exist.
2. **Its inputs are not outputs of the group, and no surveyed pass writes them:** `A0` 256x256 / 512x512 fmt 42, `A4` and `A8` 256x256 / 512x512 fmt 2, all `flags 0x300005` ("render/unordered/depth target flags"), one pair per call
   (two calls: 16x16 groups on 256x256 and 32x32 groups on 512x512, so the group's 256x256 assumptions would also have to become per-program sizes). They are textures the interop can name (`title_record_texture`), but what writes them (draws on the graphics queue? CPU?) and
   when is unknown.
3. **The chain continues:** `98fe5b1547cc06de` (CS_Accumulate_VelXYZOnly) accumulates into the textures ee153b writes, `f64bac83df2ea939` (30 inputs, 4096 groups) feeds it, and the MinMax programs read the result; the
   1x1 maximum (resetmax's textures) is only the last of its outputs. So ee153b is the middle of a longer async chain, not a member behind the displacement passes. **Resetmax therefore stays the registry's pass at the cut**, and does not join the group.
4. Our root signature carries 2 shader views, 2 unordered views and one constant view; ee153b needs 3, 5 and 3 (a generalisation of `Prog`/`Gpu`, not a difficulty).

What would be needed: the draws and the next frames in a survey (to see who writes `A0/A4/A8`), then a group from `f64bac83df2ea939` through `98fe5b1547cc06de` and the MinMax programs, with a position inside the list that the list layer does not offer (off limits) or all readers in the group.

### Interop reads added in this step

`pc_interop::title_record_placed` / `PlacedTexture` (decode of a placed record: `descriptor::view`'s answer, `resource::placed_layout`/`element` arithmetic, `larp-formats` layouts: pure after the view) and, on the background thread,
reads of title memory through `titlemem` (cached page check, exact check for the noise) plus `host_device` (to make our texture). Nothing else; no new lookup in the emulation's texture caches.

### Tests (all in `cargo test -p hustler-pc`, 211 pass; `larp-gpu` `placed_tests` 2)

`ocean::tests`: the noise is described and judged by what it holds (min/max/mean/distinct, zero, constant); **the route on this machine**: title memory tiled the console's way -> the background read -> detiled to the rows that were tiled -> a texture of ours,
a change in the bytes is noticed by the hash, all-zero / one value / unreadable memory refuses stage 1 with the reason and a good read lifts it; the group on the GPU now starts with stage 1 (noise uploaded by the job) and its check compares five programs'
outputs equal with non-zero engine outputs. `passes_source`/`passes_program`: stage 1's source tied to its rebuilt program, its dxc compile, its records (srv 0, uav 1, cbv 2) pinned.

### Unverified without the game

The noise's real format, contents and whether the memory is CPU-readable (the line above says); that detiling matches the console's layout for that texture (the layout library is the emulation's own, and the tile/detile round trip is tested, but not against real title bytes);
that the title does not rewrite the noise in the middle of a frame (the hash looks every 250 ms); everything of section 11 that needed the engine.

## 13. After the first beach run (h193): what the check compares, and no work on a title or submit thread

h193: the check compared frames the engine rewrote (a frame of 18 members: 6 FFT_X, 6 FFT_Y, 3 + 3 displacements; `MEMBERS` was 16), so the comparison was biased to incomplete
frames; the audit named record addresses; `Gpu::new` ran under the frame's lock at ExecuteX (1.88 s); the end job spent 10 ms in the comparison. Changes (code `ocean.rs`, `bg.rs`):

1. **`MEMBERS` = 32** (descriptor heap 3 slots x 32 x 4, upload 32 x 256 B per slot follow). Test `a_frame_of_eighteen_members_runs_in_order_and_compares_the_last_writes`: stage 1, four rounds of the four programs and one more FFT_X
   (18 members, textures reused between rounds), a replacing run, then the same frame as a check.
2. **What is compared** (`left_out`, pure, tested): the engine's texture holds the frame's LAST write, so a texture is compared only if the last recorded writer in the frame is ours and no member the engine runs comes after it;
   a frame with any unrecorded member compares nothing (what it writes is unknown). The outputs left out are counted by reason, per program, in the statistics line (and the first frames' lines): `history not yet the engine's`,
   `another dispatch also writes it`, `the last writer in the frame is the engine's`, `a member the engine runs comes after our last write`, `a member of the frame was not recorded`. A texture written by several members is compared once, at the end.
3. **The first 6 compared frames are logged in full** (one `pc ocean check, a frame in full:` block each): per member the index, program, decision (`Ours`/`Engine`), short keys (`(ptr >> 4) & 0xffff` in hex) of the textures it reads and writes,
   and the **time constant** (row 0 `.x` of its staged constants, as float with its bits) and row 0 `.y` (as float and as uint); a member the engine runs says its constants were not staged; unrecorded members are listed with the number of
   members before them. Then per compared texture: equal texels of all, **non-zero texels in the engine's**, the largest absolute difference, the engine's largest magnitude, and the member (index) that wrote it last; a texture left out says why.
   This shows, without another run, whether the same constants/pairing reach the same outputs (the FFT_X pairs reading spectrum 0 twice into the same outputs).
4. **Float-aware difference** next to the bit compare, decoded by format (10 RGBA16F, 34 RG16F, 16 RG32F, 41 R32F, 54 R16F): per program the largest absolute difference and the engine's largest magnitude (a NaN pair of the same bits is no difference,
   a NaN against a number is infinite).
5. **Constants re-read at the end job** (`titlemem::copy` of each ours member's 112 bytes, compared with the copy staged at ExecuteX): the report counts the frames checked, the frames that differed, and the members; the first two differences are logged with the first differing word.
6. **The audit names programs by hash**: a hit queues `bg::name_reader`; the background thread calls `program_hash` and logs once per (hash, reads or has an unordered view): `pc ocean: audit: program <hash> reads / has an unordered view of (it may write) one of the group's output textures ...`.
   Once the group is refused (said once) only one async dispatch in 64 is audited (the audit cost 12 us a dispatch).
7. **No set-up on a title or submit thread**: the PSOs, root signatures, descriptor heap, slots' lists are built by `bg::ocean_gpu` on the background thread (`build_gpu_job`, requested by the first member dispatch, retried after 5 s on failure); until `GPU` is set every
   frame is the engine's (`device objects not made yet` in the report). `stage` only reads the `OnceLock`; the group's state mutex is gone (said counter is atomic).
8. **The comparison runs on the background thread** (`Gpu::compare_ready` via `bg::compare`, queued by `at_end` and when the slot ring is full; a frame's slot is released after its comparison); the end job only records, executes and signals.

Not changed here: the end-of-submission position (the audit refused the group; replacing needs the job in front of the list, which needs stage 1 ours: the next step).


## 14. The order log (`LARP_PC_ORDER=N`, `order.rs`)

Observation only: nothing is skipped, changed or waited for; the engine's dispatch is made by the hub as always. Off (the default) it costs
one relaxed load per dispatch (`order::after`), one compare per graphics root flush (inside the thunk's existing two) and one load per
`ExecuteX`, submit job and host-queue call. `LARP_PC_ORDER=N` captures N whole engine frames (2 and up; `1`/`on` means 3; at most 60). The
capture starts at the first present after P2 (`1a61a99e8379f7d6`) was dispatched with a disturber count above 0 that `count_fits` accepts 300
times, or at the first present after `LARP_PC_ORDER_AFTER` seconds. Title threads only copy plain memory into one bounded buffer (400000
events, `try_lock`: a busy buffer drops the event and counts it); programs are named, records classified and the text written on the
background thread (`bg::order_write`), after the frames and 3 more presents (the lists of the last frames are submitted later). One log block
per engine frame, in order, then the summary.

Seams used (all ours): the dispatch hub (slot `Order`, last; `Call.sites`, `order::after` after the engine's dispatch), the graphics root flush
thunk (`order::draw`), `Hub::find` of `instream.rs` (called at every ExecuteX while capturing: `waiting()` answers true; needs
`LARP_PC_INSTREAM=1` with QUEUES and SUBMIT), `submit.rs` (`PcSubmit::submit`), `queues.rs` (`execute`, `signal`, `wait`, `frame`). One shared
sequence number orders all of them. Read-only interop used on the background thread: `title_record_survey`, `title_record_constant`,
`title_record_texture` (only when the emulation already has a host copy: the tracker's layouts) and `program_hash`; nothing in the emulation
is bound, filled or waited on.

One example of each line kind (values made up, shape real):

```
pc order, engine frame 1 (present 18234), part 1:
L0x2a400 draws 12: render/depth targets [texture k=f954 1920x1080 fmt 10 flags 0x300001 layout 5 | texture k=a1c0 1920x1080 fmt 45 flags 0x300002 layout 9]
D812 t7168 async ctx 0x1df60f954e0 list 0x2a900 program 1a61a99e8379f7d6 (record 0x1e0a5c0) groups [64, 64, 1] site title+0x2951ba roots [0x2, 0x0, 0x0, 0x0]
    srv t1 r0: buffer 128 bytes at 0x1f2a00000
    uav t1 r1: texture k=5e10 512x512 fmt 16 flags 0x300004 (unordered view) layout 3
    uav t1 r2: texture k=7a70 512x512 fmt 16 flags 0x300004 (unordered view) layout undefined
    cbv t1 r3: constant view 112 bytes at 0x2ff30040; bytes hashed at the dispatch 1a2b3c4d and at ExecuteX 1a2b3c4d (same)
    P2 at the hook: ctx+0x47100..0x47140 00000000 ... ; records uav1 [00000005 0000001c 00000001] uav2 [...] cbv3 [...]
    P2 right after the engine's own dispatch call: ctx+0x47100..0x47140 ...; IDENTICAL to the hook's: the engine writes none of them inside the call
S3011 t7168 ExecuteX on host queue 1 (compute): lists [0x2a900, 0x2aa40], made into [0x1e91000, 0x1e91400]
J3012 the submit worker took a Lists job with 2 list(s)
Q3013 host queue compute: execute 2 list(s)
Q3014 host queue compute: signal value 4411
Q3015 host queue graphics: wait value 4411
pc order, summary: async list shape 0: 31 list(s) (first in frame 0 at 0x2a900), 4 dispatches, 3 distinct programs: [1a61a99e8379f7d6 x2, ...]; inputs from outside the list: 5 texture/buffer key(s) [...]; found in a submission: 31 of 31; outputs that later lists of the same submission read: k=5e10 <- 98fe5b1547cc06de+...
```

Reading it: a `D` line is a compute dispatch at its hook (`t` the thread id, `async`/`gctx` the queue's context kind, `list` the title's recording
list, `site` the title code that called the dispatch function, `roots` the first 4 root-constant dwords at the queue's own offset); under it one
line per table entry the program uses (`srv`/`uav`/`cbv`, table, record): texture (short key = resource address bits 4..20, size, DXGI format,
bind flags, and the layout the tracker holds when the block is written, or `undefined`; `undefined (no host copy yet)` when the emulation has
none), buffer (address and bytes of the view), constant view (address, bytes, and two hashes of its bytes), placed texture, `null`, `lazy`
(the record exists only after the engine's own resolver, which is never called), `unreadable`, or `unresolved: <why>` (a view the survey's
decode cannot name). An `L` line gives a list's draw count and its distinct render-target and depth records read the way the survey reads them
(the view objects' records at +0x18); a target that cannot be read is left out and counted in the line. `S` is an ExecuteX (the title's
list pointers, and the pointers they were made into if different), `J` a job the PC submit worker took, `Q` a call on a host queue with its
timeline value: this is where to see whether the list holding a dispatch is in the submission and on the queue our job is attached to: its
`list` pointer appears in an `S` line, and the `Q` lines after it (same sequence numbering) are what that submission did on the host queues.
The summary names each async list shape (its sequence of program hashes): how many lists, the distinct programs, the number of inputs read
before any dispatch of the list wrote them (outside inputs), how many of its lists were found in an ExecuteX, and the outputs written in the list
that a later list of the same submission reads, with the reader programs.

What cannot be seen, and why: the commands of a list other than dispatches and the draw count (the engine's lists are recorded in the
emulation; nothing there is read); copies, clears, indirect dispatches and barriers; a draw that does not pass the graphics root flush; the
layout of a texture at the dispatch (only the tracker's layouts at the time the block is written, because that read goes through the
emulation and runs on the background thread); a texture's contents; a record the survey's decode does not name (`unresolved`). The hash of a
constant view is of its first 4096 bytes and exists only when its pages are known readable (`-` otherwise). The two reads of P2 are made
by the dispatch hub's `after` call, not by the log itself, so they bracket exactly the engine's own call (a dispatch another subscriber
skipped or had made first says so). Without `LARP_PC_INSTREAM=1` no `S` lines exist and the summary's "found in a submission" is 0.