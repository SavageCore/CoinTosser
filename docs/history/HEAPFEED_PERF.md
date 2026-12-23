# Heap feed CPU cost

The starting profile was a frozen scene at 17.8 fps with about 12 ms of GPU
work per frame. The numbers below are operation counts and estimates. The
game has not been run with this patch.

## Where the threads waited

In the profiled revision, `heapfeed.rs:2474` called `written_fast`. It took a
shared lock on `FEED`. Queuing, staging, taking copies and cutting a submission
all needed exclusive access. A fast writer could also hold that shared lock
while waiting for a destination mutex.

The wait at `direct.rs:462` was in the iterator acquiring those mutexes.
The timed condition-variable wait for hand-over was at `direct.rs:277`.
The three sites accounted for 9.2%, 4.8% and 0.6% respectively in the
supplied wait attribution. The hook and feed CPU samples are inclusive.
Adding them would count some of the same work twice. The call to the
original builder at `heap_events.rs:1248` also includes the game's own work.

## Changes and expected cost

| Change | Cost per operation |
| --- | --- |
| Order locks, always on | A bit mask replaces the 64-slot scan. A typical single-region write visits one set bit. One or two guards fit inline, saving a vector allocation and free. Locks occupy separate cache lines. |
| Metering and stripe marks, always on | A successful ordinary fast write updates two per-lane counters instead of five shared counters. The report sums the lanes. Repeated marks for the same cut skip the atomic maximum. Power-of-two stripe indices use shifts. A failed fast probe is counted only at the final decision. |
| Timing, always on | With debug logging disabled, each exclusive announcement attempt avoids two clock reads and a meter update. The timed hand-over wait still measures elapsed time. |
| `LARP_HEAP_STRIPED=1` | Each successful fast write avoids the global feed lock. It takes one of 16 shared locks for the decision and locks the destination pages. Sixteen 4 KiB pages in a 64 KiB region can use 16 separate mutexes. Each cut has to take all 16 decision locks. Large writes can touch all 64 destination locks, and pages 256 KiB apart alias. |
| Queued small writes with striping | The unit test packs 64 adjacent 64-byte announcements into one 4 KiB scratch entry. A burst can be staged in one flush instead of flushing the previous entry on each call. Each queued hook still takes the exclusive lock and snapshots its bytes. |
| Hand-over with striping | A write touching a pending copy skips one optional wait of up to the configured 300 µs. Only this subset can save a wait. The decision always rechecks eligibility. |
| `LARP_HEAP_DRAW_REUSE=1` with striping | Each hit saves a 92-byte card store, its drain and two epoch counter updates. Each comparison reads the title bytes into CPU memory. A miss also saves a CPU copy for the next comparison. Check the hit rate before keeping this enabled. |

Both new switches default to off. Striping requires `LARP_HEAP_FAST=1` and
a successfully mapped direct heap. The diagnostic comparison
(`LARP_HEAP_CHECK=1` in a diagnostics build) keeps the exclusive path.
Draw reuse also stays off with native memory imports. `LARP_NATIVE_MEM_FED=1`
uses the existing fed buffer, including the card's own bytes.

## Why the ordering holds

* **Overlapping writes (P1)** take the same destination locks in ascending
  order before deciding. The striped slow path takes `FEED` first. A fast
  miss drops all its locks before retrying there. Stores drain before the
  destination locks are released. The 4 KiB pages control CPU exclusion.
  The existing GPU hazard stripes still use `LARP_HEAP_DIRECT_SPAN`.
* **The host cut** takes `FEED` and all decision locks. A fast writer enters
  the current write epoch before releasing its decision lock. The cut
  advances the epoch and releases the locks before waiting for those stores
  to drain. The second epoch bump for object writes is unchanged.
* **Hand-over (P0)** still forbids an in-place store between the cut and
  handing the lists to the card. Stamping an early store with a later
  epoch cannot hide its bytes from the GPU. A second buffer would also
  require switching existing views and preserving GPU-written bytes.
  The existing queue already supplies a safe fallback.
* **Queued bytes** are copied while the hook runs. A different thread can
  submit before the writer's next hook or Flip, so a private list of
  addresses would be unsafe. The shared batch marks every affected stripe
  pending immediately. It never fills gaps. Only the newest scratch entry
  can absorb a touching or overlapping write. A partial drain restores the
  pending marks for unsent bytes. Imports are clipped before dispatch.
  Ownership changes exclude decisions, and writes crossing frame heaps 4
  or 5 go through the existing range splitter.
* **Draw records** are rewritten after the builder's own write-backs.
  Reuse requires the same address, all 92 bytes, frame, cut and ownership
  generation, plus an eligible direct destination covered by one lock.
  Each lock remembers just its last record. Other writes invalidate the
  affected entries, including queued writes. The comparison never reads
  card memory.

## How to measure

1. Use the same release build settings, frozen scene, warm-up, frame count
   and sampling interval. Keep `LARP_HEAP_DIRECT=1`,
   `LARP_HEAP_DIRECT_WAIT_US=300`, `LARP_HEAP_FAST=1`, `LARP_HEAP_SCATTER=1`,
   `LARP_SUBMIT_AHEAD=1` and `LARP_NATIVE_MEM_FED=1` fixed.
2. Compare the original revision, this patch with both new switches off,
   then striping alone, then striping with draw reuse. Restart between
   runs because switches are read once. Repeat each case and compare median
   game-thread CPU time per frame and frame-time percentiles.
3. Check the log for a mapped heap and the fast-write count. Record waits
   by first project frame above the Windows wait, including the new page
   and lane locks. Track submit-thread CPU, hand-over waits and timeouts,
   queued bytes, copy-queue waits, draw comparisons and skipped stores.
   Compare images and watch for stale draws or corruption on frame reuse.
   A lower wait count can cost more staging or shift work to submission.
4. For a separate wait experiment, compare 300 with
   `LARP_HEAP_DIRECT_WAIT_US=0`. Zero still queues during hand-over and
   also affects object writes. Use `LARP_HEAP_ORDER_ONE=1` to isolate
   serialization. Keep debug logging consistent across comparisons.

Run `cargo test --offline --locked -p larp-gpu --lib heapfeed::` for the
ordering and snapshot tests. These use CPU memory and exercise the cut,
overlap, partial-drain and draw-reuse rules. They cannot measure GPU
visibility, driver waits or frame rate.
