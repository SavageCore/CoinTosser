# PC water query (milestone M-B)

The first piece of the game's rendering that runs on a PC Direct3D 12
module of ours, patched in at the level of the engine's own functions,
and not through the emulation of the console's API. It is the engine's
CPU water query step. Off by default; with the switches off nothing is
installed and nothing changes.

Code: `crates/hustler-pc` (the module), `crates/larp-gpu/src/pc_interop.rs`
(the one file of read-only glue), `apps/larp/src/run.rs` (one call:
`hustler_pc::install`). Studies this rests on, local only:
`WORK\ref\clean\native\ENGINE_RENDER_BACKEND.md` and
`WORK\ref\clean\native\GCTX_AND_MB.md` (sections 3 and 7), with the
decompiled step in `WORK\ref\clean\native\gctx_decomp\141491050.c`.

Build: `game_scarlett_master.exe` 1.0.2.1, BLAKE3 `b99f876b...9e93`
(`crates/hustler-pc/src/title.rs`, `BUILD`). Another image gets a warning
line and no detour. RVAs are image offsets.

## Switches and log lines

| Switch | Meaning |
|---|---|
| `LARP_PC_WATER=1` | The PC path runs the step's dispatches. The engine's own dispatches stop once the PC resources are up. |
| `LARP_PC_WATER_CHECK=1` | Both paths run; each of the 32 results is compared bit for bit when the engine reads it. The engine keeps reading its own result, so a wrong PC result changes nothing on screen. Alone it turns the module on. |
| `LARP_PC_WATER_DEFER=1` | Submit a call's list at the start of the next call (see Risks, ordering). Off by default. |

Log lines, all target `pc water`:

- At install: `the water query step at title+0x1491050 is detoured; ...`
  (or `not detoured: <why>; the engine's path stays`, or `not installed: no
  table for this build`).
- Once, at the first dispatch, what was set up: `set up: program <hash> (<n>
  user dwords, lists true, samplers false), tables at title root parameters
  <a> (record <r>) and <b> (record <r>), 32 targets of 64x64 format <f>, ...`;
  or why not: `the engine's path stays: <reason>` (every refusal of
  `abi::plan` names what it could not bind).
- Every 300 calls of the step, PC mode: `<n> frames: dispatches, results
  written, results missed, sample views not found`.
- Every 300 calls, check mode: `pc water check: 300 frames: items compared X,
  items equal Y, max difference Z, first differing item I (row R, byte B),
  results missed M`. "Max difference" is the largest distance between 32-bit
  words as unsigned integers (for a float target of one sign, units in the
  last place). Padding bytes of a row are not compared.

## The engine contract that is replaced

The step is `tex_water_query_readback_step_q`, title **+0x1491050** (thunk
+0x1491040; study section 3.2: called from +0x2623db0 in the render phase, and
from +0xa8dde0). The state machine of its 32 items (stride 0x290 from the
pointer at +0x7665d80, count at +0x7665d68; state at +0x158) is:

1. state 1: gather up to 16 sample requests, build the 0x220-byte constant
   block (16 records of 32 bytes from +0x20; the live count at +8; record j's
   heap index at +0x30 + 0x20 j, an index into the title's 32-byte view heap
   whose record 0 is at the address in the global +0xa943aa8), then make six
   calls on the recording wrapper `{vtable, ctx}` and set state 2;
2. state 2: count down one call;
3. state 3: declare the target CPU-readable, ask for its CPU address (retargeted
   by `apps/larp/src/copyback.rs` to the emulation's readback buffer of the
   target), and copy the 64x64 result out. No fence anywhere: the engine reads
   the result two calls after the dispatch.

The six calls are: transition the target to unordered state (wrapper +0x1f0);
bind its unordered view (+0x90); upload the constants (+0xb8, 0x220 bytes);
set the compute program (+0x60; program set `water_river_flow_tile_cache`,
shader id found by hash `0xefb624e8`); `Dispatch` (+0x160, `(N*N+63)>>6` = 64
groups for N = 64); and in state 3 the readable declaration (+0x1b0).

