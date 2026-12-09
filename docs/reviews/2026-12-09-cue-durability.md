# Cues that flash could not read are never overwritten (2026-12-09)

Branch `ogranak/cue-durability`, from main `f68993c`.

## Why

The outside review of main `f68993c` (2026-12-09), findings 1 and 2. Both were checked
against the code and hold.

- **1. An edit after a failed read replaced flash's cues.** When the load's journal read
  hit a flash error, `sticks.rs` closed the journal and sent `persisted_cues: None`. The
  engine took that as "no bank": the deck got the export's cues, and the first edit made
  a whole bank without the pads flash held. Once the journal opened again, that bank
  replaced the stored one. Own memory cues went the same way. And a flash error on the
  second read (memory cues) threw away the Hot Cues the first read had found.
- **2. A late load of the same track brought back an older bank.** At a load the engine
  took a bank still waiting for flash, else the one the load had read. If the other deck
  saved an edit of the same track, and flash confirmed it, between that read and the
  engine taking the result, the new deck got the bank from before the edit, and its next
  edit wrote that back over flash.

## The change

All in `firmware-idf/legacy-jc1060/rust-core/src`.

- **Unknown is not none (`deck_transport.rs`).** `LoadResult::unread` names what flash
  holds of the track that could not be read: `UNREAD_HOT`, `UNREAD_MEMORY`. A load with
  the journal down marks both.
- **Reads apart (`sticks.rs`, `load_cues`).** It returns `PersistedCues`: each kind read,
  none, or unknown. A flash error on one read no longer costs the other. Any unknown kind
  still closes the journal, as before.
- **Unknown kinds stay off flash (`deck_engine.rs`, `persist`).** Hot Cue edits, memory
  STORE, DELETE and RESET go through `persist`. For a kind flash could not read, the edit
  stays on the decks with the track, as long as it is loaded, and is not queued. A bank
  or list still waiting for flash from earlier is whole, so it clears that kind.
  - The Settings page's Hot Cues line adds "N not saved" (`deck_view::HOT_CUES_UNREAD`),
    counting tracks, not decks.
  - Loading the track again, with flash read, gives flash's cues back.
- **The other deck's cues win (`deck_engine.rs`, load commit).** When the other deck has
  the same track loaded, the new deck takes, of each kind the other deck knows or has
  edited, its Hot Cues or its own memory cues, and what is unknown of them. Edits on
  either deck reach both, so its copy is the newest. A kind the other deck could not read
  and did not edit comes from this load's read instead, and the other deck takes it too.

Not changed: the journal, its format, and when it opens again. Merging an edit into
flash's bank once it can be read is left out: it would need per-pad merging, and the
read error itself has not been seen on the board. A late load whose other deck has
already moved to another track still takes what flash held at its read: that needs the
other deck to load, and the save to finish, while one result waits.

## Tests

- `sticks.rs`:
  - `a_tracks_hot_cues_and_memory_cues_are_read_apart`: a broken flash now leaves both
    kinds unknown.
  - `a_flash_fault_on_the_second_read_keeps_the_first`: the memory cues' read fails, and
    the Hot Cues read before it still come.
- `deck_engine/tests.rs`:
  - `an_edit_where_flash_could_not_be_read_stays_off_flash_and_flash_keeps_its_cues`:
    the review's case. Pad D set where flash's pad A was unknown is not offered once the
    journal opens again, and Settings counts it. A reload with flash read gives pad A,
    and the next edit saves A and D.
  - `a_memory_edit_where_flash_could_not_be_read_stays_on_the_decks`: STORE and RESET of
    an unknown list queue nothing; one track on both decks counts once.
  - `a_late_load_of_a_track_on_the_other_deck_takes_that_decks_cues`: the review's case.
    Deck 2's late load gets pad A, and its edit keeps it.
  - `a_track_flash_could_not_read_takes_a_later_read_on_the_other_deck` (Codex on #236):
    deck 1 has the track with flash unknown and no edit; deck 2's read gives both decks
    flash's cues, and deck 1's next edit is saved with them.
  - `an_edit_where_flash_could_not_be_read_wins_over_a_later_read_on_the_other_deck`:
    an edited unknown kind stays the other deck's; an unedited one is filled in.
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

No flash read failed, so no kind was unknown and Settings showed none "not saved".
