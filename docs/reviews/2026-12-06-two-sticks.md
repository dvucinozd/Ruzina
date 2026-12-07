# Two music sticks, USB 1 and USB 2

Dated 2026-12-05 and 2026-12-06. Board: the owner's JC1060, the FLX4 and two sticks on a
powered hub on the HS port (it puts no 5 V back on its USB-C, measured 2026-12-05), the PC
on the FS port. Every image was sent from the Web Remote. Logs in
`D:\BoardEvidence\JC1060-20261030-COM3` (`s263-check` to `s272-check`, `s272-sticks`,
`s272-two-sticks-run`).

The deck reads two sticks at once, as a CDJ reads USB 1 and USB 2. Each deck plays from
its own track's stick; a stick pulled out stops only the decks playing from it, and is
read again without a restart when it comes back. The screen's Library and the Web Remote
show one stick at a time and load from the one shown.

## The steps

Six pull requests, one image each, each checked on the board before its merge.

| PR | What changed | Image, app | On the board |
|---|---|---|---|
| #206 | Two slots in `main/usb_msc.inc`: each stick its own device, transfers and semaphores; the first plugged in is USB 1; a stick is never taken as the controller. A USB 3 stick behind the hub needs 100 ms after its port reset (`CONFIG_USB_HOST_EXT_PORT_RESET_RECOVERY_DELAY_MS`): at the default 30 ms it failed to enumerate | s263 (`c7329031…`), s264d with the 100 ms | Each stick pulled and put back came back to its own slot, the other untouched; 0/0 underruns |
| #207 | A transport per stick: an owner task and a read queue for each slot | s265 (`a4020492…`) | USB 2 pulled and put back while deck 1 played from USB 1: 0/0. A stick pulled during a read still restarted the app when it came back |
| #208 | A stick pulled during a read no longer restarts the app when it comes back: only a transfer left in flight does | s266 (`3939d04d…`) | USB 1 pulled while playing and put back, no restart |
| #209 | USB 2's mount and Rekordbox catalog, read while the decks play | s267 (`b38e884a…`) | 189 tracks in 0.66 s at boot; USB 2 put back while deck 1 played: read again in 0.70 s, 0/0 |
| #210 | The engine: a media session per stick, a load names its stick, a stick gone stops only its decks | s268 (`016b1039…`) | Both sticks at boot; USB 1 pulled stopped deck 1 only; 0/0 |
| #211 | The client task (`idf_media_bridge/sticks.rs`): one task for both sticks and both decks; each deck reads its own track's stick; a track's cues and view are read at its load | s269 (`1b46d554…`), s270 (`a4d77ab2…`) with load timing | Deck 1 on USB 1, deck 2 on USB 2: each stick pulled stopped only its own deck; a load takes 48 to 132 ms of preflight and about 210 ms for the cover; 0/0 |
| #212 | The screen's Library: USB 1 / USB 2 under PLAYLIST, each stick's tracks and playlists, its own level and selection; LOAD loads from the stick shown | s271 (`1d86d614…`) | The owner switched sticks, loaded from each, the selection kept; USB 2 pulled showed MEDIA REMOVED while deck 1 played on; 0/0 |
| #213 | The Web Remote: `/api/library?source=2`, `library_revisions` for both sticks in the status, a load names its stick (`source=2` with that stick's revision), each deck reports its stick; a USB 1 / USB 2 switch on the page | s272 (`769eeafa…`) | The owner listed and loaded from each stick on the page; USB 2 pulled stopped only its deck; 0/0 |

s272 is main `0ad0fb6`.

## The board run

On s272, after #213's merge, the owner ran both sticks from the screen and the page
(`s272-sticks`, `s272-two-sticks-run`, about 35 minutes in all, with the FLX4):

| What | Result |
|---|---|
| USB 2 put back while deck 1 played from USB 1 | Read again (25 tracks), the catalog's longest poll 13.1 ms; deck 1 played on |
| Deck 2 loaded from USB 2 while deck 1 played | Preflight 142 ms and 56 ms, cover about 220 ms |
| USB 1 pulled while both played | Deck 1 stopped, deck 2 played on from USB 2; USB 1's listing went, USB 2's stayed |
| USB 1 put back while deck 2 played | Read again (189 tracks), the catalog's longest poll 42 ms |
| Loads from USB 1 onto deck 1 while deck 2 played | Three loads: preflight 51 to 71 ms, cover about 215 ms; one LOAD refused while a load was still pending or locked (`refused_loads=1`), as designed |
| USB 2 pulled while both played (`s272-sticks`) | Deck 2 stopped, deck 1 played on |
| Underruns | 0/0 for the whole run |
| Restarts | None (s272 up 51 minutes at the end) |

The longest stop of the decoders, 690 ms (`producer_stats max_gap_us`), is the stall at
boot, before any load (measured on s270); the loads stayed under it. It was the Hot Cue
journal's spare look, all 256 sectors in one turn; since #217 it looks at 4 a turn, and
the longest stop after a boot is 131 ms (s275, see the
[erase-ahead follow-up](2026-11-13-hot-cue-erase-ahead.md#follow-up-a-few-sectors-a-turn-2026-12-06)).

## Still open

- The cover read in the load's own turn (about 210 ms of each load): since #218 the
  decode runs on its own task and the file read in a later turn
  ([load turns](2026-12-07-load-turns.md)). (The 690 ms stall at boot is fixed in #217.)
- A stick seated badly can attach at full speed; esp-usb then disables that hub port and
  the hub reports no further events until a warm restart (seen on s265).
- The C display, the soak DJ and the Settings page's track count: both sticks since #218.
- The final layout (power on CN2, the FLX4 alone on the FS port) is still to come; see
  the [status page](../DEVELOPMENT_STATUS.md#still-to-come).