**Why the step and not a narrower function.** The 32 dispatches are made in
one function; the step itself is the narrowest engine function that owns them.
The functions inside it (the sample gatherer +0x1fb6aa0, the constant-block
builder, the result copy) have no PC-side meaning and are left to run as they
are. What changes is where its six calls go.

**How the step is replaced** (`crates/hustler-pc/src/capture.rs`,
`Proxy::new` line 83; hook `step` in `lib.rs` line 174). `larp_loader::detour`
puts our `step` over the first 8 bytes of +0x1491050 (`push r15; r14; r13;
r12`, no relative operands, compared by the loader before it writes). Our
`step` hands the original a **proxy** wrapper with the same two first fields,
whose function table is the engine's with the six slots above ours. The
original code runs untouched (state machine, gathering, constants). Each of
the six calls is recorded (view object, handles, the 0x220 bytes, the program
record, the group counts) and, in check mode or while the PC resources are not
up, also forwarded to the engine's function. In PC mode with the PC resources
up they are not forwarded: nothing is recorded in the engine's lists for the
step, so the emulation neither dispatches nor copies the target back. The
state transition (+0x1f0) and the readable declaration (+0x1b0) are also
withheld then, so the emulation's tracker stays consistent (it never sees the
target leave its state) and cannot copy stale data over the PC result.

Per call, in `lib.rs`: `before` (line 225), then the original through the
proxy, then `after` (line 306).

- `before`: submits the deferred list (if `LARP_PC_WATER_DEFER`), then for each
  item with a pending PC result whose state is now 3, `consume` (line 259):
  waits for its fence value, then (PC mode) copies the result into the
  emulation's readback buffer of the target, the memory the engine reads
  immediately afterwards, or (check mode) compares it with what the engine's
  path left there.
- `after`: on the first dispatch makes the PC resources (`try_set_up`, line
  378), builds one `Job` per captured dispatch (`job`, line 452) and submits
  all of them as one list.

## PC resources and the list

`crates/hustler-pc/src/pc.rs`, created once, lazily, at the first dispatch,
when the emulation's pipeline of the program is ready:

- 32 unordered 64x64 textures of the title's query-target format (read from
  the emulation's host description of the title's target; typeless formats
  get a typed twin) in `UNORDERED_ACCESS` state; one readback buffer with one
  slot per target, at the copy pitch of that texture, which is the pitch of the
  emulation's buffer of the title's target (same description, same rule);
- a root signature built from the converted program's own binding contract
  (`abi.rs`): root constants at `b0` for the user-data dwords, a root SRV at
  `t252` space 1 for the lists, the canonical immediate samplers, and
  direct heap indexing flags;
- a compute pipeline from the converted program's DXIL;
- a shader-visible descriptor heap of 32 x 18 slots (per item: 16 sample
  views, the target's unordered view, a raw view of that item's constants);
  an upload buffer of constants (0x300 per item) and one of lists (256 bytes
  per item);
- its own compute queue, fence, command allocator and command list.

Each call: one command list, all dispatches in it (`Water::run`, line 453):
write each item's constants and lists, create its views, set the user-data
and list roots, `Dispatch`; then one barrier batch (targets to copy source),
the copies into the readback slots, one barrier batch back to unordered; close;
`ExecuteCommandLists`; `Signal`. The previous submission is waited for first
(the allocator, constants and heap slots are reused).

**What is rewritten for the PC heap.** The constant block's sixteen heap
indices are indices into the *title's* view heap. They are resolved to host
textures (interop 2 below) and rewritten to this module's heap slots
(`prepare_block`, `lib.rs` line 502). The program reads its unordered and
constant views through the lists (`SLOT_TABLES`): the dword of a table is the
list offset of its first entry shifted left by five, and list word
`(dword >> 5) + entry` is the view's heap slot. The unordered table starts at
list word 0 and the constant table at word 32; the entry of each view is its
record in the title's layout object of that table (`layout.rs`; read from the
program record: layouts at P+0xe8+8t, user slots at P+0x108+t, the tables
named by the low two bits of the handles). Constants are viewed as a raw
buffer (`ByteAddressBuffer`), which is how the translation reads a table
constant view unless it was translated in the native-bind form.

## Interop with the emulation (transitional)

