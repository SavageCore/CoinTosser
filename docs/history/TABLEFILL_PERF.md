# Native transient descriptor tables

The first switch to measure is `LARP_NATIVE_TABLECACHE=1`. A warm material can then cost one read of the records, one table lookup and one address mapping. The draw uses the existing visible block. There are no per-view lookups, descriptor writes, word writes or ring copies on that hit.

All three switches default off. They apply to the native raw view pool with `LARP_NATIVE_DESC=1`, `LARP_NATIVE_POOLTABLES=1`, `LARP_NATIVE_UNBOUND=1` and `LARP_NATIVE_RAWBUF=1`. Native draw binding also needs `LARP_NATIVE_BIND=1`. Replay builds keep the original layout recording path. See `descriptor/native.rs:175` and `draw/native.rs:22`. Source paths below are relative to `crates/larp-gpu/src` except for the app hook.

| Switch | Work saved | Remaining cost |
| --- | --- | --- |
| `LARP_NATIVE_TABLECACHE=1` | Reuses entire tables across pool addresses, threads and frames. A miss builds once into visible space. Enables batching. | Reads and hashes the records, compares matching contents and updates the address map. Reserves 262,144 visible descriptors. |
| `LARP_NATIVE_FILLBATCH=1` | Isolates the per-view and copy changes. Replaces per-slot copy calls and slot locks with at most one call and one lock per touched 64-slot chunk. | Resolves each view. A staged table still needs its first ring copy at bind. |
| `LARP_NATIVE_FILLRING=1` | Copies an accepted run straight to a new ring location at fill time. Enables batching. With the table cache on, handles the remaining runs. | Consumes ring space even for fills the title never binds. Uses the ring lock once per direct fill. |

## 0. Reuse the material

The graphics and compute hooks call the original function first (`apps/larp/src/hooks.rs:1603`). The title fills a transient table once and binds it on that thread. It forgets its cached addresses at list begin and kick (`tablefill.rs:4`, `tablefill.rs:99`). This is the ordering assumption for publication. Concurrent fills of different tables are fine. Writers of the same table must stay serialized by the title.

`tablefill.rs:142` verifies that the transient layout covers every physical index exactly once. It compares the layout bytes on reuse, including when a layout pointer is recycled. The fast path accepts 1–64 slots. Gaps, duplicates, invalid records, zero records, refused views, non-raw pools and larger tables retain the per-slot fallback at `descriptor/native.rs:4688`. A run crossing a 1,024-slot map page can still batch through staging.

`descriptor/native/batch.rs:397` snapshots eight dwords per slot using the existing writer-stripe check at `descriptor.rs:1375`. `descriptor/native/tables.rs:18` uses the repo's FastHash on the count and every 32-byte record in physical order. The pool address is absent from the content key. A matching hash must also pass the exact length, bytes, memory generation and validity checks at `descriptor/native/tables.rs:160`. Two layouts that wrote identical complete records can share the same block.

### Identical bytes can name different resources

`descriptor/native.rs:4274` gives a record's view-list index and generation or its inline payload. The ordinary view cache resolves a host texture serial or a buffer copy ID and address. Replacing a texture at a placed address can leave every record byte intact. Looking up the host resource of every slot again would lose the main saving.

* On a miss the builder collects dependencies before converting a placed view to an object view (`descriptor/native/batch.rs:133`). A reverse index watches the exact texture address or mip handle, and the index of each list-backed view. One validity flag covers the block (`descriptor/native/tables.rs:33`).
* Texture placement and replacement flow through `texevents.rs:2031` and `resource.rs:3190`. Mip exchanges, changed ranges, departures and changed visible levels reach `descriptor/stage.rs:706`, `descriptor/stage.rs:763` and `descriptor/stage.rs:1280`. The affected blocks become invalid immediately. A disjoint change leaves a resident hit usable. View-list releases and ownerless entry reuse go through `descriptor.rs:1580`, `descriptor.rs:962` and `descriptor/native.rs:3554`.
* A sequence check covers changes between starting a build and registering its dependencies. The builder checks validity again after writing and before publication (`descriptor/native/tables.rs:299`). A raced build returns to the ordinary fill. Draws also check validity. Invalidation never rewrites a live block.
* The fed graphics heap has a permanent buffer (`nativemem.rs:580`). Other resident copies in fed mode can change class or be CPU-locked, so each fill resolves them again. Section mode uses the existing global generation bumped on mapping changes (`nativemem.rs:122`, `nativemem.rs:852`, `nativemem.rs:1046`). A section change can conservatively invalidate unrelated tables.
* Constants, temporary ring names, counted UAVs and unkeyed depth twins stay out of persistent reuse. The batch path can still make them for this fill. Constants resolve the live address, host copy, padding and raw policy each time (`descriptor/native.rs:3797`). Buffer contents are never hashed. A descriptor into stable memory continues to see writes to that memory.

