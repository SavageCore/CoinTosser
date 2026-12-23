# Constant buffers through root parameters (LARP_NATIVE_CBV_ROOT)

Plain-English notes for the native descriptor path. Line numbers are for the
tree this was written in and will drift.

## The problem

In the detailed test scene the game fills about 62,000 small descriptor tables
(about 379,000 slots) a frame. Almost every table holds a per-draw constant
buffer view (`View::Constant`). A constant view names a different address on
nearly every draw, so a table that holds one is never "persistent": the table
cache (`LARP_NATIVE_TABLECACHE`) saw about 300 hits in 61,800 probes. The
direct ring (`LARP_NATIVE_FILLRING`) also ran out of room about 1,188 times a
frame at 131,072 slots.

## The design

With `LARP_NATIVE_CBV_ROOT=1` the constant buffers that sit in tables are no
longer read through the table. They are read through root CBV parameters. The
table keeps only the textures and buffers, and those repeat across draws.

1. Shader side (larp-shader). A native program asks, for every fixed table
   CBV it reads, for one root CBV register (`native_table_cbv`,
   `emit/lower.rs:13698`). One register per distinct (table slot, entry), so
   several reads of one entry share it. A CBV chosen at run time (the GPU picks
   the entry) cannot be a CPU-set root address, so that program is refused
   (`"a table CBV selected at run time"`). Both the vector and the scalar
   constant reads use the root form (`lower.rs` near 10746 and 18525). The
   switch is `native_cbv_root()` (`emit/mod.rs:224`). It does not need
   `LARP_NATIVE_RAWCBV` or `LARP_NATIVE_CBV_SNAPSHOT`, and when on it replaces
   the snapshot planner's per-stage quota (`lower.rs` near 13274).
2. Budget. Each root CBV costs 2 DWORDs of the 64-DWORD root signature.
   `native_refusal` (`emit/mod.rs:291`) counts user data plus 2 DWORDs per root
   CBV, SRV and UAV; over 64 it refuses the program with "table root CBVs exceed
   64 DWORDs" (`CBV_ROOT_BUDGET`, `emit/mod.rs:233`). It also refuses a
   program with a constant read that has no root binding. A refused program is
   not native: it keeps the listed form, and the refusal shows up in the usual
   native refusal line (`draw::native::refused_line`). `root_overshoot`
   (`lower.rs:428`) does not try to drop a subset in this form.
3. Binder (larp-gpu). Nothing new was needed. The native draw path already
   calls `bind_promoted_cbvs` for every stage (`draw.rs:6057-6068`), and
   `promoted_cbv_gpu` (`draw.rs:8496`) reads the title's own 32-byte record
   from the bound table (address and size), finds a 256-aligned GPU address
   (fed heap, upload block, per-list scratch snapshot, or card copy) and sets
   the root CBV. The lifetime and snapshot rules are the ones of
   `LARP_NATIVE_CBV_SNAPSHOT`: a CPU-written range is copied into list scratch at
   submission, a GPU-written range is read on the card, and the per-list cache is
   dropped when the indirect epoch changes (`prepare_cbv_cache`).
4. Fills (`descriptor/native/batch.rs`). `separate_roots` (`batch.rs:56`)
   finds the constant records of a table (inline constants and view-list
   entries that decode to `View::Constant`), replaces each with one fixed
   canonical record (`ROOT_RECORD`) and remembers the real key per position
   (`RootKeys`, `tables.rs:22`). No descriptor is made for those slots
   (`prepare` returns `src: None`; `stage` and `visible` skip them, `batch.rs:394`).
   The table cache key is the hash of the canonical records, so two tables that
   differ only in their constant buffers share one cached block, and the root
   slots add no dependency, so they no longer stop persistence. Each fill keeps
   its own keys on its address mapping (`install_with_roots`, `tables.rs:431`),
   never on the shared block, so a bound slot still resolves to the right
   record.
5. Pool slots. A pool or ring slot (index at or above the title heap) that
   would hold a constant buffer is marked `STAGED_ROOT` instead of getting a
   descriptor (`native.rs:3225`). The ring copy (`material_runs`,
   `native.rs:448`) copies only the runs between those marks. Title heap slots
   (below `count`) keep real descriptors because whole-heap roots may be read
   by any program.
6. The shader cache key changes with the switch (`shader_cache.rs:434`), so a
   translation made with it never loads for a run without it.

## Why the GPU still reads correct data

* The program reads constants only where it was told: a root CBV register for
  that exact table entry. It never reads the skipped descriptor.
* The root CBV address comes from the same title record, read at bind time,
  with the same snapshot and lifetime rules as `LARP_NATIVE_CBV_SNAPSHOT`.
