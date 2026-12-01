# JC1060: a new OTA image is kept only while no deck plays

Date: 2026-12-02. Branch: `ogranak/ota-keep-stall`, from `main` at `054fbad`.

## Problem

Keeping a new image (`esp_ota_mark_app_valid_cancel_rollback`) erases a flash sector for
the OTA record. On some boots that stalled the audio fill for about 30 ms (s213, s245p).
The keep came 30 s after boot, when a deck may already be playing.

## Change

After its 30 s with the server listening, the Wi-Fi task keeps the image at the first
second no deck plays. It logs `ota keep waits: a deck plays` once while it waits, and it
still rolls back at once when the server fails (`main/wifi_remote.c`). Whether a deck
plays comes from `ruzina_web_deck_playing` (`rust-core/src/web_remote.rs`).

An image switched off before such a moment boots pending again, and the bootloader goes
back to the previous one (`main/ota_slot.c`).

## Evidence

- **Host:** tests, fmt and clippy for `idf-web-remote`, `idf-deck-engine` and
  `idf-soak-autoplay idf-slint-ui`.
- **Device:** s247 (play image of this branch), by OTA into ota_0. It booted pending and
  was kept 32 s after boot (`ota keep slot=ota_0 result=ESP_OK`). No deck was playing, so
  it did not wait. The longest fill after the keep was 2019 µs; during the upload it was
  41 to 57 ms, the known stall while an update is written.
- **When the stall shows:** it appeared after the keep on s245p (30 ms) but not on s244,
  s246p or s247 (2.0 to 2.2 ms). The wait keeps it off a playing deck either way.

## Not tried on the board

The wait itself: no deck was playing within the first 30 s.

## Capturing

`s06-usb-host-monitor.py --mode passive` stops at the first `usb_attach` unless it is given
`--attaches`; long runs need, for example, `--attaches 99`.