### Capacity and eviction

The visible view heap holds title slots, the fallback ring, the persistent region, a null, typed twins, a null and the shift-table view. It stays within the one-million-descriptor ceiling. With the default 131,072-slot ring and 32,768 twins this leaves 574,013 title slots. Larger ring requests share their budget with the cache down to a 131,072-slot ring. A 500,000-slot request leaves 237,856 ring slots. Smaller requests are preserved. Check high title indices and fallback counts when comparing runs (`descriptor/native.rs:415`, `descriptor/native.rs:518`, `descriptor/native.rs:2233`, `descriptor/native.rs:2287`).

The cache has 2,048 independently locked sets of 128 descriptors. A bitmap reserves a contiguous variable-length run. Pending writes occupy space but have no lookup entry. Device work runs outside the set lock. Publication follows the descriptor copy and both word arrays. Concurrent identical misses can do duplicate work, then share the first published block. Eviction prefers invalid entries, then the least recently used unpinned entries in that set. Pinning and fragmentation can force a fallback even when other sets have space (`descriptor/native/tables.rs:179`, `descriptor/native/tables.rs:199`, `descriptor/native/tables.rs:299`).

## 1. Make each remaining view once

The old cache's reported misses only count views that reach its clock. `descriptor/native.rs:3274` probes placed buffers, but the generic key at `descriptor/viewcache.rs:110` rejects **all** placed views. Those raw and structured buffer creations bypass the miss counter. Placed registry textures, counter UAVs, depth twins, null-address or zero-size constants, unresolved ranges and render/depth targets can also bypass it. The profile alone cannot divide `create` samples among those reasons.

With batching enabled, `descriptor/viewcache.rs:82` keys a placed buffer by resolved copy ID, base, direction, flags and the ten host description words. The existing clock can also use this key for ordinary makes and twins. Registry textures still go through their maker on a table miss. `LARP_NATIVE_VIEWCACHE` continues to control the shared clock independently.

Each filling thread lazily owns 32,768 CPU-only source cells, 64 collision spares and 4,096 decoded list entries (`descriptor/native/batch.rs:79`, `descriptor/native/batch.rs:115`). A cacheable slot makes one direct lookup with full key equality. The thread keeps the source cell unchanged until the synchronous D3D12 copy returns. A conflicting key in the same batch gets a spare. A release invalidates the thread's decoded entries. Cold list lookups still take the view-list lock. Buffer and texture resolution can still require their own synchronization.

`descriptor/native.rs:4133` obtains the buffer extent and raw kind together. A raw miss reuses that extent, the table's device and the decoded element size for the descriptor, remainder and stride. A source hit carries the words with it. A new source gets a unique ID, including after cell recycling. Staging can skip the copy only for the same nonzero ID. It still updates the record key if needed. Other writers clear the ID at `descriptor/native.rs:2472`. This costs eight extra bytes per staged slot. The reusable thread scratch, inline range arrays and per-batch statistics avoid per-slot allocations and shared hit-counter increments.

## 2. Copy the run

`descriptor/native/batch.rs:268` coalesces changed neighbours into destination ranges and gathers one source handle per changed slot in order. Zero changes issue no D3D12 call. One change uses `CopyDescriptorsSimple`. Two or more use one `CopyDescriptors` with implicit single-descriptor source lengths. A six-slot run with six changed views saves five calls.

Visible destinations get both word arrays in bulk (`descriptor/native/batch.rs:312`). Staging publishes shifts, metadata, source IDs, the write stamp and slot state after the copy, with one lock and generation bump per changed chunk (`descriptor/native/batch.rs:327`, `descriptor/native/batch.rs:360`). An unchanged table keeps its ring stamp. The normal ring copy can keep short word arrays on the stack (`descriptor/native.rs:2511`).

## 3. Bind a visible snapshot safely

A pool address can be reused while earlier GPU work is outstanding. The mapping at `descriptor/native/tables.rs:350` points to an immutable snapshot and splits on partial overwrite. A mapping holds metadata and a weak lease. It cannot keep visible space busy forever. CPU descriptor copies re-resolve saved records, and write declarations can read a whole block under one map lookup (`descriptor/native.rs:2743`, `descriptor/native.rs:4917`).

