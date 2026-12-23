# Native binding and native table fills in the deferred stream (`LARP_NATIVE_DEFER=1`)

State: first step written and unit tested, **never run** (no game was started for this work). Off by default. With
`LARP_NATIVE_DEFER` unset nothing changes, except one neutral edit to the `ROOT_VIEW` op (see "What is implemented").
Line numbers are for the tree this was written in (worktree of commit 9dccad0dd plus this change).

## 1. How the old path defers recording, and where native binding turns it off

Names: "thin" = the deferred list recording (`crates/larp-gpu/src/list/thin.rs`). `LARP_DEFER_LISTS`, default on.

- A title list is made as a front: `new_list` (`list.rs:877-894`) checks `thin::on()` (`list.rs:888`), builds the list with the
  thin function table (`Made::Front`, no host list, `list.rs:913-952`) and calls `Front::begin` (`thin.rs:257`).
- Every list method of the thin table (`MINE`, `thin.rs:2528`; table build `thin.rs:2512`) only appends its arguments, and
  copies of what they point at, to a stream of `u64` words: `Front::put` / `put_with` (`thin.rs:272`, `thin.rs:284`). Every
  384 words (`CHUNK`, `thin.rs:60`) `hand_over` (`thin.rs:328`) moves the chunk to the recording's `Inner` and puts the
  recording on the `READY` queue for the worker threads.
- Workers: `start()` (`thin.rs:1380`) makes `threads()` threads (half the logical cores, 2..8) named `larp-list-N`. A worker takes a
  recording, `run_inner` (`thin.rs:1124`) takes its chunks in order and `translate` (`thin.rs:2375`) replays each op through the
  ordinary list methods (`state::*`, `with_state`) on a hidden "back" list of ours (`back_list`, `thin.rs:1315`; the host list is opened by the stream's first op, `RESET`): the host
  command list, `draw::State`, pipelines, descriptor work all happen there. `CLOSE` ends the recording.
- Submission: `queue.rs:1447` calls `thin_submitted` -> `submitted` (`thin.rs:1552`): it closes each front, marks the batch
  `required`, runs queued recordings inline on the submitting thread, waits for the rest, and replaces each title list by its
  back list. This is where the old path merges work (the ~4 submissions / ~20 lists a frame).
- Calls not written down reach the list through `with_state` / `host_list` (`list.rs:156`, `list.rs:208`), which call
  `thin::for_external` (`thin.rs:1479`): it hands over what is written and waits until it is translated, so such a call
  keeps its order.
- Title-thread facts the stream takes at the call: `tablefill::noted(handle)` (a thread-local note, `tablefill.rs:109`) goes
  into the `TABLE` op (`thin.rs:2204`); a root view's size (`rootsize`) goes into `ROOT_VIEW` (`thin.rs:2226`). Global
  (persistent) tables the title rewrites once a frame are protected by per-table, per-worker RwLocks: `drain` (`thin.rs:1725`) /
  `table_writing` (`thin.rs:1790`, called from `tablefill::will_write`) on the writer, `reading` (`thin.rs:1812`, via
  `list::table_reading`) on a draw.

**Where native binding disables it:** `thin::on()` (`thin.rs:72`), in the `OnceLock` initialiser, returns false when
`crate::draw::native::enabled()` (that is `LARP_NATIVE_BIND=1`, `draw/native.rs:19`). The comment there says native heap
changes and draws must reach the open D3D12 list at the title's call "while the descriptors are current". So with the native
bind every list is a `Made::Title` list with a host list, and each title call runs the whole translation on the title's
render thread: `set_heaps` -> `native_bind.set` (`draw.rs:4732-4744`), the `title_view` / `title_constants` setters
(`draw/native.rs:455-524`, which already call `SetGraphicsRootDescriptorTable` family on the host list), and
`draw` -> `State::binding` (`draw/native.rs:526`) -> `decide_with` -> `Bindings::base` -> `descriptor::native::table`
(`native.rs:5143`) -> `ring_copy` (`native.rs:2562`). Without the thin path there is no worker, no merged submission and no
inline stealing at submit time: ~200 lists and ~19-27 submissions a frame.

The fill: the title's fill function is detoured (`apps/larp/src/hooks.rs:1603-1615`); after the title's own fill it calls
`tablefill::filled` (`tablefill.rs:79`), which with `LARP_NATIVE_DESC` calls `descriptor::native::filled` (`native.rs:4754`)
synchronously: decode each entry's record, make or copy the host descriptor into the CPU-only staging heap, store the slot.

## 2. Design

Idea: the title's thread does a cheap capture and appends to the list's stream; the worker that already records the host list
does all descriptor work and the native binds, in stream order.

1. **Stream order is the correctness tool.** A table's fill and its bind are one call on one thread. The fill leaves a note
   (`tablefill::NOTE`) that the very next bind of that address takes. So the stream gets `FILL(table, layout[, snapshot])`
   written by the bind, immediately ahead of its `TABLE` op, in the same list's stream. The worker replays
   `native::filled` at `FILL`, then `set_table_noted` at `TABLE`, then the later draws find the slots made. Draws of
   other lists never read this table (the title forgets its cached tables at list begin and kick; `tablefill.rs:1-22`).
2. **Nothing but the note is read late from the title's thread.** `heaps` (`HEAPS` op), root constants/views (plain ops and
   `ROOT_VIEW`), pipeline and draw ops are already in the stream. The native setters (`title_view`, `title_constants`) run on the
   worker through the same `state::*` functions. Needed fix found: `ROOT_VIEW` called `set_view`, not `title_view`, so the
   native "kind of setter" (`native_bind.kinds`) was never recorded for SRV/UAV roots and a native bind would have refused
   them. Fixed (it now carries a UAV bit).
