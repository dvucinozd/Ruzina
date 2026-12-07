# Covers off the load's turn, import slices, and three deck fixes

Dated 2026-12-06 and 2026-12-07. Board: the owner's JC1060, the FLX4 and two sticks on a
powered hub on the HS port. Image **s277** (app `2207c691…`, version `s277`, built from
`14cd86b`), sent from the Web Remote and kept in ota_1. Logs in
`D:\BoardEvidence\JC1060-20261030-COM3` (`s277-ota-1`, `s277-covers`).

PR #218 carries the three follow-ups left open by the
[two sticks](2026-12-06-two-sticks.md#still-open) work, and three deck fixes the owner
asked for on 2026-12-06.

## The changes

| Change | What it does |
| --- | --- |
| Cover off the load's turn | A load publishes its view without a cover. In a later turn the client task reads the cover file (the medium and the small copy whose headers pass `artwork::thumbnail_source`). A new cover task (core 1, priority 1, below every other task there) decodes the first copy that decodes and publishes it with the track's serial; the screen shows a cover only for the track it shows |
| Import slices | A catalog import poll gives the turn back to the decks once it has read for 4 ms (`Sliced`, around the stick's read-ahead device); the decks' own reads never wait |
| Both sticks counted | Settings shows a line per stick ("USB 1: 25 tracks"); the soak DJ loads deck 2 from USB 2 while that stick's catalog is in; only builds without Slint send titles to the C load screen |
| Tap on the overview | A tap on the lower, whole-track waveform of a deck card seeks there, through the seek the Web Remote uses (`seek_to`) |
| Shift and the jog | The FLX4's jog under Shift (CC 0x29, `jog_search`) moves the track 40 ms a tick, playing or paused, within the track's decoded length |
| CUE after the end | When a track ran out, CUE returns to the cue point (the start unless one was set). Before, CUE there set a new cue on the nearest beat: one beat back from the end |

## On the board

The owner tried the screen and the controller on s277 on 2026-12-07: covers show after
loads from both sticks, a tap on the overview jumps there, Shift and the jog search fast
both ways, and CUE after a track ran out goes back to the start. "Sve radi."

At boot (`s277-ota-1`), against s275 (#217):

| Measure | s275 | s277 |
| --- | --- | --- |
| Decoders' longest stop after the import (`producer_stats max_gap_us`) | 131 ms | **60 ms**; 74 ms by the end of the capture |
| USB 2 catalog import, longest poll (event 62) | 95 ms | **46 ms** |
| USB 1 catalog import, longest poll (event 62) | 27 ms | 22 ms |

The import poll is still longer than its 4 ms slice: the slice ends only at a read, and
the rest of the poll is the catalog's own parsing between reads.

Three loads while the other deck played (`s277-covers`):

| Load | Preflight (event 65) | Cover file read (event 66) | Cover decode, cover task (event 68) |
| --- | --- | --- | --- |
| 1 | 62 ms | 82 ms | 410 ms |
| 2 | 64 ms | 79 ms | 396 ms |
| 3 | 53 ms | 88 ms | 406 ms |

- The decode's 400 ms is wall time on a priority 1 task that every other task on core 1
  interrupts; it no longer stops the decoders. The cover shows about half a second after
  the waveform.
- The cover file read (80 to 90 ms) still runs in one client task turn, apart from the
  load's preflight. That turn is now the longest piece of a load.
- The decoders' longest stop over the whole session stayed at 141 ms (since the boot,
  before the capture started), 0/0 underruns.

## Still open

- The cover file read, 80 to 90 ms in one turn: it could read in slices like the import.
- The catalog's parsing between reads (USB 2's longest import poll 46 ms).
- A stick seated badly can attach at full speed and stop the hub's events until a warm
  restart (seen on s265).
