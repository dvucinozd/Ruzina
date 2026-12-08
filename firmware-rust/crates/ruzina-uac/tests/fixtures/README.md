# Captured configuration descriptors

Whole configuration descriptors (`wTotalLength` bytes) that the donor project
captured from real controllers. Each `.bin` holds the bytes of the donor's C
fixture array, unchanged.

| File | Controller | Speed | Donor source (`D:\Documents\DDJ-FFL4`, commit `a19e6841`) |
|---|---|---|---|
| `hercules_inpulse_500_fs.bin` | Hercules DJControl Inpulse 500, `06F8:B12B` | full speed | `tests/controller_usb_audio/fixtures/hercules_inpulse_500_fs_config.h`, captured 2026-10-10 on the M3 bench |
| `s2_mk3_hs.bin` | NI Traktor Kontrol S2 MK3, `17CC:1710`, bcdDevice 0037, MIDI mode | high speed | `tests/controller_usb_audio/fixtures/s2_mk3_hs_config.h`, captured 2026-10-08 on the M3 bench |
| `ddj_sb3_fs.bin` | Pioneer DDJ-SB3, `2B73:0019` | full speed | `tests/controller_usb_audio/fixtures/ddj_sb3_fs_config.h` at commit `0e60c64c` (added in `d6c10d1e`), captured on the donor's JC4880 USB1 |

What they contain:

- **Inpulse 500**: UAC1. Interface 1 alternate 1 has four channels of 24-bit PCM
  packed in 3 bytes, 44.1 kHz only. Its OUT endpoint `0x01` is asynchronous, with
  a 540-byte max packet. Explicit 3-byte feedback comes on IN `0x81`, with a
  refresh exponent of 5. It has no sampling-frequency control. MIDI is on
  interface 3.
- **S2 MK3**: UAC2. Clock source `0x11` is internal and programmable.
  Interface 1 alternate 1 has four channels of 24-bit audio in 4-byte subslots.
  Its OUT endpoint `0x01` is asynchronous, with a 112-byte max packet sent every
  microframe. Feedback is 4 bytes on IN `0x81`, every 1 ms. MIDI is on
  interface 6. The last eight bytes inside `wTotalLength` are zero.
- **DDJ-SB3**: UAC1. Interface 1 alternate 1 has four channels that the descriptor
  calls 24-bit PCM packed in 3 bytes, at 44.1 or 48 kHz. Its OUT endpoint `0x01` is
  synchronous, with a 576-byte max packet and a sampling-frequency control. The device
  plays them as 16-bit little-endian samples: the donor heard it on the hardware, and
  its profile says so (`audio.wire_format` `s16le`). After the HID interface the
  descriptor repeats the audio-control prefix and ends with one lone `0x09` byte inside
  `wTotalLength`.
