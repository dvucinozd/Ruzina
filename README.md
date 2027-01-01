<p align="center">
  <img alt="Ruzina" src="firmware-rust/assets/branding/ruzina-wordmark.png" width="450">
</p>

# Ruzina

[![Website](https://img.shields.io/badge/website-ruzina.top-E64C0C)](https://ruzina.top/)
[![User manual](https://img.shields.io/badge/manual-docs.ruzina.top-E64C0C)](https://docs.ruzina.top/)
[![Release](https://img.shields.io/github/v/release/dvucinozd/Ruzina?include_prereleases&label=release&color=E64C0C)](https://github.com/dvucinozd/Ruzina/releases)
[![Licence](https://img.shields.io/badge/licence-GPL--3.0-blue)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-ESP32--P4-E7352C?logo=espressif&logoColor=white)](https://www.espressif.com/en/products/socs/esp32-p4)
[![ESP-IDF](https://img.shields.io/badge/ESP--IDF-6.1.1-B7410E)](firmware-idf/legacy-jc1060/README.md)
[![Rust](https://img.shields.io/badge/Rust-1.95.0-B7410E?logo=rust&logoColor=white)](firmware-rust/README.md)
[![Legacy JC1060](https://github.com/dvucinozd/Ruzina/actions/workflows/legacy-idf.yml/badge.svg)](https://github.com/dvucinozd/Ruzina/actions/workflows/legacy-idf.yml)
[![Rust host](https://github.com/dvucinozd/Ruzina/actions/workflows/rust-host.yml/badge.svg)](https://github.com/dvucinozd/Ruzina/actions/workflows/rust-host.yml)

![The Ruzina deck: the JC1060 touchscreen in its angled case with orange side panels, showing the Overview with both decks' waveforms](docs/manual/ruzina-deck-render.webp)

**A standalone two-deck DJ player on one ESP32-P4, with its core in Rust.**

Ruzina plays a Rekordbox USB export without a laptop. The P4 hosts the music sticks and
the DJ controller. It also draws the touchscreen, runs both decks and the mixer, and sends
MAIN and the headphone cue to the controller, or MAIN to an external DAC.

It runs on the Guition **JC1060P470C_I_W_Y**, a 7-inch 1024×600 touchscreen board, with
the **Pioneer DDJ-FLX4**. ESP-IDF 6.1.1 hosts the shared `no_std` Rust core
([`firmware-idf/legacy-jc1060`](firmware-idf/legacy-jc1060)).

**[Website](https://ruzina.top/)** (try two decks in the browser) ·
**[User manual](https://docs.ruzina.top/)** ·
**[Download the firmware](https://github.com/dvucinozd/Ruzina/releases)** (beta) ·
**[Development status](docs/DEVELOPMENT_STATUS.md)**

## What it does

- No PC is needed during a performance.
- MP3, FLAC, WAV and AIFF/AIFC play, up to 96 kHz.
- Each deck has 3-band waveforms, tempo, SYNC, Master Tempo, Hot Cues A–H, memory
  cues, loops, Beat Jump, Quantize, scratch and Censor.
- Beat FX and Pad FX.
- Soft takeover: a fader moved on the Web Remote does not jump when you touch the same
  fader on the controller.
- Two exFAT sticks, USB 1 and USB 2. Each deck plays from its own track's stick, and a
  stick can be pulled out and put back while the other plays.
- The deck's own Wi-Fi and Web Remote, upright or sideways on a phone.
- Signed firmware updates over Wi-Fi into two app slots, with rollback.

## Get the firmware

The [releases page](https://github.com/dvucinozd/Ruzina/releases) has the signed beta
firmware. It is only for the **JC1060P470C_I_W_Y with ESP32-P4 silicon revision 1.3 (103)**,
wired as [below](#connect-the-system).

- **The deck already runs Ruzina:** install the `.ddjota` file from the Web Remote
  ([updates](#web-remote-and-updates)).
- **A board with its factory firmware:** [install it from the browser](https://ruzina.top/install.html)
  (Chrome or Edge), or use the zip with esptool. Neither has been tried on a factory board yet. Back up the whole flash first and read
  the [recovery guide](docs/boards/JC1060_LEGACY_RECOVERY.md). With 0.1.0-beta.3 or older,
  also bring the board's [Wi-Fi chip](docs/boards/JC1060_C6_WIFI_FIRMWARE.md) up to date;
  later releases do it themselves.

## Supported DJ controllers

Profiles are chosen by the controller's VID:PID. The FLX4 is the controller in use; the S2
MK3 and the Inpulse 500 have played on this board too.

| DJ controller | Status | Audio | Record |
| --- | --- | --- | --- |
| Pioneer DDJ-FLX4 | Reference controller; the one that plays on this board | USB MIDI and LEDs; UAC1, MAIN on 1/2 and headphones on 3/4 | [FLX4 profile](firmware-rust/crates/ruzina-controller-profile/fixtures/pioneer_ddj_flx4.json) |
| Pioneer DDJ-400 | Profile; untested on this board | Not checked on this board | [profiles](docs/reviews/2026-11-21-controller-profiles.md) |
| Numark DJ2GO2 Touch | Profile; untested on this board | Not checked on this board | [profiles](docs/reviews/2026-11-21-controller-profiles.md) |
| Pioneer DDJ-SB3 | Profile; untested on this board | 16-bit audio; its VINYL button flips the jog | [DDJ-SB3](docs/reviews/2026-12-08-ddj-sb3.md) |
| Hercules DJControl Inpulse 500 | Plays on this board (2027-01-01) | UAC1 at 44.1 kHz with explicit feedback, its own headphone mix; on the FS port | [S2 and Inpulse audio](docs/reviews/2026-11-26-s2-inpulse-audio.md) |
| Native Instruments Traktor Kontrol S2 MK3 | Plays on this board (2026-12-19, 2027-01-01) | UAC2 at high speed, in MIDI mode, on the HS port | [S2 and Inpulse audio](docs/reviews/2026-11-26-s2-inpulse-audio.md) |

## Supported boards

| Target | Path | Display | Evidence |
| --- | --- | --- | --- |
| JC1060P470C_I_W_Y, ESP32-P4 v1.3 (rev103) | ESP-IDF 6.1.1 with the Rust core, `firmware-idf/legacy-jc1060` | 7 inch, 1024×600, JD9165 / GT911 | Runs on the owner's unit; each image on the [status page](docs/DEVELOPMENT_STATUS.md#the-boards-images) |
| JC1060P470C_I_W_Y, ESP32-P4 v3.2 (rev302) or newer | Native `esp-hal` firmware, in [ruzina-apta](https://github.com/dvucinozd/ruzina-apta) | as above | Compiles only |
| JC8012P4A1C_I_W_Y | Native `esp-hal` firmware, in [ruzina-apta](https://github.com/dvucinozd/ruzina-apta) | 10.1 inch, 800×1280, JD9365 / GSL3680 | Source-audited candidate, not qualified |

Both boards have 16 MiB of flash and 32 MiB of PSRAM. See the
[hardware matrix](docs/boards/GUITION_HARDWARE_MATRIX_2026-10-20.md).

## Hardware

| Part | Purpose |
| --- | --- |
| Guition `JC1060P470C_I_W_Y` | ESP32-P4 board with the 7-inch touchscreen; its ESP32-C6 carries the Wi-Fi |
| Pioneer DDJ-FLX4 | Control surface, and the USB audio device for MAIN and headphones |
| USB hub on the HS port | Both sticks; it needs no supply of its own |
| 5 V supply on CN2 (MX1.25, `VIN` and `GND`) | Powers the board and everything on its USB ports, at least 2 A |
| One or two exFAT USB sticks | Rekordbox exports with the classic Device Library (`export.pdb`) |
| Epson RX8025T with a CR1220 battery | The clock, on the touch panel's I2C bus; it keeps time switched off |
| Powered speakers and headphones | On the FLX4's RCA MASTER and headphone jack |
| PCM5102A module (optional) | MAIN on an external DAC ([wiring](docs/boards/JC1060_PCM5102A_WIRING.md)) |

> [!CAUTION]
> The board's VBUS is hard-wired to its USB 5 V input. Never have two live 5 V sources on
> it: no computer on either USB-C port while CN2 is powered. A hub with its own adapter fed
> about 5 V back to the board in one test, so run the hub without one. Read the
> [USB topology](docs/boards/JC1060_USB_TOPOLOGY.md) and the
> [recovery guide](docs/boards/JC1060_LEGACY_RECOVERY.md) before changing the wiring or
> flashing over USB.

## Connect the system

1. With the power off, plug the DDJ-FLX4 into the **FS** USB-C port and a USB hub into the
   **HS** port, then one or two sticks into the hub. The first stick plugged in is **USB 1**.
2. Connect the speakers to the FLX4's RCA MASTER output and headphones to its jack, with
   the levels down. With a PCM5102A wired, MAIN can go to it instead (**SETTINGS**, MAIN
   OUT: EXT DAC).
3. Power the board on **CN2** with 5 V: `VIN` is pin 1 and `GND` pin 4. Check the polarity
   with a multimeter first. Never connect a computer to either USB-C port while CN2 is
   powered: the two supplies would be shorted together.
4. Wait for the boot screen and the library scan. Open **LIBRARY**, select a track and
   press **LOAD** for deck 1.

This is the layout of the released firmware, built with `--fs-host`. An image without it has the FLX4 on
the hub with the sticks and can take its power from a computer on the FS port. The service
console is on UART0, on CN2 as well ([service link](docs/boards/JC1060_UART0_SERVICE.md)).

## Touchscreen and controller workflow

<table>
  <tr>
    <td width="50%"><img src="docs/manual/screen-overview.webp" alt="The Overview: both decks' 3-band waveforms with a mint playhead, the phase strip between them, the FX column and both deck cards"></td>
    <td width="50%"><img src="docs/manual/screen-library.webp" alt="The Library: ten track rows sorted by BPM, with LOAD D1, LOAD D2, PLAYLIST, USB 1, USB 2, BPM ±4% and the sort buttons"></td>
  </tr>
  <tr>
    <td align="center"><sub><b>Overview</b>: waveforms, phase strip, decks and Beat FX</sub></td>
    <td align="center"><sub><b>Library</b>: USB 1 or USB 2, playlists, sorting, BPM ±4 %</sub></td>
  </tr>
  <tr>
    <td><img src="docs/manual/screen-hot-cues.webp" alt="The Hot Cues page: pads A to H for both decks, the set ones with a bar in their cue colour"></td>
    <td><img src="docs/manual/screen-memory-cues.webp" alt="The MEMORY lists of both decks with STORE, RESET, MEMORY and DELETE"></td>
  </tr>
  <tr>
    <td align="center"><sub><b>Hot Cues</b> A–H on both decks</sub></td>
    <td align="center"><sub><b>Memory cues</b>: STORE, DELETE, RESET</sub></td>
  </tr>
  <tr>
    <td><img src="docs/manual/screen-beat-fx.webp" alt="The Beat FX page: Filter, Echo, Flanger and Delay, beat values, the channel and DEPTH"></td>
    <td><img src="docs/manual/screen-settings.webp" alt="The Settings page: both sticks, both decks' underruns, LOAD LOCK, jog mode, brightness, MAIN TRIM, headphones, MAIN OUT, screensaver, the Wi-Fi password and firmware"></td>
  </tr>
  <tr>
    <td align="center"><sub><b>Beat FX</b>: Filter, Echo, Flanger, Delay</sub></td>
    <td align="center"><sub><b>Settings</b>, kept on flash</sub></td>
  </tr>
</table>

The pictures show the design of `0.1.0-beta.3`; older releases have the same pages in their
older look.

- **Overview** shows both decks' waveforms in rekordbox's three bands, the phase strip,
  cover art, time, BPM, pitch, Master Tempo, Quantize and the active Beat FX. A tap on a
  deck's overview seeks there.
- **Library** browses one stick at a time, its tracks, folders and playlists, and loads
  onto either deck. A track loads onto one deck while the other plays.
- **Hot Cues** sets, recalls and deletes Hot Cues A–H, and edits each track's memory
  cues. Ruzina keeps its own cues in a flash journal.
- **Settings** has LOAD LOCK, VINYL or CDJ per deck, brightness, MAIN trim, headphones
  STEREO or SPLIT, MAIN OUT (the controller or an external DAC) and the screensaver's
  wait.
- The DDJ-FLX4 controls transport, jogs, tempo, the mixer and EQ, the pads, loops, Beat
  Jump, SYNC, Censor (SHIFT + PLAY) and the effects, with its LEDs.

The screensaver shows the RUZINA wordmark and one of the owner's sayings each minute. The
first touch, press or jog wakes the screen and does nothing else.

## Web Remote and updates

<table>
  <tr>
    <td width="62%"><img src="docs/manual/web-remote-console.webp" alt="Web Remote on a wide screen: both overviews, deck 1 with its pads, the mixer and deck 2, with the crossfader at the bottom"></td>
    <td width="38%"><img src="docs/manual/web-remote-phone.webp" alt="Web Remote on an upright phone: the master tempo, both overviews, the DECKS, MIXER, LIBRARY and SETUP tabs, both deck cards, the Hot Cues and the crossfader"></td>
  </tr>
  <tr>
    <td align="center"><sub>Sideways or on a wide screen</sub></td>
    <td align="center"><sub>Upright on a phone</sub></td>
  </tr>
</table>

1. Join the deck's own network shown in **SETTINGS** (an ESP32-C6 via ESP-Hosted).
2. Open [`http://192.168.4.1`](http://192.168.4.1). The page shows the overviews,
   meters, Hot Cues 1–8, the EQ and mixer, and the library of USB 1 or USB 2.
3. **SETUP** holds the deck's settings, each stick's state, the clock, why the deck last
   restarted, the network's password, the controller profiles and **FIRMWARE UPDATE**.

A firmware update is a `.ddjota` bundle signed with the Ruzina key. It is written into the
app slot the deck is not running and kept once its Web Remote answers and no deck plays.
Otherwise the bootloader goes back to the previous image. The page asks before it installs
anything but a higher build number (s320 over s319). A beta such as `0.1.0-beta.3` has no
build number, so it always asks: answer yes
([OTA](docs/reviews/2026-11-25-web-remote-ota.md)).

<p align="center">
  <img src="docs/manual/screen-updating.webp" width="49%" alt="UPDATING FIRMWARE on the deck screen under the RUZINA wordmark">
  <img src="docs/manual/screen-screensaver.webp" width="49%" alt="The screensaver: the RUZINA wordmark on black with a saying below it">
</p>

## Current state

Ruzina is in **beta**; [what 1.0 needs](docs/RELEASE_1_0.md) is written down. The owner's JC1060 runs the ESP-IDF path; which image it keeps, and
the last one measured, is on the
[status page](docs/DEVELOPMENT_STATUS.md#the-boards-images). Every point has a dated review with its device evidence: a log with counters, the owner's observation on
the board, or both. The long soaks (35 to 42 minutes, 0/0 underruns) were scripted, with
counters only; the owner's listening checks are separate, shorter runs.

**Open:**
- With the FLX4 on the FS port, audio plays without audible faults, but its timing and
  underruns are not yet measured.
- The S2 MK3 and the Inpulse 500 played without a fault on 2027-01-01, checked by ear only.
  The S2's headphone level and its run on the hub are not confirmed one by one. The
  DDJ-400, DJ2GO2 Touch and DDJ-SB3 have not been on this board.
- A badly seated stick can stop the hub until the deck is restarted.
- USB audio stops while a firmware update is written (both decks are stopped).
- A headphone DAC (TLV320DAC3100) is planned
  ([plan](docs/boards/JC1060_EXTERNAL_AUDIO_PLAN.md)). MAIN already plays on a PCM5102A
  ([wiring](docs/boards/JC1060_PCM5102A_WIRING.md)).

The [status page](docs/DEVELOPMENT_STATUS.md#open) has the full list, with the audio and
screen timings.

**Evidence layers:** each claim names its layer.
- **Physical:** this JC1060 on the ESP-IDF path.
- **Host:** the shared crates' tests in [`firmware-rust`](firmware-rust/README.md).
- **Native `esp-hal` firmware and the desktop simulator** (silicon rev 302 and up), in
  [ruzina-apta](https://github.com/dvucinozd/ruzina-apta): compiles only.
- **The JC8012:** not qualified.

## Origin

Ruzina is a Rust rewrite of the C firmware
[Pajoniiir](https://github.com/dvucinozd/Pajoniiir), which started from its M2.2. Its
**M2.5** release is the functional reference: the
[M2.5 parity audit and plan](docs/M2_5_PARITY_PLAN.md) records the remaining differences.
Pajoniiir's DDJ-FLX4 profile and its Censor were carried over, under its
[MIT licence](LICENSES/Pajoniiir-MIT.txt).

## Build from source

The deck image is built with ESP-IDF **6.1.1** and Rust **1.95.0**, into a new output
directory, from the repository root:

```sh
python firmware-idf/legacy-jc1060/tools/build_legacy.py --idf "$IDF_PATH" --output /absolute/new/play --slint-ui --fill-iram --usb-stick --fs-host --version sNNN
python firmware-idf/legacy-jc1060/tools/ota_bundle.py bundle --private-key KEY.pem --input /absolute/new/play/build/ruzina_legacy_probe.bin --output sNNN.ddjota
python -m unittest discover -s firmware-idf/legacy-jc1060/tools/tests -v
```

The [legacy README](firmware-idf/legacy-jc1060/README.md#build-recipes-for-the-deck-screen-image)
has every flag and the profile images; without `--fs-host` the image is for the FLX4 on the
hub and power from a computer. The deck screen's pages can be drawn on the PC:

```sh
cd firmware-idf/legacy-jc1060/rust-core
cargo run --example render_screens --features "idf-soak-autoplay idf-slint-ui" -- /absolute/out
```

The shared Rust crates, from `firmware-rust`:

```sh
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
python3 tools/check_docs.py
```

The native `esp-hal` firmware and the desktop simulator are in
[ruzina-apta](https://github.com/dvucinozd/ruzina-apta), which takes these crates from Ruzina by git, pinned to one
commit. A change to a shared crate is made here first.

Generated builds, `sdkconfig` files and signing keys stay out of Git. The bring-up build
variants of October and November 2026 are in the tag `bringup-archive`.

## Project status and documentation

- [Website](https://ruzina.top/)
- [Online user manual](https://docs.ruzina.top/)
- [Releases](https://github.com/dvucinozd/Ruzina/releases)
- [Development status](docs/DEVELOPMENT_STATUS.md): each feature with its evidence, and
  the board's images
- [Release 1.0](docs/RELEASE_1_0.md): what has to be true before it, and what is still open
- [Handoff](docs/HANDOFF.md): the full log, newest last
- [Legacy JC1060 path](firmware-idf/legacy-jc1060/README.md)
- [JC1060 recovery](docs/boards/JC1060_LEGACY_RECOVERY.md)
- [JC1060 Wi-Fi chip firmware](docs/boards/JC1060_C6_WIFI_FIRMWARE.md)
- [ruzina-apta](https://github.com/dvucinozd/ruzina-apta): the native firmware, the desktop simulator and their plan
- [M2.5 parity audit](docs/M2_5_PARITY_PLAN.md)
- [Architecture decisions](docs/adr/)
- [Product requirements](docs/M1_RUST_PRODUCT_REQUIREMENTS.md)
- [Validation scope](docs/VALIDATION.md)
- [Rust workspace](firmware-rust/README.md)

## Repository layout

```text
firmware-idf/legacy-jc1060/  the ESP-IDF 6.1.1 path with the shared Rust core: what runs on the JC1060
firmware-rust/crates/        product, media, audio, controller and web modules, shared with ruzina-apta
firmware-rust/tools/         the documentation link check
tools/                       offline source, budget and readiness analyses
docs/                        product, board and development documentation; docs/manual is the user manual
index.html                   the user manual, published at docs.ruzina.top
site/                        the website, packed by tools/pack_site.py and uploaded by hand to ruzina.top
.github/workflows/           host and legacy checks
THIRD_PARTY.md, LICENSES/    third-party code and fonts, and their licences
```

For each new board: identify the unit, keep its factory firmware, establish ROM recovery,
then qualify boot, memory, display and touch, storage, USB and audio for each exact
image. Host tests and builds do not establish those physical results.

## Licence

Copyright (C) 2026 The Ruzina Contributors. Ruzina is free software under the
[GNU General Public License, version 3](LICENSE) (`GPL-3.0-only`), and comes with no
warranty. Third-party code and fonts keep their own licences:
[third-party list](THIRD_PARTY.md).