Every use, and nothing else. All are lookups; none records, binds, submits
or changes state of the emulation. They are in
`crates/larp-gpu/src/pc_interop.rs`; the module itself touches no other
`larp-gpu` item.

1. **The host `ID3D12Device`** (`host_device`). The PC queue, fence, heap and
   resources are made on it; the emulation's queues are not used.
2. **A title view-heap record -> the host texture the emulation made for it**
   (`title_view_texture`): `descriptor::view` then `resource::host_copy_made`.
   Water sets A and B are still written by emulated passes. Only plain shader
   views of title textures are resolved; anything else is a null view and is
   counted ("sample views not found").
3. **The host description of the title's query target** (`title_texture_desc`)
   for the format and size of the 32 PC targets.
4. **The emulation's readback buffer of the target** (`query_target_buffer`,
   `copyback::buffers::texture_buffer`, the case the step's state 3 already
   asks for). It is the memory the engine reads the result from; the PC path
   writes the result there after the fence (PC mode) or compares with it
   (check mode).
5. **The converted program** (`compute_program`): the emulation's translation
   of the program, in its form without promoted bindings, with its DXIL and
   its binding contract. This is the **one non-native input**, to be replaced
   by a hand-written PC shader. Its identity is the pipeline object the
   program record names at +0x120 (the layer's pipeline object; the register
   words the engine reads at +0x10..+0x2c are the layer's `Pipeline::packet`,
   `pipeline.rs` assert at line 1161).

Not used: `list/thin.rs`, `heapfeed*`, `heap_events.rs`, `shadow.rs`,
`descriptor/host.rs` (nothing in them is edited; item 2 calls two functions
of `descriptor.rs` and `resource.rs`), the old binder, the emulation's
submission or fences.

## How to test

1. Unit tests (no GPU, no title): `cargo test -p hustler-pc`. They cover the
   switches, the binding plan and its refusals, the layout parser, the proxy
   (the six calls recorded, swallowed or forwarded), the constant rewrite,
   the lists, the comparison and its 300-frame line.
2. In game, solo is enough: any run that reaches ocean or river water.
   First `LARP_PC_WATER_CHECK=1`: read the setup line, then the check line
   every 300 frames. `items equal == items compared` and `max difference 0` is
   the milestone's pass. Then `LARP_PC_WATER=1` and look at boats.
3. If the setup line says the engine's path stays, the reason names what the
   converted program needs that the module does not bind; that is a finding,
   not a failure of the switch.

## Assumptions the code makes (each one is a place to look first)

- Wrapper table slots: the six offsets in `capture.rs` are those of the type 1
  and 2 wrapper table `0x1461ed2c0` (study section 5.4); the proxy copies
  64 slots (0x200 bytes) of the engine's table.
- The compute program record layout (P+0xe8, +0x108, +0x120) and the title
  layout object format are read from the study (section 1.3 and 2), not from
  a running title.
- The table dword and list-word rule (`(dword >> 5) + entry`) is read from
  `larp-shader`'s lowering (`heap_slot`, `host_table_dword(SLOT_TABLES, ..)`).
  A program translated in another form (direct tables, native bind, promoted)
  is refused. A wrong reading shows in the check as differing items.
