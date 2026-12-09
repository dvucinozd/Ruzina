# A bank the journal refuses no longer stops the others (2026-12-09)

Branch `ogranak/cue-journal`, from main `c8a3093`.

## Why

The outside review of main `2993aac` (2026-12-08), findings 4 and 9. Both were checked
against the code and hold.

- **4. One bank could stop every save.** The Hot Cue journal has 128 buckets, each with
  room for 24 tracks' records ((4096 − 32) / 168), and a key goes to its bucket by CRC.
  When a bucket is full, the journal answers `BucketFull` and writes nothing. The client
  task (`sticks.rs`) treated every error as a flash fault:
  - it closed the journal;
  - the engine put the bank back at the head of the queue;
  - each reopening offered the same bank and failed the same way;
  - after five reopenings every other bank stayed in RAM until a restart.

  A corrupt bucket, or a key held by another track (the key keeps 7 bytes of the track
  id), did the same. With about 1000 edited tracks a full bucket is unlikely; with about
  2000 it is close to certain. On a load the track's Hot Cues and memory cues were read
  in one step, so a memory read that failed threw away Hot Cues already read.
- **9. The save time counted the whole turn.** `HOT_CUES_SAVED` (event 17) measured from
  the start of the client task's turn. Stick work, a catalogue publish or the C display's
  detail could come before the save, so the event's value was an upper bound, not the
  flash's time.

## The change

All in `firmware-idf/legacy-jc1060/rust-core/src`.

- **Two kinds of journal error (`sticks.rs`, `journal_fault`).**
  - A flash error, or an offset outside the partition, is a fault. The journal closes
    and opens again later, as before.
  - `BucketFull`, `Corrupt` and a record error belong to one track's record. Opening the
    journal again changes nothing, and every other bucket still works, so the journal
    stays open.
- **Saving (`save_cues`).**
  - A refused bank is reported with event 18, value 4. The engine is told `Refused`:
    `SaveOutcome` in `deck_transport.rs` replaces the old saved/not saved bit.
  - The engine keeps a refused bank aside (`hot_cues_refused`, up to 4), not in the
    queue. It is not offered again, but a reload in this session still finds it
    (`unsaved`).
  - A newer bank of the same track and kind takes its place and goes to flash. With all
    four places taken, the oldest refused bank is dropped and counted lost.
  - The queue goes on with the next bank at once.
  - The Settings page's Hot Cues line adds "N refused" (`deck_view::HOT_CUES_REFUSED`).
- **Loading (`load_cues`).** A track's Hot Cues and memory cues are read apart. A record
  that cannot be read counts as none, and is reported with event 18, value 5; the other
  record still comes. Only a flash fault closes the journal.
- **Timing.** Event 17 now times the journal's work alone (`save_cues`). Values in logs
  before s290 are upper bounds.

Not changed: the journal's format, and how many tracks a bucket holds.

## Tests

- `sticks.rs`:
  - `a_full_bucket_refuses_its_bank_and_the_journal_keeps_saving_the_others`: on a
    journal in RAM, tracks are saved until one lands in a full bucket. That one is
    refused, not a fault. The next tracks in other buckets are saved and read back. A
    flash that fails is a fault.
  - `a_tracks_hot_cues_and_memory_cues_are_read_apart`: another track holds a track's
    Hot Cue key. Its memory cues are still read, and a broken flash is a fault.
- `deck_engine/tests.rs`: `a_bank_the_journal_refused_stays_for_a_reload_and_the_next_bank_goes_on`.
  - The next bank is offered at once, and the refused one is never offered again.
  - A reload gets the refused bank.
  - A newer bank of the track goes to flash in its place.
- Rust checks for the board (fmt, clippy, all 21 test runs).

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

No bucket was full and no read failed, so a refusal itself has not been seen on the board.
