# JC1060: the decoders wait for a gap between USB audio fills

Date: 2026-12-02. Branch: `ogranak/decoder-gap`, from `main` at `54e2cb9`.

## Problem

Master Tempo fills over 3 ms came mostly from work on the other core during the fill. The
screen already waits for a gap between fills ([fill gap](2026-11-22-fill-gap.md)), but the
decoders did not. On s251p (main) 15.1 % of Master Tempo fills went over 3 ms:
- 13.3 % with a decoder alone running during the fill;
- 51.3 % with a decoder and a screen frame together.

## Change

- **A decode turn waits for a gap.** Before each deck's decode turn (the 1 ms poll budget
  and one step, 1.8 ms at most), the decoders' task waits for a gap between fills that the
  turn fits (`main/fill_gap.h`), as the screen does. It waits for at most three fills or
  ticks. A deck whose ring holds less than about 0.37 s (16384 frames) decodes at once
  (`decoder_gap` in `rust-core/src/idf_media_bridge.rs`).
- **The decoders have a semaphore of their own** (`ruzina_uac_decoder_wait_gap` in
  `main/uac_driver.inc`). A fill's end gives it while they wait. Their task's
  notifications already wake the Rust executor, and a wait must not take those.
- The C host test covers the new semaphore: it is given only while the decoders wait.

## Evidence

- **Host:** Rust tests and clippy for `idf-deck-mix`, `idf-deck-engine`, `idf-deck-play`
  and `idf-soak-autoplay idf-slint-ui`; `tools.tests.test_uac_recovery` (the driver
  test).
- **Device:** two profile images by OTA, the same 8-minute run by the owner: two 44.1 kHz
  tracks on the overview, 4 minutes without Master Tempo, then 4 minutes with it on both
  decks.
  - s251p: main `54e2cb9`.
  - s252p: this branch, `e8706cd5`.

  | | s251p | s252p |
  |---|---|---|
  | Master Tempo fills over 3 ms | 15.1 % | 1.7 % |
  | longest Master Tempo fill | 4036 µs | 3727 µs |
  | Master Tempo mean | 2534 µs | 2361 µs |
  | with a decoder alone, over 3 ms | 13.3 % | 0.2 % |
  | with a decoder and a screen frame, over 3 ms | 51.3 % | 3.1 % |
  | plain fills over 3 ms | 0.6 % | 0.0 % |
  | underruns | 0/0 | 0/0 |

  - The rings stayed full (63741 and 63395 of 65536 frames at the end of s252p), so the
    decoders keep up.
  - Each run has one fill of about 30 ms in the plain class. It is the OTA keep after the
    OTA boot, in silence before the tracks were loaded.
  - Tables: `s251p-overlap.txt` and `s252p-overlap.txt` in BoardEvidence.

## Open

What remains over 3 ms overlaps a screen frame (4.1 % of the fills with the screen alone).
