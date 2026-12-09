# AIFF padding, AIFF chunk order and the whole EXTENSIBLE GUID (2026-12-09)

Branch `ogranak/pcm-formats`, from main `e5bec99`.

## Why

The outside review of main `2993aac` (2026-12-08), findings 5 to 7, on
[WAV and AIFF](2026-12-08-wav24-aiff.md). All three were checked against the code and
hold. Rekordbox and the usual tools write none of these cases, so none has been heard on
the board.

- **5. AIFF padding was played.** The sound's length was the `SSND` chunk minus its
  offset. `SSND` may be padded to a block size past the last frame, and `COMM`'s
  `numSampleFrames` was not read, so the padding reached the deck as sound.
- **6. `SSND` before `COMM` failed to load.** AIFF lets local chunks come in any order.
  The opener wanted the format at the first sound chunk and refused the track (stage 3).
- **7. EXTENSIBLE checked 2 bytes of the GUID.** A WAVE_FORMAT_EXTENSIBLE `fmt ` chunk
  names its sample format with a 16-byte GUID. The parser read 26 bytes and checked only
  the first two (the format tag). A GUID that starts like PCM's and is not, such as
  Ambisonic B-format's, passed as PCM. Most such files are multichannel and the channel
  check refuses them anyway.

## The change

- **`ruzina-audio-runtime/src/wav.rs`.**
  - `WAVE_FORMAT_BYTES` is the whole extensible chunk, 40 bytes. `parse_pcm16_format`
    wants all of it, a `cbSize` of 22 or more, and the GUID's last 14 bytes equal to
    those of PCM and IEEE float (`SUBFORMAT_GUID_TAIL`). Another GUID is
    `UnsupportedAudioFormat(0xfffe)`.
  - `parse_aiff_frames` reads `numSampleFrames` from `COMM`.
- **`legacy-jc1060/rust-core/src/deck_play.rs`.** The opener still reads one chunk a
  turn.
  - A sound chunk that comes before the format is remembered (its offset and length),
    and the walk goes on. The source opens when the format comes.
  - An AIFF source is bounded by the frames `COMM` declares (`PcmFormat::source`). A
    shorter `SSND` plays the frames it has.
  - At 88.2 or 96 kHz an odd last frame is left out, as before: the half-band filter
    takes frames in pairs.

Not changed: the native firmware's opener (`firmware-rust/apps/m1-firmware`) reads only
the plain 16-byte `fmt `, so it refuses EXTENSIBLE as before, and it has no AIFF.

## Tests

- `wav.rs`:
  - `reads_the_sub_format_of_wave_format_extensible` now covers PCM and float, three
    lengths too short for the GUID, and a `cbSize` that is too small.
  - `extensible_requires_the_whole_pcm_or_float_guid` covers the reviewer's GUID with
    PCM's first bytes, and Ambisonic B-format's PCM GUID.
  - The AIFF test reads `numSampleFrames`.
- `deck_play/tests.rs`, through the producer, with a new AIFF builder (`aiff_with`):
  - `aiff_padding_after_the_declared_frames_never_reaches_the_ring` (from the review):
    the sound starts and ends on 512-byte blocks;
  - `an_aiff_with_its_sound_before_its_common_chunk_loads` (from the review), also with
    an offset and padding;
  - `a_short_aiff_sound_chunk_plays_the_frames_it_has`;
  - `an_odd_96_khz_aiff_halves_to_its_whole_pairs_and_leaves_the_padding`.
- Run against main's opener, the padding test, the chunk-order test and the 96 kHz test
  fail; the short-chunk test passes, as it guards what already worked.
- Rust checks for the board, and the `firmware-rust` workspace's fmt, clippy and tests.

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

The test tracks have none of the three cases; those stay host-tested.
