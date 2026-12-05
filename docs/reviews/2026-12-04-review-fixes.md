# Fixes from the outside review of main `52b23ad`, and a load while a deck plays

Dated 2026-12-04 and 2026-12-05. Board: the owner's JC1060, every image sent from the
Web Remote. Logs in `D:\BoardEvidence\JC1060-20261030-COM3` (`s258-check` to
`s262-check`, `s262-loadplay`, `s262-rtc-battery`).

An outside review of main `52b23ad` (2026-12-04) listed ten findings. All ten held in the
code. They were fixed in five pull requests, one image each, and each image was checked on
the board before its merge.

## The fixes

| PR | Findings | What changed | Image, slot | On the board |
|---|---|---|---|---|
| #200 | 1 | A Hot Cue bank stays queued until the flash holds it: a failed save is retried and reported (`HOT_CUE_STORE_UP`), and SETUP shows a Hot Cues line | s258 (`01553124…`), ota_1 | A cue set while playing, stopped and reloaded: one save (`event=17`, 19.5 ms), no failure (`event=18`); about 10 minutes on two decks, 0/0 underruns, fill max 3577 µs |
| #201 | 6, 7 | The Web Remote's catalog ends with the stick's media session, so a pulled stick leaves no list to load from; a waveform is keyed by boot, load generation and track | s259 (`551db677…`), ota_0 | Stick out: the page's library revision goes to none; stick back: a new revision, a track loads; 0/0 underruns |
| #202 | 2–5 | An update holds the decks' transport (one atomic LIVE/HELD), so nothing starts a deck while it runs; each upload has its connection's token, so a second one is refused (503) and cannot end the first; the keep is tried again up to ten times; the restart waits for the install's own answer (3 s at most) | s260 (`41677079…`), ota_1 | A normal install, kept once; an interrupted upload aborts the slot with no restart; a second upload at once: 503; PLAY after it plays, 0/0 underruns |
| #203 | 8, 9 | A held CUE or Hot Cue pad keeps a slot in the touch queue for its release; a failed settings save no longer stops the network password's save | s261 (`8c85ebd0…`), ota_0 | The owner held and released CUE on the screen, the Hot Cue pads (Shift too) and the web CUE: all as before; 0/0 underruns |
| #204 | 10 | The exFAT cursor marks a cluster at each power-of-two step (Brent), so a cluster chain that loops ends in an error instead of repeating data | s262 (`01e1e68e…`), ota_1 | Stick read and listed (25 tracks), a track loaded and played on each deck; 2560 reads, about 1.2 ms each; 0/0 underruns |

s262 is main `1ac216f`.

## A load while the other deck plays

On s262, with no one at the board, the deck was driven from the PC through the Web
Remote's `/api/control` (`action=load` and `action=play_pause`). Deck 1 played a long
44.1 kHz FLAC from the stick. Fourteen tracks were loaded onto deck 2, one every 25 s:
11 MP3 at 44.1 kHz, 2 MP3 at 48 kHz and 1 WAV. LOAD LOCK was on.

| What | Result |
|---|---|
| Loads | 14 of 14, none refused or failed |
| Underruns | 0/0 for the whole run |
| Longest stop of the decoders while a load runs (`producer_stats max_gap_us`) | 326 ms; the owner's loads before it had reached 277 ms |
| Deck 1's reserve | its ring holds 65 536 frames, 1.49 s; the lowest of the 6-second snapshots was 49 877 frames, 1.13 s |
| Priming the newly loaded deck (`prime_max_us`) | 66.5 ms at most |
| Longest USB audio fill | 3.42 ms |
| Web requests | 86, the longest 30.7 ms, none dropped |

A load stops the playing deck's decoder for at most about a third of a second, and uses
about a fifth of its reserve, so more than a second is left. The gap counter is a running
maximum and the reserve is read every 6 s, so the true lowest reserve is about
1.49 − 0.33 ≈ 1.16 s. The play image does not time the analysis and the cover apart:
both are inside the 326 ms.

## The RTC's backup battery

On 2026-12-05 the owner fitted a CR1220. After a start without it the clock was unset;
it was set from the PC (`POST /api/clock`, as the page does: `rtc set … ESP_OK`). After
about five minutes switched off, the boot gave `rtc found=1 vlf=0 vdet=0 valid=1`, with
the time within a second of the PC's, and no page had set it.
