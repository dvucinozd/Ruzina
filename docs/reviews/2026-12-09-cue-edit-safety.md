# Cue edits on one track, on both decks (2026-12-09)

Branch `ogranak/cue-edit-safety`, from main `c8a3093`; PR #233, on the board as s289.

## Why

An outside review of main `2993aac` (2026-12-08) found three ways a cue edit on the
legacy JC1060 core could be lost or land on the wrong list. All three were checked
against the code and hold:

1. **The same track on both decks.** Memory cues (`memory_own`) and Hot Cues (the deck's
   local bank in `ruzina-deck`) were kept per deck. The flash queue keeps only the
   newest bank of a track and kind (`CueSave::replaced_by`). An edit on deck 2, made from
   its own copy, replaced deck 1's waiting bank: deck 1's cue was lost, and deck 2 did
   not show it either. The native runtime already gives each deck with the track the
   new Hot Cue bank (`product_runtime.rs`); the legacy core did not.
2. **STORE before the export's grid.** The grid (with the export's memory cues) reaches
   the USB task through a mailbox, and taps were handled before the task took it. A
   STORE in that turn started from an empty list and left the export's memory cues out.
   The grid was matched by catalogue index only, so an older grid with the same index
   from the other stick could also stand in.
3. **A late DELETE or RESET.** The edits named only the deck (and a row). Taken after a
   load had finished, or after the list had changed, they acted on another track's list
   or on another row.

## The change

All in `firmware-idf/legacy-jc1060/rust-core/src`.

- **One track, one list (`deck_engine.rs`).** A memory cue edit (STORE, DELETE, RESET)
  goes to every deck that has the track loaded (`decks_with`, `keep_memory`), and each of
  them publishes the new list. A Hot Cue bank the deck saves (`PersistHotCues`) is given
  to the other deck with the track too (`update_local_hot_cues`), as the native runtime
  does, before it goes into the flash queue. The next edit on either deck then starts
  from both.
- **The export first.** `refresh_mix` (`controller_midi.rs`) takes the loaded tracks'
  grids before it handles the screen's taps. The grid carries the screen serial of the
  track it was made for (`Grid::serial`, set in `publish_track`), and the engine uses its
  memory cues only when both the index and the serial match the loaded track. Until then
  `exported_memory` is `None`, and `memory_bank` refuses the edit instead of starting
  from an empty list.
- **Edits name their list (`deck_view.rs`, `slint_ui.rs`).** Each deck's memory list has
  a revision that a load and each edit move (`memory_rev`). The screen keeps the key of
  the list it shows (`show_memory_key`: 13 bits of the track's serial and 6 of the
  revision), and STORE, DELETE and RESET carry it in their touch word.
  - STORE and RESET need the same track only, since they do not depend on a row.
  - DELETE needs the same list: a row number means nothing in another one. A DELETE
    tapped on a list that has since changed does nothing, and the DJ taps again on the
    new one.
  - The review proposed carrying the cue's start time in DELETE. The list key does the
    same job, fits the touch word, and covers STORE and RESET as well.

Not changed: the Web Remote does not edit memory cues; the native runtime has its own
path.

## Tests

`deck_engine/tests.rs`, from the reviewer's three tests (`main-2993aacc-regresijski-testovi.patch`)
and one more:

- `memory_cues_stored_on_both_decks_of_one_track_keep_both`: STORE on deck 1, then on
  deck 2. Both decks list both cues, and the bank waiting for flash has both.
- `hot_cues_set_on_both_decks_of_one_track_keep_both`: Hot Cue A on deck 1, D on deck 2.
  The waiting bank has both, and both decks' pads show both.
- `a_memory_edit_waits_for_the_loaded_tracks_export`: STORE before the grid is taken is
  refused; once it is taken, the stored list has the export's cues and the new one.
- `a_memory_edit_tapped_on_a_replaced_list_does_nothing`: a DELETE tapped on the list
  before a STORE moved its rows does nothing, and the same row tapped on the new list
  deletes. A RESET with another track's key, or tapped before another track was loaded,
  does nothing.

The reviewer's versions of the first three fail on main `c8a3093`. `deck_view/tests.rs` round-trips
the new touch words. Rust checks for the board (fmt, clippy, all 21 test runs).

## On the board

s289 (app `8aa97062…`, version `s289`) is main `c8a3093` with this change. It was sent
from the Web Remote into ota_0 and kept (`ota keep slot=ota_0 result=ESP_OK`); s288 stays
in ota_1. The owner loaded one track on both decks, stored a memory cue on each and set a
Hot Cue on each, stopped the decks and reloaded the track: "sve radi".

The log (`s289-cue-edit-safety/run-1.log`), from s289's boot on:

- six cue banks reached flash (event 17);
- 0/0 underruns;
- the longest fill was 2819 µs;
- no panic or abort.