3. **The title may rewrite a table page after the fill but before the worker runs?** The assumption in `thin.rs:25-35` is that
   it must not: on the console the card reads tables when the list *runs*, so the title keeps a table's memory unchanged until
   the list has run, and a submission waits until its lists are translated. Under that assumption the worker may read the page
   (records) itself. The snapshot the brief asks for is cheap (12 bytes a slot, usually 6 slots: ~72 bytes) and removes the
   assumption for the *records*; it does not remove it for the other late reads (the staged slots, the view list, the host
   texture). So: step 1 only *measures* the assumption (`LARP_NATIVE_DEFER_CHECK=1`, snapshot at bind time, compared by the
   worker); step 2 (below) makes the worker decode from the snapshot.
4. **Persistent (global) tables** are rewritten once a frame through `CopyDescriptorsSimple`. A native bind of one reads
   the host heap's slots, so the worker takes `list::table_reading(i)` around each table check (`draw/native.rs:112`), one table's
   lock at a time (a rewrite takes them in any order, so a reader must never hold two). Same locks the old path's draws use.
5. **Resource lifetime and texture events.** Slots made at the worker see the host texture as it is then, which is newer or equal;
   a hole (texture not yet on the host) is retried once a frame already (`LARP_NATIVE_RETRY`). A view-list entry the title
   released between fill and worker gives `view_at` -> None, a hole, so the draw is refused natively and goes through the old
   binder; counted (`FILL_LEFT`). The lists hold what they bind: `list.hold(heap)`, `list.hold_table(lease)` act on the back
   list at the worker, and `Front::retain` pins COM pointers carried by ops. Texture uploads are emitted ahead of the lists at
   submission (`texevents`), unchanged.
6. **Heap feed / write declarations.** Feeding native memory (`heapfeed`, `LARP_NATIVE_MEM_FED`) and the WC heap
   (`LARP_NATIVE_WC`) are driven by title events, not by list calls; a bind only needs the memory window (`nativemem::inside`) to
   exist when the worker runs, which is later than the call. Write declarations (`declare_writes`,
   `draw/native.rs:607`) run in the bind on the back list, so they now happen at the worker's time, still before submission.
   Not verified in a run: root constants views of ring memory (`LARP_NATIVE_CBV_SNAPSHOT`, not found in this tree under that
   name) must be read at the title's call if any code copies constant bytes at bind time; check before trusting.
7. **Ring.** `ring_copy` (a per-frame ring of the shader-visible heap, leases held by the recording until its last submission)
   now runs on workers. A recording translated after the next frame began copies into the new generation and holds the lease,
   which is what the lease is for; watch the ring-full counters.
8. **What stays on the title's thread:** the title's own fill (it must), the `NOTE`, and with step 2 the snapshot copy.

## 3. What is implemented (all behind `LARP_NATIVE_DEFER=1`)

Switches (`crates/larp-gpu/src/nativedefer.rs`): `LARP_NATIVE_DEFER=1` (needs `LARP_NATIVE_BIND=1` and `LARP_NATIVE_DESC=1`, else
warns and stays off); `LARP_NATIVE_DEFER_FILLS=0` keeps fills on the title's thread (binds-only step, to tell the steps apart);
`LARP_NATIVE_DEFER_CHECK=1` adds the snapshot compare.

- `thin::on()` no longer returns false for native binding when the switch is on (`thin.rs:75-81`). **This alone moves the native
  binds (the ~16%) to the workers and brings back the merged submissions.**
- `ROOT_VIEW` op carries a UAV bit and the worker calls `title_view` (`thin.rs:2226`, `thin.rs:2450-2457`). Neutral with native
  binding off (`title_view` starts with `set_view`), so it is on for everyone.
- `Bindings::base` / `twinless` / `declare_writes` read persistent tables under `table_reading` (`draw/native.rs:85`, `:112`, `:607`),
  with `tablefill::persistent_covering` (`tablefill.rs:414`).