- A heap index in the constants is used as `ResourceDescriptorHeap[index]`
  (the study's section 3.3: a bindless index into the view heap), so rewriting
  it to this module's slot is enough. If the program instead reads them
  through the lists, the check shows it.
- The sample textures are created with their own format (no view description).
  A typeless host texture would make `CreateShaderResourceView` fail the
  validation of the debug layer.

## Risks

- **Ordering with the emulation (the largest).** The sample textures are
  written by emulated passes on the emulation's queue. The PC queue is
  another queue on the same device and nothing orders them: the PC path
  reads whatever the texture holds when the PC list runs, and does not know
  its state (it assumes no barrier is owed). The engine's own dispatch runs
  after the same frame's earlier passes, so the two can differ by a frame:
  this will show in the check as a few differing items, not as garbage.
  `LARP_PC_WATER_DEFER=1` moves the PC list to the next call, behind the
  frame's submissions; the proper cure is an ordering through the emulation's
  fence, or making the source passes native (M-C). Neither was done here: it
  needs a change in the files this milestone may not touch.
- **Resource states.** If the emulation left a sample texture in a state the
  compute queue cannot read (a graphics-queue-only state), a debug-layer
  error appears and the result is undefined.
- **Result memory.** In PC mode the CPU writes into the emulation's readback
  buffer (a readback-heap mapping): fine for the CPU, but it is the
  emulation's buffer; it is not refreshed from the card while the PC path
  owns the target. A target that is dispatched in PC mode and read in check
  mode (switching switches needs a restart) is not a case.
- **Wrong table or constants reading** gives zeros or noise in boat motion;
  the check is built to find it. In PC mode there is no fall back after the
  engine's dispatch was withheld: a failed PC submission switches the PC
  path off (logged) and the engine's path resumes for later calls; the items
  in flight then read zeros once.
- **Blocking.** `consume` waits up to 3 s for a fence and `run` waits for the
  previous submission; both are normally already complete (two calls apart).
- Items are matched to dispatches by the unordered view object the step binds
  (item +0x280). If the engine ever binds another object, the dispatch is
  dropped with one warning.

## State at hand-off

- Implemented and compiling: detour, proxy capture, PC resources, one list per
  call with the 32 items' dispatches and barriers, fence, result delivery,
  check and its log lines, the setup/fallback line. `cargo check -p larp` and
  `cargo test -p hustler-pc` (26 tests) pass.
- **Not run.** Nothing here has run in the game or on a GPU. No D3D12 call of
  `pc.rs` has executed; the binding assumptions above are unconfirmed. The
  first run is `LARP_PC_WATER_CHECK=1` and the log lines say which assumption
  failed.
- Not done: ordering against the emulation's queue; resolving sample views
  other than plain shader views; a hand-written PC shader (the converted
  program is the only non-native input); the async-compute twin of the step.
- Files touched: new `crates/hustler-pc/**`, new
  `crates/larp-gpu/src/pc_interop.rs`; one line in
  `crates/larp-gpu/src/lib.rs` (`pub mod pc_interop;`); `apps/larp/src/run.rs`
  (the install call), `apps/larp/Cargo.toml` (the dependency), `Cargo.lock`.

## Where the step stops: the counters, and what makes it dispatch (12-21 follow-up)

First run (h160, a street, standing still): detour installed, no crash,
`dispatches 0` / `items compared 0` over 4,500 frames. The 300-frame line now
ends with the counters of `crates/hustler-pc/src/stats.rs`:

`step called N (no items K); item-states at entry [idle, gather, wait, read,
done, other]; tile flags [idle, requested, running, other]; calls with
requests pending P (most M); gather items: dispatched D, no request over the
tile S, other O; dispatches captured C`

(sums over the window of 300 calls; item counts add up per call). Reading it:
`step called 0` means the render phase never reaches the step (see gate 1);
`gather 0` and `requested 0` means no entity asked for water (gates 2 to 4);
`requested > 0`, `gather > 0` and `no request over the tile` high means tiles
were flagged but no pending request lies over them (gate 5);
`dispatched > 0` but `captured 0` means the proxy missed the calls.

### What makes the step dispatch (decompiles in `gctx_decomp\`, plus
`1428dc7e0`, `1410bcfb0`, `1410bd6b0`, `140fbe700`, `1429262c0`, `140634180`)

An item dispatches only in state 1. State 1 is set in one place only, the
engine's per-frame commit **+0x140fbe700** (thunk +0x140fbe6f0, called from
+0x1408de430), and only for an item whose tile flag (+0x3c) is 1. The flag goes
to 1 in **+0x1429262c0(box)**, for every item whose tile overlaps the box, and
that function has exactly one caller, **+0x1410bcfb0**, itself reached through
**+0x1400b6b50** (a component update callback: it calls `+0x1410bcfb0`, then
tail-jumps through the component table at global +0x1476af4e0, slot +0xa0). So
the chain is per entity, per update, not per camera:

1. Gate 1: the render phase calls the step only when the global byte
   +0x1476aaabb is 1 or `+0x140a74f40()` is true (`+0x142624040`; then
   +0x142623db0 calls the step). If the counter says the step is never called,
   this is the reason.
