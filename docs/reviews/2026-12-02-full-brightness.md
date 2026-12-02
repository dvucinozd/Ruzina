# Full brightness on the PC's USB power

Date: 2026-12-02. Board: JC1060, image s254f. Change: the Settings page (and the Web
Remote's SETUP) go up to 100 % brightness instead of 50 %.

## Why the cap was there

The board runs from the PC's USB port (COM3), and every USB device's VBUS comes straight
from the same `USB5V_IN` with no current limit
([USB topology](../boards/JC1060_USB_TOPOLOGY.md#vbus-and-power)). A saved brightness the
supply could not hold would come back at every boot, so the Settings page stopped at 50 %
until the supply was checked.

## The check

There is no USB meter, so the supply was checked by load. s254f was main `e10cc54` with
the cap at 100 %, the play image recipe otherwise (`--variant deck-engine --slint-ui
--fill-iram --usb-stick`), sent from the Web Remote and kept in ota_1.

Setup: the board on the PC's USB, the FLX4 and a USB stick on the hub on the HS port,
brightness 100 % (read back from the Web Remote at the end: `"percent":100,"max":100`).
Both decks played from about 80 to 300 s and from 740 to 1007 s, with tracks loaded from
the stick.

| | Result |
|---|---|
| Length | 17 min (1007 s of uptime) |
| Resets | none after the OTA restart (`rst:0xc` once, at the update) |
| Brownout | none |
| USB | no drop; the FLX4's known detach at boot only |
| USB audio | `iso_errors=0`, `submit_errors=0`, `packet_errors=5` (all at boot) |
| Fill | longest 3335 µs |

Log: `D:\BoardEvidence\JC1060-20261030-COM3\s254f-load\run-1.log`.

## Not explained

At 752 s deck 1 counted 174 underruns, right when a track was loaded onto it while it
played (`buffered=256` on that deck at that report). The other deck had none, nothing else
in the log moved, and the moment matches the load, not the supply. It is left for the
load path.

## What is not covered

- The time the brightness went to 100 % is not logged; it was raised at the start, so
  the test assumes the whole run was at full brightness.
- The power on CN2 (the final layout) is not tested yet; repeat this test then.
- An image without this change brings a saved brightness above 50 % back to 50 % at boot
  (`deck_settings::sanitized`); with it a saved 100 % stays.
