# PC passes in the stream: M-A stage (c), `LARP_PC_INSTREAM=1`

Default off. Needs `LARP_PC_QUEUES=1` and `LARP_PC_SUBMIT=1` (`docs/PC_QUEUES.md`); without them it logs
`pc instream: ... needs ...` and the passes stay on their publish path (`docs/PC_PASSES.md`). Spec:
`WORK\ref\clean\native\M_A_SUBMISSION.md` (stage c, "in-stream (preferred)"), `M_A_STAGE_B_AUDIT.md`.
Only P2 runs in stream now; P1 and the sky LUT can take the same path (see "Adding a pass").

What this replaces: the publish path ran our list at the engine's publish with a CPU fence wait (0.8 fps, the
engine's frame heap overflowing, int3 at +0x31f50). In stream there is **no CPU wait and no fence against the
title's work**: the pass is a job in the title's own submission order on the PC submit worker, on the same host queue.

## Switches

| Switch | Meaning |
|---|---|
| `LARP_PC_INSTREAM=1` | P2 (and later P1/sky) run in the stream. Needs QUEUES and SUBMIT. |
| `LARP_PC_P2=1` | P2 replaces the engine's dispatch (the engine's is skipped once the pass is recorded). |
| `LARP_PC_P2_CHECK=1` | The engine's dispatch is made; ours runs into a texture of ours; the two are compared on the worker. |

`_CHECK` wins over the plain switch. Combining with `LARP_PC_SKYLUT*`, `LARP_PC_SKY*`, `LARP_PC_SURVEY` works now: the
dispatch hooks are one hub (`docs/PC_PASS_PIPELINE.md`). More passes run in the stream from the pass registry
(`passreg.rs`).

## The path, step by step

1. **Dispatch** (`passes.rs`, the `cctx_dispatch` detour, unchanged): the pass is recorded (program found by hash,
   views, root constant, the list the dispatch is recorded into at `ctx+0x12348`). The two texture records are also
   resolved to `pc_interop::TitleTexture` (the emulation's host texture plus a read-only handle on its layouts). The pass
   goes to `instream::Hub::register(list, P2Pass)`; PC mode returns "skip", so the engine's dispatch is not made.
2. **ExecuteX, on the title's thread** (`queue.rs` `execute`, `larp_gpu::instream::find`): the hub is asked, with one atomic
   load when nothing waits, which of the submitted lists hold a recorded pass (matched against the title's pointers and
   against the lists of ours they became). For each: `stage` = the engine's moment. The CPU-written inputs (the 32
   constant bytes from the arena, the disturbers if the view is not null) are copied into a slot of upload memory of ours,
   and a ticket is given. Nothing waits. A pass that finds no free slot or whose memory is not readable is **lost** (counted).
3. **Cut** (`queue.rs` `submit_in_stream`): the submission is given to the PC worker in pieces, in order, in the title
   thread's one call: the lists in front of the cut (a normal `Ahead`), a `Kind::Pass` job, the lists from the cut on (a
   normal `Ahead`). With several cuts, one job each. Because the line's order is the title's order across all queues, the
   job runs after everything the title gave before it and before everything after.
