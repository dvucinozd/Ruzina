# Taps on the screen name their track (2026-12-09)

Branch `ogranak/view-identity`, from main `2996445`.

## Why

The outside review of main `f68993c` (2026-12-09), findings 3, 4 and 5, and its note on
the cover read. All were checked against the code and hold.

- **3. A new track's list carried the old track's key.** When a new track came, the
  screen drew its export's memory cues at once, but `SHOWN_MEMORY` kept the old track's
  key until the new track's `MemoryList` came. A DELETE tapped in between named the old
  track, which the engine still had loaded, so it deleted a row of a list the DJ no
  longer saw. Clearing the deck did the same.
- **4. A Hot Cue tap had no track.** `TouchControl::HotCue` carried the pad and the
  press, not the track. A Shift + pad tap still queued when the next load came deleted
  that track's pad, and flash kept the loss. A memory cue tap (`Memory`) called the cue
  on the new track.
- **5. SYNC and Quantize took an older load's grid.** `grid_of` matched the catalogue
  index only. `exported_memory` also matched the load's serial. A grid left from an
  earlier load of the same index served SYNC and Quantize until the next one came.
- **Cover read before the load result.** In a turn, the client task read a waiting
  cover before it handed over finished loads and seeks. On s289 that took 81 and 39 ms,
  and it widened the windows above.

## The change

All in `firmware-idf/legacy-jc1060/rust-core/src`.

- **No list until it comes (`deck_view.rs`).**
  - `NO_MEMORY_LIST` is a key `memory_key` never makes: revisions count modulo 63, so
    63 is free.
  - `show_track` sets it, for a new track and for none. The deck starts with it too.
  - `Engine::shows` refuses it, so STORE, DELETE and RESET do nothing until the track's
    own list sets its key.
- **Taps name their track.**
  - `HotCue` and `Memory` carry the low 13 bits of the shown track's serial
    (`deck_view::shown_serial`), as `Seek` does. `HotCue` has its own marker bit (31) in
    the queue's word.
  - `Engine::takes_touch` drops a press or a memory cue call for a track the deck no
    longer has. A release always goes, so a held pad still lets go.
- **One rule for the loaded export (`deck_engine.rs`).** `loaded_grid` matches the
  index and the serial. `grid_of` (SYNC, Quantize, Beat Jump) and `exported_memory`
  both use it.
- **Results before covers (`sticks.rs`).** Finished loads and seeks go to the engine at
  the start of the turn, before a cover is read. A deck handed one is still not polled
  in that turn, as before.

Not changed: the playlist tree (finding 6), which stays as it was.

## Tests

- `deck_engine/tests.rs`:
  - `another_loads_grid_cannot_supply_sync_or_quantize`.
  - `a_new_track_on_the_screen_edits_no_memory_cue_until_its_list_comes`: STORE,
    DELETE and RESET between the new view and its list do nothing.
  - `no_list_key_is_never_a_lists`.
  - `a_late_touch_cannot_delete_a_hot_cue_or_call_a_memory_cue_on_the_next_track`:
    only the pad's release goes. Track B keeps pad D, and no memory cue is called.
- `deck_view/tests.rs`: the queue round-trips the new words.
- Rust checks for the board (fmt, clippy, all test runs).

## On the board

s291 (app `1c8ceb50…`, version `s291`) is main `f823260`, with this change and the other
review fixes of main `2993aac` and `f68993c`. It was sent from the Web Remote into ota_0
and kept (`ota keep slot=ota_0 result=ESP_OK`); s290 stays in ota_1. The owner played
the AIFF and WAV test tracks to their end, set Hot Cues and stored memory cues on both
decks, loaded one track on both decks, tapped cues right after a new load, and reloaded:
"sve radi".

The log (`s291-review-f68993c/run-1.log`), from s291's boot on:

- six cue banks reached flash (event 17);
- 0/0 underruns;
- the longest fill was 2788 µs;
- no panic or abort.

The time from a track's view to its load result was not measured.
