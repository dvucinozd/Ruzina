# Storing and deleting memory cues on the deck (2026-12-08)

Branch `ogranak/memory-cue-edit`, from main `46641b3`; on the board as s284.

## Why

The deck showed and called the memory cues the Rekordbox export brings (PR #139), but
could not change them. The donor firmware (Pajoniiir) stores and deletes memory cues on
the deck and keeps them per track (`memory_cue_store.c`, `deck_core.c`); this was the
second gap of the donor comparison on 2026-12-08, after Censor (#225). The owner chose
the screen for it, with a RESET that brings back the export's list.

## The change

- **The list (`ruzina-hot-cues`, `memory.rs`).** A track's own memory cues are a
  `MemoryCueBank`: up to 16 cues (as many as the SAMPLER pads call), sorted by start, one
  per start, each a start and a memory loop's end. Once the DJ stores or deletes one, the
  track's own list replaces the export's whole list, as the donor does; RESET removes it
  and the export's list stands again. All deleted is a list of its own (empty), unlike
  none.
- **Flash.** The bank is one 132-byte record in the Hot Cue journal, next to the track's
  Hot Cues, under the key `m` + the first 7 bytes of the track id in hex (the Hot Cues'
  key has `h`; the donor keys memory cues with `m` too). Times take 24 bits of
  milliseconds (up to about 4 h 39 min); the record carries the whole track id, so a key
  shared by two tracks is refused, as for Hot Cues. RESET writes the journal's delete
  entry. The journal format is unchanged.
- **The engine (`deck_engine.rs`, `deck_transport.rs`).** The save queue now holds a
  `CueSave`: a track's Hot Cues, its own memory cues, or their reset, so memory cues reach
  flash the same way Hot Cues do (only while no deck plays, kept until flash holds them,
  the newest of a track's kind replacing a waiting one). At a load the engine takes the
  track's own list from flash, unless a newer one still waits in the queue.
  - STORE (`memory_store`) keeps where CUE returns to, or the running loop whole, as a
    memory cue; the deck does not move. No room past 16.
  - DELETE (`memory_delete`) removes memory cue n of the list the deck shows.
  - RESET (`memory_reset`) drops the track's own list.
  - The SAMPLER pads and the list's taps call the track's own list when it has one.
- **The screen (`ui/overview.slint`, `slint_ui.rs`, `deck_view.rs`).** The Hot Cues
  page's MEMORY list has STORE and RESET where the title was, and DELETE beside MEMORY:
  with DELETE lit, a tapped memory cue is deleted (its frame turns red), and DELETE goes
  out. RESET is grey until the track has its own list; STORE is grey with 16. The engine
  publishes the track's own list after a load and each edit (`deck_view::publish_memory`),
  and the screen lists and marks it on the lane and the overview in place of the
  export's. The edits are touches the USB task gives the engine itself, as an overview
  tap's seek is (`TouchControl::MemoryStore`, `MemoryDelete`, `MemoryReset`).
- Flash telemetry: a memory bank that reaches flash reports event 17, as a Hot Cue bank
  does; the Settings page's Hot Cues line counts both.

Not in this change: the Web Remote (owner: the screen first), the DDJ-400's MEMORY and
DELETE buttons (its profile maps them; no DDJ-400 here), the FLX4 (no MEMORY button).

## Tests

- `ruzina-hot-cues`: `a_bank_keeps_its_cues_sorted_one_per_start_and_at_most_sixteen`,
  `a_record_round_trips_and_refuses_another_track_or_damage`,
  `the_journal_keeps_memory_cues_beside_hot_cues_and_a_reset_removes_only_them` (on the
  real journal backend over a RAM flash).
- Engine: `the_memory_list_stores_deletes_and_resets_the_tracks_own_memory_cues`: STORE
  of the cue point and of a running loop, DELETE, the pads calling the own list, RESET,
  one memory bank queued per track, a reload while the reset still waits for flash, a
  reload from flash, another track's record, 16 full.
- `deck_view`: the touch queue carries STORE, DELETE n and RESET.
- `render_screens` draws the MEMORY lists open (`cues-memory.ppm`).

## The audio fill's stack

A load lands in `Engine::transport`, inside the UAC fill on the 8 KiB USB client stack.
The first s284 build was refused by the build's stack check: publishing the memory list
there allocated (the screen mailbox's `Box`) and took the fill's call chain to 8 KiB.
The engine now only marks the list unsent there and sends it on the USB task's next turn
(`publish_memory_lists`, after the marks). The search for unsaved banks then copied whole
`CueSave` values through iterator adapters (3888 bytes); it now walks references, and
the track's own list is taken out of line (`take_own_memory`). s284's fill chain is 3152
bytes, against 2800 on s283 and a limit of 4096; the rest is the larger load result.

## On the board

s284 (app `18a0971c…`, version `s284`, `f41f844`), sent from the Web Remote into ota_1 and
kept. The owner went through STORE at the cue point, DELETE, a reload of the track (the
list stayed) and RESET: "Sve radi". STORE of a running loop was optional and is not
reported. The log
(`s284-memory/run-1.log`) has three memory banks saved to flash, each in about 20 ms and
only once the decks had stopped, no journal failure, 0/0 underruns, and a longest fill of
3221 µs since the boot. The FLX4 detached and attached once at boot, as on s282 and s283.
