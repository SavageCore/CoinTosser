# PC queues: M-A stage (b1), the PC renderer owns the host D3D12 queues and fences

`LARP_PC_QUEUES=1` (default off). Spec: `WORK\ref\clean\native\M_A_STAGE_B_AUDIT.md` (sections 5 and 7: W2, W3, W4), `M_A_SUBMISSION.md`, `docs/PC_SUBMISSION.md`.
Scope of this session: the queue port, the provider injection, the PC port. Not in it: the submit handover to a PC worker or loop detour (W5, W6) and the coherence tests (W7, W8); both are written down at the end. Part 2 (W5, W6, W7, W8 prep) is the last section, `LARP_PC_SUBMIT=1`.

## What moved

Every call the layer makes on a host D3D12 queue, and every read of a host fence, now goes through `larp_gpu::queue_port` (`crates/larp-gpu/src/queue_port.rs`):

| Port call | Sites (files) |
|---|---|
| `execute` (ExecuteCommandLists) | `residency::execute`, the one choke point of all 16 host submissions in `host.rs` (graphics, copy, `send_groups`, the relay fetch, the sends); the residency gate's own queue waits |
| `signal` | `host.rs`: submit fence (`Host::signal`), copy fence, tiles fence, scatter fence, card clock, relay fetch, promise, title fence (`title_signal`); `fence.rs` (native fence signal), `labels.rs` |
| `wait` | `host.rs`: `order_at`, copy fence (`behind_copies`), tiles fence, scatter, label wait, promise wait, relay fetch wait; `fence.rs` (native fence wait); `residency.rs` gate |
| `update_tile_mappings` | `sparse.rs`, `poolheap.rs` (the two UpdateTileMappings calls) |
| `copy_tile_mappings` | in the trait; the layer makes no such call today (only the hook table in `holds.rs` names it) |
| `completed` / `notify` | the host fences: the relay (`relay_worker`: completed values of both fences, `SetEventOnCompletion` for the oldest flight), `behind_copies`, `order_at`, `promise::land` input, `copies_behind_tiles`, the synchronous `Host::execute` wait, the graphics wait at `host.rs` (`fences[GRAPHICS]` + `self.event`) |
| `frame` | `Host::present` (once per presented frame; drives the per-600-frames log) |

The lock order is unchanged: the port is called from the same places, under the same locks (submission lock, `QUEUE_ORDER`, `waited`, `copy_waited`).

Fence values are still chosen by the emulation (`Host::signal` under the submission lock, `copy_sent + 1`, `tiles_sent + 1`). The port never renumbers, reorders or waits.

### Default (switch off, or no provider): `EmulationPort`

Makes exactly the old call (`queue.ExecuteCommandLists`, `queue.Signal`, `queue.Wait`, `UpdateTileMappings` with the same arguments and `D3D12_TILE_MAPPING_FLAG_NONE`, `fence.GetCompletedValue`, `fence.SetEventOnCompletion`). `Host::new` makes the queues and fences by the same code as before (moved into the `None` arm of one `match`). The `holds.rs` vtable interposition still sees every call, as the port calls the queue methods.

### Provider injection (`Host::new`, `host.rs` ~2477)

`queue_port::provide(device, compute_type)`:
- switch off: `None`, the emulation makes its queues;
- switch on, no provider registered: warning, `None`;
- switch on, provider registered: `QueueProvider::create` returns `ProvidedQueues { queues: [graphics, compute], fences, copy_queue, copy_fence, tiles_fence, port }`; the port is installed globally (`OnceLock`) and the queues go into the same `Host` fields. If creation fails the emulation makes its own (warning).

`hustler_pc::install_queues()` (called in `apps/larp/src/run.rs` before the other hooks and before anything makes the host device) registers the provider when the switch is on.

### The PC implementation (`crates/hustler-pc/src/queues.rs`)