A bind must fit inside one current block and acquire its lease (`descriptor/native/tables.rs:386`). It can use a prefix or interior subrange. Mixed, invalid or retired mappings send the draw to the old binder because staging can contain older data. Completely staged ranges use `ring_table` as before. Computed indices use the fill's full recorded extent, the same assumption as the previous ring path. The shader must stay within that extent. The heap clamp alone cannot enforce a per-table bound (`descriptor/native.rs:2486`, `descriptor/native.rs:4885`, `descriptor/native.rs:4898`, `descriptor/native.rs:5077`, `descriptor/native.rs:5169`).

`descriptor/ring.rs:146` allocates a fresh direct run from the current ring generation and retains its resources. It never publishes a direct run in the staged-copy stamp map. If space runs out the fill stages normally. The ordinary binder can still run out of ring space and fall back. Direct fill is a separate experiment because the supplied 212k filled slots per frame exceed the default ring even before counting frames in flight.

`draw/native.rs:53` retains the selected heap. `draw/native.rs:85` checks that same heap and uses the visible base index. The list holds each block or generation lease once in a reusable vector under one list lock (`host.rs:4993`). This preserves the previous ring lease lifetime and removes the separate box and second lock on first use. Reset or release clears those references only after the last submission finishes (`host.rs:13327`, `host.rs:13353`). A frame change alone cannot free a recorded table. Both allocators use `Arc::try_unwrap` before recycling space so a racing weak upgrade either pins the old contents or fails (`descriptor/ring.rs:193`, `descriptor/native/tables.rs:199`).

## What to measure

The supplied counts average 6.1 slots per fill. Reading all 212k records would read about 6.47 MiB per frame. The cache has room for about 1.24 frames of that many unique slots before fragmentation. Repeated materials within and across frames can reduce the working set substantially. The old 200k hits and 373 misses imply about 99.8% **among probed individual views**. They say little about complete table reuse. A single moving constant, temporary name, changed record or invalidation can disqualify a table.

As a sizing example, if 70% of fills are eligible and 80% of those repeat while resident, the warm hit rate across all fills is 56%. That would skip about 19.4k of 34.6k fills and roughly 119k slot builds per frame if hit tables have average size. This is a sizing assumption. Actual hit rate and frame-rate change need measurement. The detailed-world profile puts 37% of render-thread samples in the fill path. The hash, layout checks, fallback fills and other draw binding work remain.

Compare the same detailed-world draw count and camera after warm-up with all three switches off, batching alone, the table cache alone, then the table cache plus direct ring fills. Keep the old view-cache and ring settings fixed. `descriptor/native.rs:1401`, `descriptor/native/tables.rs:410` and `descriptor/native/batch.rs:25` report the following per frame.

* Divide hits by all pool fills for coverage and by probes for the lookup hit rate. Probes include dense runs later found to contain dynamic views. Divide hit slots by all filled slots to estimate work avoided.
* Check builds, evictions, full sets, changes during builds, direct binds and mixed or retired binds. Compare source hits, uncached builds, skipped IDs and actual batch copy calls. Logical pool slots made include reused blocks. The older replacement counter tracks staged replacements.
* Check direct ring fills, fill-time exhaustion, staged copies, bind-time exhaustion, high-water usage, native draw coverage and thread CPU time. Inspect the same materials during streaming and address reuse. No game or GPU benchmark was run for this change.

## Unit coverage

| Area | Tests |
| --- | --- |
| Same bytes after texture replacement, view release, hash collisions, remaps and changes during construction | `descriptor/native/tables.rs:464`, `descriptor/native/tables.rs:511`, `descriptor/native/tables.rs:529` |
| Visible offsets, LRU pins, partial overwrites and heap budget | `descriptor/native/tables.rs:496`, `descriptor/native/tables.rs:549`, `descriptor/native/tables.rs:571`, `descriptor/native/tables.rs:595` |
| Layout recycling, placed buffers, raw geometry and constant keys | `tablefill.rs:294`, `descriptor/viewcache.rs:424`, `descriptor/native.rs:6524`, `descriptor/native.rs:6539` |
| Chunk publication, source collisions, descriptor identity and all 256 eight-slot masks | `descriptor/native/batch.rs:475`, `descriptor/native/batch.rs:503`, `descriptor/native/batch.rs:514`, `descriptor/native/batch.rs:531` |
| Direct ring retirement and list lease deduplication | `descriptor/ring.rs:261`, `host.rs:20476` |
