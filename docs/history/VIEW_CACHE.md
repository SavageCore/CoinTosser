# Native descriptor view cache (12-20, `LARP_NATIVE_VIEWCACHE=1`)

Needs `LARP_NATIVE_DESC=1`. Off by default; with the switch off nothing here
runs and every slot is made as before.

## The problem

With `LARP_NATIVE_PERF=1` the title's threads spent about 300 ms of CPU per
frame on native descriptors, for about 119,000 slots filled a frame: 125-139 ms
reading and decoding each slot's record (`filled`), 105-115 ms in
`CreateShaderResourceView` and friends, 54-60 ms in per-slot records (with
`LARP_NATIVE_RAWBUF` off, a second, raw "twin" view for every buffer view). Only
6-8 thousand of those fills hit the "made already" skip, because the title
fills its transient tables again every frame from view entries it made once.

## The model

PC engines make a view once and copy it into table slots with
`CopyDescriptorsSimple`. This does the same.

* Two **cache heaps**, CPU-only and never bound: 262,144 cells of the view
  type and 2,048 of the sampler type. A cell holds one real descriptor.
* The cache is cut into 64 **shards** (`viewcache::Clock`). Each shard has its
  own lock, its own map from key to entry, and a block of cells of its own, so
  the threads that fill tables at once almost never meet on a lock.
* On a slot write (`NativeHeap::make`): the view is resolved to a **key**. A
  hit copies the cached cell into the slot (`CopyDescriptorsSimple`, one
  descriptor, under the shard's lock so the clock cannot hand the cell to
  another entry mid-copy) and takes the slot's words from the entry. A miss
  makes the descriptor in a reserved cell with the old creation code
  (`NativeHeap::create`, unchanged), copies it to the slot, and publishes the
  entry. A shard with no cell to give (every cell reserved at that instant)
  falls back to the old path for that slot.
* What an entry holds besides the descriptor (`Words`): the raw constant's
  word (`cbv`), the remainder of a raw primary or the shift of an alternate
  view (`rem`), and the record of what the slot holds (`meta`, `slot_meta`).
  The per-slot writes (`word`, `set_meta`) still happen for each slot, from
  these words, so the per-slot tables stay exactly as they were.
* The alternate (twin) view of a buffer view, made per slot with
  `LARP_NATIVE_RAWBUF` off, is cached the same way (`twin_made`, key flag
  `FLAG_TWIN`); its word is the shift.

## The key

`ViewKey` holds everything that decides the descriptor bytes and the words:

* the descriptor heap type;
* flags for the choices the maker makes: a raw constant, a padded constant, a
  raw primary, a view that may fall back to a raw view, a twin;
* every word of the title's `View` (resource, counter, description, or the
  sampler's words; a missing description differs from an all-zero one);
* the **identity of the host resource**, never its address alone:
  * a texture view: `HostTexture::serial`, a counter given when the host
    texture is made (new field in `resource.rs`). A host texture made again
    for the same title resource, or a new one at a released one's address, has
    another serial, so it cannot meet an old entry;
  * a buffer view or constant view: `Shadow::id()` of the native host copy the
    bytes lie in (already a unique counter), plus the address of the buffer the
    view names (the title's resource may move under the same view);
  * a sampler: the render ratio of `mip_bias` (the descriptor follows it).

Not cached (the old path makes them, same counts, same reasons): render target
and depth views, placed views (the registry they follow changes without a new
record), unordered views with a counter (a second buffer), unordered views of a
depth texture (their texture is the colour twin, which has no serial here),
constant views of address or size 0, and any view whose range is outside native
memory (it fails the same way it always did; failures are never cached).

## Invalidation

* A cached descriptor is only copied while the key's resource is the one the
  view resolves to *now*. Resolution happens on every use; a replaced resource
  has a different number, so it misses. Old entries are not scrubbed; the clock
  reuses their cells.
* A miss checks, after making the descriptor, that the view still resolves to
  the key (`still`, asked under the shard's lock). If the resource changed
  during the making the entry is dropped; the slot still gets the descriptor.
* Two threads that make one key at once keep one entry; the other's cell is
  freed.
* A cached texture view of a texture whose residency is pending waits for it
  on a hit, as making it did (`residency::settle`).

## Eviction

Second chance (clock) per shard: a hit marks the entry, the hand clears the
mark the first time it passes and takes the entry the second time. Reserved
(being made) cells are never taken. A copy happens under the shard's lock, so
a cell cannot be reused while it is being read.

## The decode cache (same switch)

`filled` read each slot's record with `descriptor::view(handle)`, which takes
the lock of the title's whole view list. With the switch it asks `decode`:
a 64-shard cache keyed by the record key (generation above, entry below).

Why the key identifies the view: a record names an entry `i` of the view list
and the entry's generation. The list holds one view for `i` until a release
ends it, and the release gives `i` a new generation first (`Views::forget`,
`Views::free_ownerless`), before `i` can hold another view. So `(i,
generation)` is the view while the generation is current. Both end paths now
call `native::view_ended`, which drops the decode. A decode made just before
the release is not kept: it is published only if `ended_count()` is unchanged
since it was read, asked under the shard lock that `view_ended` also takes.
Only list entries (generation kind 0) are cached; constants and placed views
are held whole in the record and cost nothing to read.

What is **not** skipped on a hit: `slot_for`'s `resolve`. It looks at state
that changes without a new record (whether the host texture exists yet,
whether a buffer lies in native memory), so skipping it would hand out stale
slots. The decode cache removes the global lock, not the resolution.

## Counters and log

All existing counters keep their meaning (`FILL_MADE`, `COPY_*`, `RAW_MADE`,
`NullMade`, `TWIN_MADE` count slots, on a hit as on a miss). One new line
beside the existing native descriptor lines (every report, as they are):
`native descriptors, view cache`: hits, misses and evictions a frame and the
entries held, for views, samplers and the decode cache.

Timers: `view creation` is now the creation calls on misses only; `copies`
holds the cache's `CopyDescriptorsSimple` (and the lookup under the lock);
`view cache keys` (new) is the resolution that makes the key; `per-slot
records` is unchanged.

## Expected effect, and what is not done

Steady state is hits: one lookup and one one-descriptor copy per slot instead
of a creation call, and no raw twin creation. Not measured; the numbers above
are the ones to compare against. Costs that remain per slot: resolving the
view (a native-memory lookup for buffers, a texture lookup for textures), the
slot's words and record writes, `slot_for`.

Not done: batching the copies of consecutive slots into one call. `make` is
one slot at a time and the cache lookup is per slot; batching would need the
fill loop to collect hits first. The `shows::wrote` diagnostic (a debug note
of which object a descriptor showed) is not called on a hit.

## Tests

`viewcache.rs` has unit tests for the key (every field of every view kind,
the heap, flags and ids), for a resource generation change missing, and for
the shard, reservation and clock logic (second chance, full shards, duplicate
publication, the `still` check, threads). `native.rs` has tests that the
switch off leaves the old path, and the timers. Nothing here was compiled or
run when it was written.
