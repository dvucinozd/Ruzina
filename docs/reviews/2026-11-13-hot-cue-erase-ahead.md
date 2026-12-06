# JC1060: Hot Cue saves without long erases

Date: 2026-11-13. Branch: `ogranak/hotcue-erase-ahead`, from `main` at `dde8013`.

## Problem

Two open items had one cause:
- Some captures showed one USB audio fill of about 21 ms: s80 had 22.2 ms, and s87
  had 21.6 ms.
- Most captures lost 1 to 5 USB packets in 15 minutes.

Every rise in `packet_errors` on s80, s85, s86 and s87 came right after a Hot Cue journal
save. The long fills came right after saves that took 45 to 50 ms.

- **Why a save stalls the fill:** IDF disables the cache while it programs or erases
  flash. The USB task's fill then waits, because its data lives in PSRAM.
- **The long saves:** these are the ones that erase a 4 KiB sector, which takes tens of
  milliseconds. The ISO queue to the FLX4 holds about 24 ms, so a longer stall loses
  packets.
- **What is heard:** saves already wait until no deck plays, so nothing was heard; the
  lost packets were silence.

## Change

- **`ruzina-hot-cues` journal:**
  - Before erasing a sector, it reads the sector, 256 bytes at a time, and skips the
    erase when the sector already reads erased.
  - A new `erase_spare()` erases, ahead of time, one sector that a later write would
    otherwise have to erase: a bucket's non-active side that still holds data. That data
    is an older generation, or an uncommitted one. A bucket whose two sides are
    inconsistent is left for the writes to report.
- **Board:**
  - The USB audio fill counts its calls.
  - While that count stands still for 200 ms (no controller yet, or it is unplugged), the
    load task erases one spare per turn until none is left. Each such erase is logged as
    event 19.
  - After each save it looks again, because a rotation leaves a new spare.
- **Flash chip:** IDF's flash auto-suspend would avoid the stall entirely. The board's
  Boya flash is not among the chips IDF supports for it, so it stays off.

## Evidence

- **Host:** a new journal test.
  - A fresh bucket's first record, and the first rotation into the blank other side,
    need no erase.
  - `erase_spare` clears the stale side once, and then reports none.
  - The next rotation needs no erase.
  - Without `erase_spare`, a rotation onto a used side still erases it.
  - All 23 journal tests pass. The legacy CI matrix, the Slint checks and target clippy
    pass.
- **Device:** s88 (app `4b43bca9…`), 15 minutes with the soak DJ.
  - At boot, USB audio started before the load task could erase ahead, so nothing was
    erased then.
  - With the FLX4 unplugged for about 30 seconds, 8 stale spares were erased, each in
    24 to 130 ms; then none was left.
  - **18 saves, all 5 to 24 ms**, against up to 50 ms before. There were no erases in the
    run.
  - **Longest fill 5.9 ms**: no 21 ms fill.
  - **One lost USB packet** (against 5 on s87). It followed an 8.9 ms save without an
    erase. A save's many short flash operations can still cost a packet now and then,
    while no deck plays.
  - Underruns 0/0, the USB task's free stack 2832 bytes, no panics.

## Follow-up: erase at boot (2026-11-14)

s91 showed a 22 ms fill after a 49 ms save that erased again. Saves had refilled stale
spares since the FLX4 was last unplugged.

- **Change:** before the screen and USB audio start, `app_main` calls
  `ruzina_legacy_hotcues_erase_spares()`. It runs `erase_spare()` until no stale spare is
  left, and logs `hotcue_spares erased=N us=T`. Erasing while the FLX4 is unplugged stays.
- **s93** (app `19f9bc16…`):
  - At boot, 5 spares were erased in 655 ms.
  - Over 15 minutes there were 14 saves of 4 to 23 ms, none with an erase.
  - Longest fill 6.1 ms.
  - **`packet_errors=0`**, the first save-bearing capture with no lost packet.
  - Underruns 0/0, 2832 bytes of free stack.

## Follow-up: a few sectors a turn (2026-12-06)

The decoders stopped once after each boot, for 590 to 690 ms (`producer_stats
max_gap_us`, s270 to s274), before any load.

- **Cause:** with no USB audio yet, the load task called `erase_spare()`. With no stale
  spare left (the boot pass had erased them), one call looked over all 256 sectors: two
  headers and a 4 KB blank check each, most of the partition's megabyte. The boot pass
  logs the same look as `hotcue_spares erased=0 us=268608`. It reported nothing, as it
  erased nothing.
- **Change:**
  - `erase_spare_within(sectors)` looks at no more than that many sectors and goes on
    where the last call stopped.
  - It reports `Clean` once every sector has been looked at since the last write or
    erase. A write starts the count again, since a rotation leaves a new spare.
  - `erase_spare()` keeps its meaning (the boot pass uses it).
  - The load task looks at 4 sectors a turn, about 4 ms.
- **Host:** a new journal test.
  - Each call reads at most four sectors' headers and blank checks.
  - The look finds a spare where the count says, and goes on from there.
  - A rotation behind the look is still found.
  - `Clean` comes after exactly 64 calls.
  - Without the reset on a write, the test reports `Clean` and misses the new spare.
- **s275** (app `3357e0a8…`), sent from the Web Remote with the FLX4 and both sticks in:
  - The boot pass took 268 ms as before (`hotcue_spares erased=0 us=268497`), before
    the load task starts.
  - The decoders' longest stop after the boot: **131 ms**, against 590 ms on s274. What
    is left is mostly USB 2's catalog import, whose longest poll was 95 ms.
  - Both catalogs were read (25 and 189 tracks), `ota keep` ESP_OK, 0/0 underruns.

## Open

- A run longer than one journal rotation per bucket (24 saves into the same bucket)
  erases during play again, until the next boot.
- The Hot Cues could later move to the USB stick, where writing stalls nothing.