* Skipped slots are never copied (`material_runs`), so a recycled descriptor in
  the staging heap cannot reach the visible heap.
* A program that cannot use root CBVs (too many, or run-time chosen) is not
  native at all, so nothing native reads the table's omitted constants.
* With the switch off none of this runs.

## Task A part 1: why probes are not persistent

`tables.rs` counts, once per table probe, the first reason it could not be
published (`NonPersistent`: constant view, temporary set name, counted UAV, other),
and logs it beside the existing table-cache line:
`native nonpersistent probes per frame: ... constant view, ... temporary set name, ... counted UAV, ... other`
(`tables.rs:509`). It runs whenever the table cache is on, with or without the
root switch. A root-form table no longer counts as "constant view".

## Task B: correctness

1. Texture invalidation is now by overlap. `Dependency::Texture` carries
   (start, end) with the end from the placed byte size (`tables.rs:62`); a mip
   handle is a one-address identity. A watcher set keeps them in the same
   `Ranged` index `stage.rs` uses (`stage.rs:1097`, `meeting`), so a change over
   any part of the range invalidates (`Events::changed`, `tables.rs:101`).
   Test: `interior_changes_hit_all_overlaps_but_mip_handles_are_singletons`.
2. A committed (non-placed) texture behind a view-list entry now has a
   dependency (`Dependency::Object`, `tables.rs:77`, taken in `prepare`).
   `texture_grew` and the new `texture_retired` (called from `Resource::drop`,
   `resource.rs:2714`) invalidate it, even with the retry pass off
   (`native.rs:1026-1037`). Test:
   `replacing_a_committed_texture_invalidates_the_same_list_entry_and_bound_mapping`.

## Task C: direct ring size

Direct fills reserve room for every fill, bound or not, about 380,000 slots a
frame. `direct_ring_slots` (`native.rs:541`) uses `frames * 393,216` (six 64K
blocks per frame, `frames` from `native_present::latency(2)`) when the direct
ring is on, with `LARP_NATIVE_RINGSLOTS` still overriding. The ceiling is the
1,000,000 visible heap minus 262,144 title slots, the 32,768 alternate region, 3
nulls and, with the table cache on, its 262,144 slots: 442,941 with the cache,
705,085 without. So one frame always fits (393,216). Two frames fit only
without the cache; with the cache the ring is clamped to 442,941, about 1.1
frames. The cache's 262,144 and the 262,144 title slots were kept, as asked,
rather than shrunk. The old bind-time ring keeps 131,072 (`ring_slots_wanted`,
`pool_partition`, `native.rs:548-562`). The ring does not grow at run time.

## Switches

All default off. With all off nothing changes (one cheap lookup per texture
drop and grow remains).

* `LARP_NATIVE_CBV_ROOT=1`: the whole feature (needs the native descriptor
  switches that already gate the native path: `LARP_NATIVE_DESC`, `UNBOUND`).
* Existing, used together: `LARP_NATIVE_TABLECACHE`, `LARP_NATIVE_FILLRING`,
  `LARP_NATIVE_RINGSLOTS`, `LARP_NATIVE_CBV_SNAPSHOT`.

## Expected per-frame savings (to measure, not measured)

* About 379,000 fewer descriptor writes where constant slots dominate, and
  fewer copy calls for the rest.
* Table cache hit rate should move from about 0.5 % toward the share of draws
  that repeat the same textures and buffers (the nonpersistent line shows what
  is left). Hits skip the whole fill.
* Fewer ring overruns once the direct ring has room for a frame.
* Cost: one root CBV set per distinct table constant per draw, resolved through
  the existing per-list cache.

## State at hand-off

* Done: the switch, the shader form and budget refusal, the fill and cache
  changes, the counters, task B, task C sizing, and tests for them. Tests:
  larp-gpu 1244 passed (42 ignored), larp-shader 348 passed, plus the
  known failure `tiled_shadows_keep_distinct_routes_and_guarded_fallbacks`.
  `cargo check -p larp-gpu` is clean apart from one existing dead-code warning
  (`Slots::new`).
* Nothing was run in the game. No D3D12 test exercises the root binding end to
  end; the binder path is the existing snapshot one.
* Untested risk: a draw that mixes a native stage and a refused stage. Table
  slots in the pool are left without descriptors for constants; if a
  refused (non-native) program ever read a pool slot's native descriptor
  directly it would get a null. The old path decodes the title's own tables, so
  this is believed safe, but check with the refusal line on.
* Untested risk: the root-CBV count per program rises when the switch is on;
  count how many programs are refused for budget in a real scene.
* The ring does not grow; with the table cache on it holds about 1.1 frames.
* Several tests need the switch set per thread (`TEST_CBV_ROOT`); the real
  environment switch is read once at start-up.