4. **Run on the worker** (`Hub::run` -> `P2Pass::at_cut`, under the submission lock like `Host::run_own`): the list is
   recorded now, so the two textures are bracketed by the layouts the lists in front left them in
   (`TitleTexture::layouts`: the emulation's `HostTexture::layouts`, updated when each list is prepared):
   enhanced `Barrier` from that layout to unordered access (none if it already holds it: layouts 3, 20, 26), a global barrier
   before and after (an `ExecuteCommandLists` boundary alone does not order UAV work), the dispatch, the barriers back.
   The list is executed on the same host queue (`Slot::execute` = `residency::execute`, the layer's one choke point) and
   a fence of the pass's own is signalled behind it (`queue_port::signal`) for the slot's life only.
   The next signal the emulation makes on that queue goes behind our list, so a queue that waits for it sees its writes.
5. **Check** only: a second job (`Hub::end` -> `at_end`) behind the submission's last list copies the engine's output
   (bracketed to copy source and back) into the slot's second readback; our result was copied into the first at the cut.
   The worker polls the pass's fence at each later pass (`P2Gpu::poll`, non-blocking): when the end job's value has
   passed, the two readbacks are compared texel by texel (`check::compare_texels`) and `pc p2 check (in stream):` is logged
   per 300 compared frames (same fields as the other windows: texels compared, equal, max difference, first differing).

Slots: 8 (`SLOTS`), each = upload memory (256 bytes of constants + up to 1 MiB of disturbers), 3 descriptors, two
lists (cut and end), two readbacks in a check. A slot is busy until the fence passes its last use (and, in a check,
until compared).

## Where exactly it stands (read this before judging a picture)

The cut is at a title **list** boundary, not inside a list: the pass runs in front of the list that holds the dispatch.
Cutting inside a list means changing how that list is translated (`list/thin.rs`, off limits); the emulation already cuts
lists only at memory-value waits. The counters say how far this is from the dispatch: position "first list of the
submission" / "a later list", and the mean index. What the pass reads (`prev`, the accumulation) is what the lists in
front of it wrote; what the lists in the same list in front of the dispatch (title barriers, other dispatches) did to the
two textures is not seen. If the log shows the dispatch's list is large and writes either texture before the dispatch,
this granularity is wrong for the pass and the next step is a cut in the list layer.

Second: if the title queue holds earlier submission parts (waiting for a fence or a memory value, the emulation's held
lane), our list runs in front of them on the host queue though behind them in the title's order. Counted as
`late ... ran with held title parts behind`.

## Counters and log (every `LARP_PC_QUEUES_EVERY` presented frames, default 600, after the `pc submit` line)

`pc p2 in stream: passes recorded R, staged at ExecuteX S, executed in stream X (end jobs E), position: in front of the
submission's first list A, of a later one B (mean index m of n lists); late L (ran with held title parts behind H, never
submitted T); lost Z (no slot, staging failed, run failed, submission not split, unknown ticket); waiting for their lists
now W; CPU waits on the title's threads 0`. Totals with the change since the last line in `(+n)`.

- The first 8 positions are logged in full: `pass 17 ran on host queue 1 in front of list 3 of 5 of its submission`.
- `late`: H = in front of held title parts, T = the list that holds the dispatch was not submitted within 512 submissions
  (the pass is dropped; expect 0).
- `lost`: expect 0. `no slot` = more than 8 runs in flight or uncompared; `staging failed` = title memory not readable or no
  lists; `run failed` = a barrier layout was undefined (the title's last barrier left the texture's contents undefined) or a D3D12 error;
  `submission not split` = the submission could not be given in pieces (only without the PC worker).
- The `pc submit` line shows `in-stream passes` per frame (the `Pass` job kind). `pc queues` signals include the pass's own fence signals.

## How to run (owner)

`LARP_PC_QUEUES=1 LARP_PC_SUBMIT=1 LARP_PC_INSTREAM=1 LARP_PC_P2_CHECK=1` first. Expect after setup: `pc p2: set up: ... in the stream`,
per frame `executed in stream` = `recorded`, `lost 0`, `late 0`, then `pc p2 check (in stream): ... texels compared == texels equal,
max difference 0`. Then `LARP_PC_P2=1` instead of the check: the engine's dispatch is skipped, `pc p2: ... engine's dispatch skipped`
rises, the frame must not slow down (compare the `pc submit` latency and depth with INSTREAM off) and the picture must not change.
A non-zero difference with `in front of a later one` positions is the list-granularity limit above.

## Tests (`cargo test -p hustler-pc`; no game; GPU ones skip without a device)

- `instream::tests`: the hub finds a pass in the list that holds it (raw or made pointer), stages it once, answers "nothing waits"
  afterwards, two passes in one submission, a pass that cannot be staged is lost and not cut, a pass whose list never shows ages
  out (late + lost), a dropped ticket gives the pass back; the layout bracket (a layout that holds the use gets no barrier, others
  get one and the exact reverse, per-subresource ranges, undefined is refused).
- `instream_p2::tests` (real GPU, run with `HUSTLER_D3D_DEBUG=1` for the debug layer; no messages at hand-off): a check runs
  the whole path through a `Slot` on a real compute queue (stage, cut, end job, compare after the fence, 3 frames, equal texel for
  texel), the enhanced-barrier path from the common layout, the output texture is written in stream (equal to the texture it adds
  to, which stays unchanged), the slot ring runs out (`NoSlot`, lost, not waited for) and gives a slot back.
- Not covered by a test: `larp_gpu::instream::find` and `queue::submit_in_stream` (they need the title's queue objects);
  `cargo check -p larp -p larp-gpu --tests` builds them.

## Boundary kept

Not touched: `list/thin.rs`, `heapfeed*`, `apps/larp/src/heap_events.rs`, `shadow.rs`, `descriptor/host.rs`, the old binder.
Changed in `larp-gpu` (all submission-side seams, behind the switch; the code path is identical with it off): new
`instream.rs`; `queue.rs` (`execute` asks `instream::find`; `submit_cut` takes the cuts; new `submit_in_stream`, `held_empty`);
`submit_port.rs` (`Kind::Pass`); `submitahead.rs` (`Work::Pass`, `push_pass`); `host.rs` (`run_in_stream`, `queue_list_type`);
`pc_interop.rs` (`TitleTexture`, `title_record_texture`, read-only). In `hustler-pc`: new `instream.rs`, `instream_p2.rs`;
`passes.rs` (register instead of publish when the hub is active), `passespc.rs` (some helpers `pub(crate)`), `submit.rs`
(the fifth job kind in the counters), `queues.rs` (one report call), `lib.rs`.

## Adding a pass (P1, the sky LUT)

Implement `instream::InPass` (`kind`, `stage` on the title thread: copy CPU inputs, take a slot; `at_cut` on the worker:
record, `Slot::execute`, signal the pass's own fence; optional `wants_end`/`at_end`; `abandon`), wrap its title textures in
`Layouted` (`TitleTexture` already is) and call `Hub::register(list, pass)` from the pass's dispatch hook. The hub, the cut,
the counters and the log are shared. P1 writes a PC-owned buffer (`res.rs`): no layout bracket, only the global barriers.
The sky chain's constants come from several buffers at the publish today (`sky.rs`); its `stage` copies them the same way.

## Open until a run

1. Whether the list pointers recorded at `ctx+0x12348` are the ones `ExecuteX` is given (the shadow's "every list pointer
   resolves" suggests so; both the raw and the made pointer are tried). If `staged` stays 0 with `recorded` rising and `late ...
   never submitted` rises, they are not.
2. Lists the engine re-submits without re-recording (the dispatch would be recorded once, the pass run once): the counters
   `recorded` vs submissions show it; PC mode would then keep a stale output.
3. The position index (above) and the held-lane count on the real frame.
4. `LARP_PC_QUEUES` contract checks: the pass's fence signals count under the queue's signals but the fence is not owned by the
   port, so it is not checked.

## After h184 (1.4 fps, undefined layouts): what changed

Logs: `WORK\ref\clean\native\instream_s184p2*.txt`. Facts read from them: the title frame is a steady 655-680 ms (four 0.8 ms generated
presents, then one 666 ms), with every layer bucket small (prep 5 ms, thin 0.3-4 ms, frame wait 4 ms, gpu wait 0, the worker runs
11 ms a frame and the title waits 1.4 ms at present), so the time is in no bucket; it starts when the first P2 is recorded; pass 1 ran
(layouts defined), every later pass was refused for an undefined layout before anything was recorded, so **no GPU work of ours ran in
the stalled frames**. The stall is therefore not the pass's GPU work, and a read of the code finds no CPU wait on the title's threads in
the in-stream path. Not proven. What was done:

1. **Timing counters for every step** (second line `pc p2 in stream, timing and health:`, every `LARP_PC_QUEUES_EVERY` frames):
   the P2 dispatch hook on the title's thread (every async dispatch it sees, ~600 a frame, with the engine's call inside), `register`,
   `find` at ExecuteX and the staging inside it (engine submit thread), the submission cut into pieces on the submit thread
   (`larp_gpu::instream::split_stats`), and on the worker: the wait for the submission lock, the cut job, the end job, the check's poll.
   Each as count x average us, max us. A worker job over 5 ms logs a warning. Reading it: if the dispatch hook's average x ~600 is
   ~600 ms, the hook is the stall (it is the one thing that is also in the publish path that ran at 0.8 fps); if find, stage or
   the cut are large it is the submit thread; if the lock wait is large it is the submission lock; if everything is small the stall is
   outside the in-stream path (bisect with `LARP_PC_INSTREAM=1` and both P2 switches off: nothing is registered, so a slow run is not ours).
2. **Order of `dlssfg::submitted(lists)`**: `submit_in_stream` called it after giving the pieces to the worker; the plain path calls it
   before. It is now before (a real difference to the plain path, harmless to the present as the worker is drained there, but a candidate
   for frame generation seeing the upscaler dispatch late).
3. **Undefined layouts**: a texture whose tracked layout is undefined in front of the cut is one the title transitions from undefined
   inside the list the cut stands in front of (the stage-in is a discard). Running the pass there would be before that transition (the
   title's barrier then discards what we wrote). The pass now **defers to the end job** (behind the submission's last list), where the
   tracker has the layouts the lists left (`Ran::Deferred`, counted); the end job is now always pushed. If a layout
   is still undefined there, the pass brackets it from and to undefined with no access, as the emulation brackets its own use of such a texture
   (`barriers::around_resource`; the debug layer accepts it, test `a_pass_runs_on_textures_the_tracker_has_as_undefined_on_this_gpu`). The
   old refusal is gone.
4. **The engine's dispatch is skipped only for a proven pass** (`Hub::may_skip`): in PC mode the first dispatches are kept (the pass runs as a
   probe, both write the output, the engine's last), the engine's dispatch is skipped once 64 runs of the kind in a row have executed (more than a frame holds, so one dispatch that fails every frame stays the engine's whatever the others do), and is made again
   from the next dispatch after any failed run. A frame whose run fails after the skip is still lost (the dispatch is already not in the list):
   counted `lost`. Counter `engine's dispatch kept while the pass was not proven`.

## 12-21: jobs keep the title queue's order when it holds parts

A title list that waits for a fence or a memory value is held on the CPU by the queue. A job of a PC pass used to go
straight to the host queue, so an end job overtook the lists it belongs behind and read what they had written a frame
ago (h192-h195: the engine's output was one frame older than ours on the ocean and on P2; the front job counted this,
the end job did not). `queue::pass_in_order` now puts a job behind what the queue holds, as one more held entry, and
the pass that releases the lists runs it. The log line says how often: `held behind parts of the title's queue and run
in order: front jobs F, end jobs E`. A streamed texture (its record holds a handle, not an address) is read once
through `PlacedTexture::streamed_mip0`.
