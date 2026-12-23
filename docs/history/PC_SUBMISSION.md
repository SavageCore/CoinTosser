# PC_SUBMISSION: M-A stage (a), the submission shadow

Crate `hustler-pc`, files `submit_hub.rs` and `submit_shadow.rs`; the plan is `WORK\ref\clean\native\M_A_SUBMISSION.md`
(section 5 is the spec of this stage, sections 1.2-1.4 the layouts used here). The stage **observes** the engine's
submission and changes nothing: no wait, no write to title memory, no call into the emulation's methods. It is the
measuring instrument for stage (b) (the PC renderer owning the queues and the submit loop).

## 1. The publish hub (`submit_hub.rs`)

The loader allows one detour per engine function. `+0x1f6330` (the publish of a batch to the submit thread; ten
arguments `queue, id, items, capacity, first, count, slot_sem, fence, store, value`) was detoured twice, by
`sky.rs` and by `passes.rs`, which therefore excluded each other and anything else that wanted the publish.

Now there is one detour, installed by the first subscriber, and a fixed list of subscribers called before the
engine's function, in the order **sky, passes, shadow**. Each subscriber's body is the body of its old hook minus the
call of the original (the hub makes that call): behaviour for `LARP_PC_SKY*`, `LARP_PC_SKYLUT*` and `LARP_PC_P1/P2`
is unchanged, including their log lines. Costs: three atomic loads per publish, and a `catch_unwind` around each
subscriber (a panic must not unwind into the title). The dispatch hooks are still one per function, so
`LARP_PC_P1/P2` still cannot run with `LARP_PC_SKY*` / `LARP_PC_SURVEY` (`PC_PASSES.md`); the shadow is the one new
thing that may run beside any of them.

## 2. Switches

| Switch | Meaning |
|---|---|
| `LARP_PC_SUBMIT_SHADOW=1` | Install the shadow (default off; nothing is installed or changed without it). |
| `LARP_PC_SUBMIT_SHADOW_EVERY=<n>` | A summary line for every n-th frame after the first three (default 600). |
| `LARP_PC_SUBMIT_SHADOW_AFTER=<s>` | The dot file's 3 frames start this many seconds after install (default 90). |
| `LARP_PC_SUBMIT_SHADOW_TRIGGER=<path>` | Instead of the time: start the 3 frames when this file exists. |
| `LARP_PC_SUBMIT_SHADOW_OUT=<path>` | The dot file (default `pc_submit_shadow.dot` in the folder of `LARP_LOG_FILE`, else the current folder). |

For the planned street-scene run: `LARP_PC_SUBMIT_SHADOW=1` alone; add `LARP_NATIVE_FENCE=1` and `LARP_NATIVE_LABELS=1`
only if the emulation's census counters (below) are wanted (they stay zero otherwise; they change the emulation's
behaviour, so that is a second run).

## 3. What is read, and how (`submit_shadow.rs`)

At every publish, on the publishing title thread, before the engine's function runs (the items are still the
consumer's to come):

1. **Record**: queue pointer, id, fence object, 56-bit value, store pointer. `id == 0xff` (shutdown), an empty batch
   and a ring of more than 0x1000 slots are skipped (any other capacity is read: the present publish uses a one-item ring).
2. **Items**: the `count` items from `first` of the 256-slot ring (two runs when it wraps, `ring_runs`), 0x50 bytes
   each, parsed by `parse_item`: `+0` kind (0 list, 1 callback, 2 present, 3 frame token), `+8` list, `+0x10`
   argument, `+0x18` callback object, `+0x28` marker byte, present: `+0x38` planes, `+0x3c` 8-byte interval config,
   `+0x44` credit byte, `+0x48` frame index (u64; width U). A callback's function is `vtable[0]` as title+rva.
3. **Join with the emulation** (kind 0): `pc_interop::list_syncs` returns what the list recorded: per part the waits
   `(address, compare, reference, mask)` and the bottom-of-pipe writes `(address, value | GPU/system timestamp |
   other, bytes)`, plus whether the part's host list is a compute list. Results: `Plain`, `Thin` (a
   `LARP_DEFER_LISTS` list, not read), `NotOurs` (counted: the check "every list pointer resolves").