2. Gate 2: an entity with the water component is updated. The component is
   chosen by an archetype hash (`+0x1453bba70` picks the first component of the
   entity whose type, read at +0xd10 of its class, is not class 6 and passes
   +0x144ec8110; `+0x1410bd460` lists the hashes that count as "floating":
   0x27a48605, 0x07569ca0, 0x0faa24e8, 0x489b68b7, 0x4b8d58cf, 0x4c824c64,
   0x7aca28f3, 0xbccdacf1). I have no names for the hashes; they are the
   entity classes that float or swim (boats and the like), not the player's
   stance.
3. Gate 3: `+0x1410bd300` finds the entity's water data and `+0x1410bd360` (the
   same hash list, or `+0x1410bd580` in the other mode) says it queries the
   tile cache; only then is the tile box built (the entity's bounds, from
   +0x30/+0x40 of its record and its transform) and `+0x1410bd6b0` registers the
   request in the pending list (global +0x147b9a8c0, 0x80 bytes each, count at
   +0x147b9a854; the step reads this list). The request is dropped if the list
   is full (+0x147b9a850) and, for tile marking, if the entity's LOD class
   (+0x1410bd2e0 of byte +0x96, tested `< 2` by +0x1410bd570) is not near.
4. Gate 4: `+0x1429262c0` flags only items whose tile key is a real tile
   (the tile table at +0x147665d58..., key not 0xdeadbeef) whose box overlaps
   the entity's box. Tiles are the river and sea flow tile cache; items follow
   the tiles near the requesting entities.
5. Gate 5: in state 1 the step gathers the pending requests whose box overlaps
   its tile (the 16 sample records). With none (`+0x147b9a854` is 0 or none
   overlaps) the item goes back to state 0 and nothing is dispatched; the
   engine also asks `+0x140634180(tile box)` for the same test when it marks.

So no position is needed for the camera or the player; what is needed is an
entity of a water class updated near a flow tile. In a street scene with no
boats, floating props or such entities, no request is ever registered and the
step runs and returns, as the first run saw. The counters distinguish this
(`requests pending 0`, `requested 0`) from the step not being called at all.

### Places

The notes carry no coordinates of a river or canal. Scenes and routes of
the test tool (`WORK\ref\ext\pengvin\config\routes\tour.txt`, test data only)
name three places at sea level (z 2 to 7), by name only, not by what is
there: `busybeach 2201.70 1547.74 2.58`, `yhotelentrance 1968.40 1533.61 3.44`
(near it) and `golfisland 723.04 2385.31 6.41`. The street scene's
`busydowntown -652.87 -182.82 2.39` is the one that dispatched nothing. A
place alone will not do: a boat (or another water entity) must be near the
tile cache. The cheapest test is to spawn one by the engine's own means in
the scene and read the counters; `requests pending` is the first number to
move.

### An alternative pass, if the water step needs special conditions

Not proved, and I would not start it before the counters of the water step
come back. The only compute pass found that every scene runs is the average
luminance (auto exposure) of the post chain: program set `avgLuminanceCompute`
(loaded in `+0x1dc9460` into the effect's object at +0x90; shader id by hash
0xb71584aa at +0x98; binding handles +0 (table 3, name hash 0x39169f08), +0xa4
and +0xa6 (table 0, 0x40d6cb7b and 0x37847962); object built from
`+0x5bcb630`, `+0x5bca4a0`), whose result the title reads on the CPU through
the exposure value targets (`copyback::buffers`, `Case::ReadMap`). Its chain
from the render phase to its dispatch, its constants and whether it dispatches
once per frame are **not traced**: the loader above is initialisation only. It
reads the emulated HDR scene colour, so the ordering risk above would be much
larger than for the water step (the PC queue would have to wait for the whole
emulated frame), and its input is a texture a later milestone makes native.
Size: the detour, proxy, plan and check are reusable as they are; the new
parts are the capture of that pass's calls, its binding plan (probably one
table of views and a constant block), one target and a readback, about 400
lines and one more table of offsets; the unknown is the pass's own chain, one
more decompile round. A better first step is the layer's own phase count
(`LARP_PHASE_COUNTS`) in the street scene, to pick the compute pass with a
fixed number of dispatches per frame and no emulated input.