- creates graphics (DIRECT), compute (type from `queues::compute_type()`: COMPUTE, or DIRECT per `LARP_ASYNC_COMPUTE`), copy queues, and one timeline fence per queue plus the tile-mapping fence (all `ID3D12Fence`, so `completed()` is lock-free and `notify` is `SetEventOnCompletion`);
- `PcPort` forwards every op as the same D3D12 call; no CPU wait anywhere on the path (the CPU waits stay in the emulation's prepare half);
- per queue counters: submits, lists, signals, waits, tile updates; one log line per queue every `LARP_PC_QUEUES_EVERY` presented frames (default 600), with the delta and the totals;
- contract checks on the fences it owns: a signal must be the last value + 1, a wait must be for a value already signalled. A violation is counted, warned once, and still made (the emulation's behaviour wins). They are summed in the report line (`skipped`, `ahead`). Fences the port does not own (promise, label, native fence, relay's own) are not checked.
- `PcPort::with_log()` keeps every op in order (tests).

## Remaining submitters (not through the port; each is a private queue of its own, or forbidden to edit)

On the host queues, nothing that is left bypasses the port. Left alone, on purpose:

| Where | What |
|---|---|
| `descriptor/host.rs:4872` (forbidden file, not edited) | creates its own queue and fence, `ExecuteCommandLists` + `Signal(&fence, 1)`; does not touch the host queues |
| `detile_gpu.rs` (1106-1110), `indirect.rs` (1301-1302), `rt.rs` (7228-7230), `sharpen.rs` (1521-1523), `sharpen/replay/device.rs` | each makes its own queue and fence |
| `fence.rs` 506, 846; `promise.rs` 733 | CPU-side `ID3D12Fence::Signal` (not a queue call) |
| `host.rs` relay fetch fences (own fence per fetch), `residency` paging fences, `dlss`/`dlssfg` fences | not host-queue fences; the relay's `SetEventOnCompletion` on its own fences is not routed |
| Swap chain creation and Present (`Host::present`, `dlssfg`, native present) | stage (d); the swap chain is made on the graphics queue the provider made (it uses `queues[GRAPHICS]`) |
| tests (`wait_test_support.rs`, `readbacks/tests.rs`, `fence.rs` tests, `promise.rs` tests) | call the queues directly |

If a later change adds a call on a host queue, route it through `queue_port` or the PC port's counters will undercount and the order of the PC worker (next stage) will not see it.

## How to test

Unit tests (no game): `cargo test -p hustler-pc queues` (3 tests; they make a D3D12 device on the default adapter and return early if none is available):
- `timeline_wants_plus_one_signals`, `timeline_waits_only_behind_a_signal`: the contract checks;
- `port_keeps_call_order_fence_plus_one_completed_and_event`: three real queues, `with_log()`: the op order is exactly the call order, signals are +1, a compute wait behind a graphics value runs after it, `completed` and the event (`notify`) agree, a skipped signal and a wait ahead are counted and still made.

Build check: `cargo check -p larp -p hustler-pc -p larp-gpu --tests` (done, no new warnings).

Game run (owner): `LARP_PC_QUEUES=1` with `LARP_PC_SUBMIT_SHADOW=1`. Expect in the log: `host queues and fences supplied by the PC renderer`, then every 600 presented frames per queue `pc queues: per 600 frames: submits ... lists ... signals ... waits ... tile updates ...`, and no `contract violations` line. Compare with a run without the switch: frame output must be identical (the same D3D12 calls on the same kinds of objects). Engine-visible ExecuteX and Signal counts (from the shadow) are the thing to compare against the engine, not the host ExecuteCommandLists counts (`sendprep` splits one ExecuteX into up to 3 host submissions and the emulation adds its own lists; audit risk 3).

## State at hand-off

Done (W2, W3, W4): the port, the call sites, the provider injection, the PC port, counters, the unit tests. Compiles, 3 new tests pass. Not run in the game (the owner runs). No commits.

Things to check on the first game run:
1. `Host::new` runs after `install_queues()` (it is registered right after the title image is mapped and before `require_gameplay_device`; if some earlier hook makes the host device, the log says "no queue provider is registered" and the emulation keeps its queues).
2. The per-600-frames lines show the shadow's numbers: about 3 batches per frame on graphics from the engine; host graphics submits are higher (preludes, copies, relay).
3. No `contract violations` line. A `skipped` count would mean some path signals a host fence with a value other than last + 1 (`copy_sent`, `tiles_sent`, `Host::signal` all use +1 under their locks, so none is expected).

Files: new `crates/larp-gpu/src/queue_port.rs`, new `crates/hustler-pc/src/queues.rs`; changed `larp-gpu` `host.rs`, `residency.rs`, `sparse.rs`, `poolheap.rs`, `fence.rs`, `labels.rs`, `lib.rs`; `hustler-pc/src/lib.rs`; `apps/larp/src/run.rs` (one call).

## Deferred to the next session (written down, not started)

1. **W5 / W6, the handover.** The PC owns the submit thread: either a PC worker that runs `queue::Ahead::run` (reuse `queue::Ahead` as the `TitleSubmission`: queue, host queue, head groups, tail parts, lists) or a loop detour at `+0x2481e90` with the same ring protocol. The queue methods ExecuteX / Signal / Wait / PresentX (`queue.rs:2126` table) become PC thunks that call into prepare. Keep `Queue.held` and `after` in the emulation. Keep the drain points (present, fence with null event, release, null-queue execute). The PC may only merge, delay or insert lists under the timing rules of the audit section 2 (title memory unchanged between prepare and execute; `heapfeed::cut` and snapshots assume one prepare at a time). Keep a synchronous submit path (`Host::execute`, 11 callers).
2. **W7, coherence tests.** (a) a fence word is never ahead of the landing (relay lands in line order, `Late::Signal` after `Late::Write`); (b) Signal values +1 on every queue under a run (the counters here already log violations); (c) present ordering; (d) a Wait for a not-yet-issued signal stays in the held lane (`issued` rule, `fence.rs:462`, `labels.rs:11-14`). Needs a game run or a harness over the relay.
3. **W8, street-scene A/B.** Frame hash equal with and without `LARP_PC_QUEUES=1`; fence words identical in value and order; ring depth; no PC-owned CPU wait.
4. **Not yet routed:** the relay's own fence waits, `descriptor/host.rs:4872` (forbidden), the private helper queues (table above), the swap chain (stage d). Decide in W6 whether the helper queues (`detile_gpu`, `indirect`, `rt`, `sharpen`) should take the host queues through the port; they are separate queues today and do not order against the host queues.
5. Device-removed and hang reports with host queue and value (`host/hangdump.rs`) already see the same sites; the port could add a last-op ring for the removed device case.
6. Queue type vs list kind: the provider takes the compute type from `queues::compute_type()`. A PC queue of another type than the lists sent to it is a D3D12 error (audit risk 5); 1:1 title-to-host queues stay out of scope.

# Part 2: the submit handover and the coherence checks (`LARP_PC_SUBMIT=1`, default off, needs `LARP_PC_QUEUES=1`)

Done (W5/W6, W7, W8 prep). Not run in a game (the owner runs). No commits. Off = the old path, byte for byte (`submitahead::on()` is the old test plus `submit_port::active()`, which is `None` without the switch).

## The handover (W5/W6)

The seam is `crates/larp-gpu/src/submit_port.rs` (`SubmitPort`, `Job`, `Kind`, `enter_worker`). The submission object is the existing `queue::Ahead`; it never leaves larp-gpu, the PC sees an opaque `Job { kind, lists, taken, run }`.

- With the switch on, `queue.rs` is unchanged except `push_present` for the queued present: the engine's calls already go through `submitahead` (`push_lists` for ExecuteX after `list::detach`/`detach_parts`, `push_signal`, `push_call` for Wait, `push_present`). `submitahead::push` now hands the job to the PC port (`push_port`) instead of its own `larp-submit-ahead` queue. The port is given the job under the line's lock, so its order is the line's order: the title's call order across all five queues, one FIFO, one runner. `LARP_SUBMIT_AHEAD` is not needed and `larp-submit-ahead` is not started; `LARP_SUBMIT_MERGE` does nothing in this mode (the merge gathers from the emulation's own line; there is none).
- The worker is `crates/hustler-pc/src/submit.rs` (`PcSubmit`, thread `hustler-pc-submit`, registered in `hustler_pc::install_queues()`): `submit` is a short mutex push + notify (never waits for the worker, so no CPU wait on the title threads or on the engine's submit thread); the worker pops under the mutex, runs the job with no lock held, and sleeps only when the line is empty. A job runs `Ahead::run` = the emulation's `Host::submit` preparation, whose D3D12 calls go through the part 1 port (`queues.rs`), unchanged.
- The line still counts pushed/done (`submitahead`), because the drain points wait on those counts. A job's completion (`run_on_port`) bumps `done` and wakes the drains.
- Kept as the audit says: the **drain points** (present, final queue release, fence wait with a null event, null-queue execute; a drain on the worker is a no-op), the **synchronous path** (`Host::execute`, 11 callers, never queued), the held lane (`Queue.held`, `after`, `release_held`), the submission lock, settle/relay waits (prepare half), fence word and label publishing (relay only).
- The cap: the old line waited for room at 64 queued calls. With the PC worker the title threads only wait above 1024 calls taken and not run (counted as "for room in a full line" in the old `submit ahead` line; expected 0). Memory held by detached lists while queued is the same as before per call.
- If the worker thread cannot start, jobs run inline on the giving thread (warning); if the queues are not the PC's (`LARP_PC_QUEUES` off or the provider failed) the switch does nothing (warning).

## Coherence (W7), `crates/hustler-pc/src/coherence.rs` + two hooks in the port

`HostPort` got `landing(queue, value, number)` and `publishing()` (default no-ops). `host.rs` `relay_land` calls `landing` per flight before anything is copied back, and `publishing` right before each `Late::Write` store and `Late::Signal` -> `fence::set` (the only places a title word moves). The PC port counts, says once, never changes behaviour:

1. a flight lands only after the card passed its signal: owned fence completed >= the flight's value (`landed ahead`);
2. landings in submission order, per queue values never fall (`out of order`; strict decrease only, as one submission may make several flights);
3. a title word is published only on the landing thread and not before a landing (`published off the landing thread`);
4. `completed()` never reads above the last value signalled on that fence (read in that order, so it holds) (`completed() above the signalled`);
5. per queue +1 signals and waits behind their signals: part 1's checks, unchanged;
6. per queue ordering of the PC worker: a sequence number taken with each job and checked when it runs (`ran out of order`, must stay 0).

Unit tests (no game; D3D12 ones return early with no adapter): `cargo test -p hustler-pc coherence submit queues`: the four rules as pure checks, FIFO order across 4 giving threads on one worker thread, giving 100 jobs while the worker is stuck takes no wait and the depth is seen, the port's landing/publish/completed checks against real fences.

## The log line (W8 prep), every `LARP_PC_QUEUES_EVERY` frames (default 600), after the part 1 queue lines

`pc submit, a frame over N frames: A submissions taken (L lists), S signals, W waits, P presents; worker queue depth D now, M at most; latency X ms on average, Y ms at most; ran out of order 0; coherence (totals): ... violations 0 (...)`. All per-frame averages are over the frames since the last line; latency is the time a job waited in the line before it ran. The old `submit ahead (LARP_SUBMIT_AHEAD)` line is logged too (its counters are shared: take time, drains, runs begun late).

## How to run and what to expect (owner)

`LARP_PC_QUEUES=1 LARP_PC_SUBMIT=1` (no `LARP_SUBMIT_AHEAD`). Log: `pc submit: LARP_PC_SUBMIT=1 ...`, `pc submit (LARP_PC_SUBMIT=1): title submissions run in order on the PC renderer's submit worker`, then the lines above. Expect: violations 0, ran out of order 0, depth small (a few) with a max below 1024, picture unchanged against `LARP_PC_QUEUES=1` alone. The ahead path has the same drain behaviour as `LARP_SUBMIT_AHEAD=1` did, so `LARP_PRESENT_AHEAD=1` and `LARP_FENCE_ON_CARD=1` work with it as they did with that.

## Left for W8 / later

The street-scene A/B (frame hash and fence words equal with and without the switch, ring depth over a long run) needs a game run. Not done: the relay's own waits, the private helper queues, the swap chain, `descriptor/host.rs:4872`; merging submissions on the PC worker (`LARP_SUBMIT_MERGE` equivalent) is not ported.