4. **Fence word and progress**: `pc_interop::fence_word` gives the word the CPU polls (what vtable 0x60 returns) and
   its value; the consumer's last signalled value is read at the store pointer. Per queue per frame: how many
   published batches the consumer has not signalled (`progress`), how far the word is behind the publish
   (`behind`, 56-bit), and whether the consumer ever stands *ahead* of the producer (a stage (a) check that must
   stay 0).
5. **Value series** per fence object (`Series`): +1 (`+1`), same, skipped, back, values with bits above 56 set.
   Anomalies are warned (first 8).

### Threads and cost (reworked after the h180 run: 15.6 fps against 41)

The first version parsed every batch, joined every list with the emulation and hashed a graph on the publishing title
thread, and (worse) skipped every publish whose ring capacity was not 256, so the present publish (+0xcd72b0 uses its own
one-item ring) was never seen: no frame ended, so no summary, no dot, and the gfx fence looked like it went up by 2
(the skipped present publish uses the other value of each pair, one gfx batch + one present per frame).

Now the title thread (the hook) does only: a plausibility check of the arguments, one pass over the kind bytes of the
batch's items (scan: one or two byte loads per item, plus the interval config of a present item), ence_word (a table
compare and a load), one load at the store pointer, and a send of a ~100-byte record down an mpsc channel (no lock, no wait). A present
item advances the frame counter there (the hook that sees it). Only in a **captured** frame (capture_for: frames 0-2, every
EVERY	h, and the three of the dot, which the hook arms from AFTER/TRIGGER at a frame boundary) does it also copy and
parse the items and read what the emulation recorded for each list, because that must be done at the publish (the list is
recycled after the consumer runs it). The value series, frame accounting, graph, summary, dot, snapshots and the census run on one
background thread (pc-submit-shadow, below-normal priority). Late records of an earlier frame count only in the series
(late). The emulation's locks are 	ry_locked; the dot is one file write on the worker.
### Frames, the line, the graph

A frame ends at a batch holding a present item (kind 2; any ring capacity). In a captured frame the worker builds the label graph (`build_graph`) and counts its edges; the **summary line** (the first 3 frames and every `EVERY`th) shows per queue
batches / lists / markers / callbacks / presents / tokens, signals (= batches: one Signal each), list waits and
writes, lists not ours / thin / locks busy, the top callbacks, the interval configs of the presents, the series
counts, consumer-behind and GPU-behind maxima, consumer-ahead count, since-start totals, and the emulation census.

