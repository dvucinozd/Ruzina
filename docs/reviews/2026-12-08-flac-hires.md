# 88.2 and 96 kHz FLAC through the half-band filter (2026-12-08)

Branch `ogranak/flac-hires`, from main `3d7f0d4`; merged as #231 (main `2993aac`), on the
board as s288.

## Why

Rekordbox exports FLAC at 96 kHz, and the stick can carry it. Since #227, 88.2 and
96 kHz WAV and AIFF are halved through the donor's half-band filter. FLAC at those rates
still reached the deck at its own rate, and only the resampler brought it down. The
resampler is not built to stop what lies above 24 kHz, which is why #227 halves WAV and
AIFF first. This was the follow-up named in
[WAV and AIFF](2026-12-08-wav24-aiff.md).

## The change

- **`decode.rs`.** A FLAC source from 64 to 128 kHz is halved by the same filter
  (`HalfBand`, 63 taps) as soon as its stream information is read. 176.4 and 192 kHz FLAC
  play as before, through the resampler alone; Rekordbox exports neither.
  - The descriptor gives the halved rate (44.1 or 48 kHz) and the halved length. Every
    position the deck sees counts halved frames.
  - A seek asks the FLAC decoder for file frame `2n` for halved frame `n`. The filter
    starts a new pair there and keeps its history, as the WAV decoder does on a wrap.
  - The filter lives in `DecoderStorage` (about 530 bytes), not in `SourceDecoder`, which
    stays under its 4096-byte budget. It is reset with the FLAC decoder.
  - A loop short enough to be cached is cached only once 32 frames into it. Before
    that, the filter still carries the audio from before the jump to the loop; cached,
    that fragment would repeat on every pass. This is the rule the WAV decoder follows
    since Codex's P2 finding on #227.
  - The FLAC decoder's buffer keeps the file's frames, and each one goes through the
    filter only as it is played or skipped past. At a loop's end the filter has taken
    exactly the loop's tail, and the wrap carries on from it. The first version filtered
    the whole buffer at once, so the wrap carried on from the audio after the loop's
    end; Codex's P2 finding on #231.
- **`wav.rs`.** `HalfBand::next` gives one halved frame from the file's frames;
  `realign` starts a new pair after a seek.

## Tests

- A new fixture, `hires.flac`: 96 kHz, 16-bit, 50 ms, 1 kHz on the left and 30 kHz on the
  right, both stopping at 31 ms. `generate.py` makes it in `hires()`, so the older
  fixtures keep their bytes.
- `codec_streams.rs`:
  - `deep_flac_96khz_is_halved_to_48khz_and_matches_its_source`: the 96 kHz `deep.flac`
    (the 48 kHz chirp upsampled by FFmpeg) comes back as 12,000 frames at 48 kHz. Fifteen
    frames late, it matches the 48 kHz source exactly.
  - `hires_flac_keeps_1khz_and_filters_30khz_before_halving`: 1 kHz peaks at 16,000 and
    30 kHz at 1, before the tones stop.
  - `halved_flac_seeks_land_on_even_file_frames_and_settle_onto_a_straight_decode`: from
    the 31st frame after a seek, the output equals a straight decode. It fails at 29.
  - `halved_short_flac_loop_is_cached_once_the_filter_has_settled`: a 1 ms loop reached
    by a jump back. The first pass differs from the file where the jump is heard, and
    every later frame matches it. It fails without the 32-frame rule, and with the
    first version's whole-buffer filter.
  - `halved_flac_loop_wraps_onto_its_own_tail_not_the_audio_after_it`: a 20–31 ms loop,
    too long to cache, ends where the file falls silent. After each wrap every frame
    matches the file. It fails with the whole-buffer filter.
  - The 96 kHz FLAC streams still pass the single-byte read test and the end-seek test.
- `deck_play`: `a_96_khz_flac_track_is_halved_to_48_khz`.
- Rust checks for the board, and the `firmware-rust` workspace's fmt, clippy and tests.

## On the board

The test track is the 96 kHz WAV from #227 converted to FLAC with FFmpeg (24-bit, 40 s;
it decodes to the same samples as the WAV): a 20 s log sweep from 40 Hz to 18 kHz, then
A4 on the left and E5 on the right, then 10 s of a 30 kHz tone alone. Halved through the
filter that part must be silent; without the filter it would fold to 18 kHz.

s288 (app `01026b89…`, version `s288`) is all of main `2993aac`: this change with split
mono and the DDJ-SB3 profile. It was sent from the Web Remote into ota_1 and kept
(`ota keep slot=ota_1 result=ESP_OK`). The owner exported the track from Rekordbox and
played it on both decks: "sve radi".

The log (`s288-flac-hires/run-1.log`), from s288's boot on:

- sources came in at 48 kHz on both decks;
- 0/0 underruns;
- the longest fill was 2775 µs;
- no load was refused.