- Deferred fills: `tablefill::filled` holds the layer's part (`nativedefer::hold`, `tablefill.rs:100`; per-thread `Pending`,
  `nativedefer.rs:103`); the bind takes it (`thin.rs:2204`), `Front::put_fill` (`thin.rs:310`) writes the `FILL` op (`thin.rs:1960`);
  the worker runs `nativedefer::run` (`nativedefer.rs:231`, `thin.rs:2458`) = `descriptor::native::filled`. A fill with no bind is
  made at once when the next fill displaces it; a table over 64 slots is made at once.
- Counters and the line `native defer frame N, in 300 frames: ...` (`nativedefer.rs:307`, called from `draw/native.rs:790`).
- Tests (`cargo test -p larp-gpu --lib`, no GPU): `nativedefer::tests::*` (switches, held-fill hand-off and displacement, op words
  round trip, short/oversize words, changed-page count, counter text), `tablefill::covering_tests`,
  `thin::scheduler_tests::a_native_fill_op_keeps_its_place...` and `..._does_not_collide...`.

## 4. How to test it in a run

Env: the native set from the brief plus `LARP_NATIVE_DEFER=1`. Order of runs: (a) `LARP_NATIVE_DEFER=1 LARP_NATIVE_DEFER_FILLS=0`
(binds only), (b) plus fills, (c) plus `LARP_NATIVE_DEFER_CHECK=1` once.

Log lines at start: `native defer: native binds and table fills are made in the deferred list stream`, and the existing
`deferred lists: list calls are written down...` (`thin.rs:1453`). Watch:
- `native defer frame N`: `written into a stream` ~ fills/frame (~62k with the title's load, over 300 frames), `made by a worker`
  equal to it, `displaced` and `past 64 slots` near 0, `unreadable ops` 0. With CHECK: `with a changed page` must be 0 (else the
  title does rewrite pages and step 2 is required before shipping).
- The existing `native binding frame` lines (`draw/native.rs:788+`): bound / hole / stale counts should match a run without the
  switch; a rise of `hole` or `stale` means the late read finds views the early one did not (or the reverse: fewer, which is good).
- `descriptor::native` fill counters (`FILL_MADE`, `FILL_LEFT`) in its line, `LARP_NATIVE_PERF` timers: `T_FILL` on the title
  threads should fall to the note-taking cost.
- `LARP_THIN_TRACE_MS` / `LARP_SUBMIT_TIMES`: translation time per submission; the submitting thread will now wait on the workers.
- Picture: compare screenshots with and without; fps; GPU stays ~12 ms, CPU should fall.
Do not run with `LARP_DEFER_LISTS=0` (the switch then does nothing and the fills stay synchronous).

## 5. Risks

- Never run. The change makes native binding and the thin path meet for the first time; whatever the author of the `thin::on()`
  guard saw ("descriptors are current") is not reproduced here. Treat as a hypothesis test.
- Stale reads: a title that rewrites a pool page or a view before the worker runs (the check counts the first; the second is not
  counted). Holes become draws through the old binder, so wrong-but-not-crashing is the expected failure.
- Deadlock: a worker holds a persistent table's read lock while `ring_copy` may wait for a free ring generation; the title's rewrite
  waits for the write lock. If the ring can block, a stall shows as a hang at the rewrite (`thin_drain`). Not seen, not excluded.
- `reading` calls `persistent_covering` on every table bind (binary search over ~62 entries): small, only with the switch.
- The deferred path adds latency before the host list can be submitted; frames are paced by the slowest list.
- Chunk-boundary effects: `FILL` can land in a chunk a worker starts before its `TABLE` arrives; ordering is preserved
  (chunks are replayed in order), but the worker may stall waiting on the next chunk like any recording.
- `LARP_NATIVE_CBV_SNAPSHOT` could not be found in this tree; if a variant of it copies constants at bind time on the title's
  thread, that copy now happens late.

## 6. What remains

1. Run (a), (b), (c) above and read the lines. Fix whatever the first run shows.
2. Step 2, the real snapshot: make `native::filled` take the records as an argument (it reads `read_record::<3>(heap.handle(index))` in
   `decode` (`native.rs:3592`), `record_key` (`native.rs:4340`), `slot_for` (`native.rs:4463`) and `batch::fill` / `tables.rs` hashing)
   so the worker never reads the page; the `FILL` op already carries the records (check mode).
3. Fill only the slots the title wrote (layout entries) from the snapshot, then drop the page read in `table()` (`native.rs:5143`,
   `record_key(heap.handle(first + k))`) for transient tables.
4. Per-thread counters instead of shared atomics if the counting shows in a profile.
5. Decide whether `LARP_NATIVE_DEFER` should change the `adapt` auto mode (`thin.rs:107`).
6. If run (a) alone is enough (binds off the title threads), keep fills synchronous: they depend on view-list state that is only
   certain at the title's call.