**Edge classes** (`classify`, in this order): (i) *fence word*: the wait's address is a word some published fence
reported; (ii) *masked / non-counter*: a mask other than all ones, or a compare other than `==`, `>`, `>=` (codes 3, 5,
7): no GPU form; (iii) *GPU counter*: a counter compare on a label some list ever wrote at the bottom of the pipe
(words, `address & !7`, across the whole run so far); (iv) *CPU-written*: a counter compare on memory no list wrote.
An edge runs from the latest list writing the label before the waiter in the frame's order (else the first after it,
marked "later"); a fence-word edge runs from the Signal node behind the first batch of that fence whose value has
reached the wait (`reached`, the engine's own 56-bit test `((word - target) & 1<<55) == 0`). No writer in the frame:
an "outside" node, dotted.

**Dot** (`dot`): one cluster per frame, three frames, written once: nodes are items (`#index queue bN`, list pointer,
wait and write counts) and a Signal ellipse per batch; grey dashed edges are each queue's order; coloured edges are
blue fence word, green GPU counter, red CPU-written, orange masked / non-counter.

### First snapshots

At the first publish and again at the first present (once each, `snapshot`): the graphics and four compute queue
pointers by name with their kind through `queue_kind`, the five prebuilt marker-list pointers (`+0x75e7300`, not
resolved: the consumer executes them), the ring header and slot semaphore (`+0x75df298`), the consumer words around
its index and count (`+0x75e0dc0..0x75e0de0`), the frame token word, interval config, present-credit and present-slot
semaphores, the flip-wait depth `DAT_14a94390c` (`+0xa94390c`), the graphics batch object (`+0x75e0e98`) and the six
queue descriptions (`+0x615b0b0`, `c130`, `c1b0`, `c140`, `c150`, `+0x6188620`). The ring's put side is not known: the
dump shows what changes between the two snapshots.

## 4. `pc_interop` accessors (all read-only; the complete list of what this stage added)

| Accessor | Reads | Mechanism |
|---|---|---|
| `list_syncs(title_list) -> ListSyncs` | a title list's recorded waits and bottom-of-pipe writes, per part, and whether each part is a compute list | table-pointer compare, then shared reads of the list's `gate` / `earlier` and a copy of the host list's `writes` under `try_lock` (`list::peek_syncs`, `HostList::peek_writes`). Unsafe: the list must be closed and not yet executed (call it at the publish). A `LARP_DEFER_LISTS` list is reported `Thin` and nothing of `thin` is touched. |
| `label_census() -> LabelCensus` | the emulation's label/compare/width counters and its fence label-wait counters | plain atomic loads, nothing reset (`labels::peek_census`, `fence::peek_label_stats`); zero unless the emulation runs `LARP_NATIVE_LABELS=1` / `LARP_NATIVE_FENCE=1`. The emulation resets them at its own line, so the shadow accumulates with `accumulate`. The emulation's `labels::on()` is not called (it caches and logs); the environment is read directly. |
| `queue_kind(queue) -> Option<QueueInfo>` | a queue object's D3D12 kind (0 direct, 2 compute, 3 copy), flags and held count | table-pointer compare and field reads (`queue::peek_kind`; held under `try_lock`). |
| `fence_word(fence) -> Option<FenceWord>` | a fence object's word address (what vtable 0x60 returns), its value, whether a real fence stands beside it | table-pointer compare and one load (`fence::peek_word`). |

The private fields these read are behind four small `pub(crate)` read-only functions in `list.rs`, `host.rs`
(`HostList::peek_writes`), `labels.rs`, `queue.rs` and `fence.rs`, each named in the table; no existing function of
those files was changed. `list/thin.rs`, `heapfeed*`, `shadow.rs`, `descriptor/host.rs`, `apps/larp/src/heap_events.rs`
and the old binder were not touched or called.

## 5. What one run answers

`LARP_PC_SUBMIT_SHADOW=1`, street scene, no other PC switch (the hub makes the old "not with `LARP_PC_SKYLUT*` /
`PASSES`" restriction of the plan unnecessary for the publish, but the first run is cleaner alone):

* **Unknown 2** (who posts to queue ids 5-10): batches per queue id in the summary line (`soft5`..`soft10`), and
  what is in them (callbacks by function).
* **Unknown 3** (how many label waits are counters versus masked / CPU-written): the edge classes per frame; with a
  second run under `LARP_NATIVE_FENCE=1 LARP_NATIVE_LABELS=1` the emulation's own census beside it.
* **Unknown 4** (`DAT_14a94390c`, the interval configs, the present-credit semaphore): the snapshots and the
  presents' interval configs and credit bytes.
* The b0 audit's **wait census**: per frame the number of waits and writes, and the dot file for three frames.
* The stage (a) checks: every list pointer resolves (`lists not ours` 0, `thin` 0 unless `LARP_DEFER_LISTS` is on);
  value series are +1 (`skipped`, `back`, `high bits` 0); every wait is classified (by construction); consumer ahead
  0; the zero-overhead claim is read from the frame time against a run without the switch (tens of publishes per
  frame).
* Not answered here (a5 timing "without a thread" is the behind/ahead maxima only; a real publish-to-submit latency
  needs a timestamp at the consumer, which stage (a) does not touch).

## 6. Tests

`cargo test -p hustler-pc submit` (17, two of them the hub's): the item parser on built 0x50-byte items (list, present), kinds, ring runs
across the wrap, the 56-bit compare (modular, the lost marker, behind), the value-series checker (+1, same, skip, back,
the 56-bit wrap, the high byte), consumer progress, the edge classifier (every class and the order between them,
counter targets), the graph (GPU counter, fence word to Signal, CPU-written, masked, queue order, a later writer), the
dot text, counter accumulation across a reset, the default dot path, queue names. The hub has two tests (the function
and the fixed slot order). Not testable without a run: the publish hook against the real engine and the emulation
accessors against real lists (the same state as the other `hustler-pc` hooks).

## 7. Files

`crates/hustler-pc/src/submit_hub.rs` (new), `submit_shadow.rs` (new), `sky.rs` and `passes.rs` (publish detour
replaced by a subscription), `lib.rs` (modules, `submit_shadow::install` in `install_skylut`);
`crates/larp-gpu/src/pc_interop.rs` (four accessors), `list.rs`, `host.rs`, `labels.rs`, `queue.rs`, `fence.rs`
(one read-only peek each); `docs/PC_SUBMISSION.md`, a note in `docs/PC_PASSES.md`.
