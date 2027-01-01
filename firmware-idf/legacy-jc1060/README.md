# JC1060 legacy ESP-IDF / Rust experiment

This separate path addresses the owner's unit (first seen on COM3), whose eFuse
revision is **103 (v1.3)**. It does not relax the native firmware's minimum
revision 302, replace its esp-hal/esp-rtos startup, or activate product owners.
See the [arrival evidence and assessment](../../docs/boards/JC1060_ARRIVAL_2026-10-30.md).

The `deck-engine` candidate prepares both decks' permanent PCM rings, decoder,
checkpoint and encoded stores on the SD owner before UAC activation. The USB
client polls UNINITIALIZED/PREPARING/READY/FAILED without blocking event/MIDI
handling; only READY permits interface startup and prefill. Resource readiness
does not grant a media lease. Published rings remain alive. When this was written a
failure or removal was terminal until reboot; since #170 (2026-11-25) a stick pulled out
and put back is read again with no restart, and since #206 to #213 there are two sticks
([two sticks](../../docs/reviews/2026-12-06-two-sticks.md)).
See the [implementation record](../../docs/reviews/2026-11-02-resource-readiness.md)
for verification and open physical gates. That record is from 2026-11-02, when s07 was
the accepted image. Which image the board keeps now, and the last one measured, is on the
[status page](../../docs/DEVELOPMENT_STATUS.md#the-boards-images).

## Build recipes for the deck screen image

The board runs `deck-engine` with the Slint deck screen. Two recipes, from the
repository root in the pinned IDF environment (below), each into a NEW output directory.

**Play image, music from the USB sticks.** These are the flags in the build manifest of
s319, the image kept for play (`--version` names the image; see the
[status page](../../docs/DEVELOPMENT_STATUS.md#the-boards-images)):

```sh
python firmware-idf/legacy-jc1060/tools/build_legacy.py --idf "$IDF_PATH" --output /absolute/new/play --variant deck-engine --slint-ui --fill-iram --usb-stick --fs-host --version s319
```

Without `--fs-host` the image is for the older layout: the controller on the hub with the
sticks, the PC on the FS port (COM3). Add `--soak-autoplay` for the soak DJ (both decks
keep loading and playing).

**Fill profile image.** These are the flags of s163, the
[fill contention](../../docs/reviews/2026-11-21-fill-contention.md) profile image:

```sh
python firmware-idf/legacy-jc1060/tools/build_legacy.py --idf "$IDF_PATH" --output /absolute/new/profile --variant deck-engine --uac-profile --screen-still --soak-autoplay --slint-ui --fill-iram --usb-stick
```

An image with Wi-Fi uses `partitions-ota.csv`: two 6 MiB app slots, and the bootloader
rolls back to the previous image if a new one restarts before it is kept. Flashed over USB
for the first time, it goes to `ota_0`, with otadata (0xD14000) erased. After that, a
build reaches the deck from the Web Remote's SETUP page as a bundle signed with the Ruzina
key, whose private half stays outside the repository
([firmware updates](../../docs/reviews/2026-11-25-web-remote-ota.md)):

```sh
python firmware-idf/legacy-jc1060/tools/ota_bundle.py bundle --private-key KEY.pem --input /absolute/new/play/build/ruzina_legacy_probe.bin --output NAME.ddjota
```

A flash over USB after that must keep to the two slots: write the app to the slot that
should start and erase otadata, or the bootloader may start the other slot's older image
([recovery](../../docs/boards/JC1060_LEGACY_RECOVERY.md#since-s210-two-app-slots)).

**The pages on the PC.** `rust-core/examples/render_screens.rs` draws every page of the
deck screen with the board's Slint renderer, fonts and images, into PPM files, for
reviewing a page before a build (what Rust draws itself, the waveforms, meters and phase
strip, is left out):

```sh
cd firmware-idf/legacy-jc1060/rust-core
cargo run --example render_screens --features "idf-soak-autoplay idf-slint-ui" -- /absolute/out
```

`tools/full_screens.py` adds the parts Rust draws, with `slint_ui.rs`'s areas, colours
and rules and a made-up waveform, and writes the manual's screen pictures (Pillow):

```sh
python ../tools/full_screens.py /absolute/out ../../../docs/manual --webp
```

| Flag | What it does | Requires |
|---|---|---|
| `--variant deck-engine` | The deck engine, the one build (the default) | — |
| `--slint-ui` | The Slint deck screen with the live decks; also builds in the deck's Wi-Fi and Web Remote (ESP32-C6 over ESP-Hosted) | No `--producer-profile` |
| `--no-wifi` | Leaves the Wi-Fi and Web Remote out of the screen image | Only matters with `--slint-ui` |
| `--version NAME` | The image's version in its app description (for example `s211`), shown on the Web Remote and named by a firmware bundle | — |
| `--usb-stick` | Media from up to two exFAT sticks (USB 1 and USB 2) behind a hub on the HS port; no SD card | — |
| `--fill-iram` | The USB audio fill code in internal RAM | — |
| `--soak-autoplay` | The soak DJ: both decks keep loading and playing, with a gesture every few seconds; a deck the operator paused stays paused, and the controller keeps working | No `--producer-profile` |
| `--uac-profile` | The fill profiler: `uac_profile` records and the overlap counts | — |
| `--screen-still` | The screen stands still every other 30 s, to compare fills with and without it | `--uac-profile` and `--slint-ui` |
| `--fill-gap-cycle` | The screen stops waiting for gaps between fills every other 30 s, to compare fills with and without the wait | `--uac-profile` and `--slint-ui`, no `--screen-still` |
| `--uac-44k1` | A board check: the controller streams at 44.1 kHz where it can, through the 48 → 44.1 kHz conversion (s236d) | No `--producer-profile` |
| `--fs-host` | The final layout: both USB ports as hosts, the controller on the FS port at full speed, the hub with the sticks on HS. No USB Serial/JTAG (COM3): the board needs its power on CN2, never a PC on the FS port while CN2 is powered; images come by OTA or over UART0 with BOOT | — |
| `--usb-debug` | The USB host's hub, port and enumeration logs at debug level | — |
| `--midi-event-log` | A `midi_event` console line for every controller MIDI event, as `tools/source_budget/audit_capture.py` reads. Never in a play image: on s303p the line held the USB client task up to 33 ms | — |
| `--contention-bench` | A boot bench: the fill timed while the other core repeats one kind of the screen's memory work. Never in a play image: on s165 it left artefacts at the screen's edges | `--uac-profile` and `--slint-ui` |

- **PowerShell:** `tools/build_legacy.ps1` passes only `-UacProfile` of these flags. For
  the recipes above, call Python directly.
- **CI:** the [legacy CI](../../.github/workflows/legacy-idf.yml) builds
  `--soak-autoplay --slint-ui --fill-iram` for pull requests and `main`: from the SD card
  with and without `--uac-profile`, and once with `--usb-stick`. It also builds the flags
  of the image the board plays, `--slint-ui --fill-iram --usb-stick --fs-host` without the
  soak DJ, the same without `--fs-host`, and runs the Rust core's tests and clippy for that image's `idf-web-remote`. Those are
  build checks of the pushed source. A CI image is not the image the board keeps, which
  the status page names by its app hash.

### The Wi-Fi chip's firmware

Images with Wi-Fi carry the ESP32-C6's firmware, `c6/esp32c6.bin.zz`
([notice](c6/NOTICE.md)), and write it to a C6 with an older one at start
(`main/c6_update.h`). It must be the version of the vendored ESP-Hosted host. To change both:

```sh
python firmware-idf/legacy-jc1060/tools/pack_c6.py esp32c6-vX.Y.Z.bin --sha256 PUBLISHED
```

### Publishing a release

For 1.0, first meet its [gate](../../docs/RELEASE_1_0.md).

1. Build the play image from a clean checkout of `main`, with the release's name as
   `--version`. The Web Remote compares only names that start with `s` and a number, so it
   asks before installing any other name.
2. Sign it with `ota_bundle.py bundle`, then check the bundle with `ota_bundle.py inspect`.
3. For a first installation, zip the four binaries that `build/flash_args` names, that file
   with its folder names removed, [`LICENSE`](../../LICENSE) and the
   [third-party licences](../../THIRD_PARTY.md).
4. Put the bundle, the zip and `SHA256SUMS` on a GitHub release marked as a pre-release.
   Its notes name the board, the wiring, the source commit and what has not been tried.
5. Look for private keys and personal paths in the files first: the image keeps the paths
   of the build machine's source files.

### Drawing the pages on a PC

## Reproducible offline tools

Activate the pinned IDF environment (GCC esp-15.2.0_20251204, esptool 5.6.0,
Rust 1.95.0 with rustfmt/clippy and the P4 bare target). Use a NEW output directory:

```sh
python firmware-idf/legacy-jc1060/tools/build_legacy.py --idf "$IDF_PATH" --output /absolute/new/output --slint-ui --fill-iram --usb-stick
python -m unittest discover -s firmware-idf/legacy-jc1060/tools/tests -v
python firmware-idf/legacy-jc1060/tools/validate_unit.py docs/boards/readiness/jc1060-20261030-com3.json
```

There is one build, the deck engine (`--variant deck-engine`, the default), with the
flags in [Build recipes](#build-recipes-for-the-deck-screen-image). The bring-up profiles
it grew from are in [How the deck was built up](#how-the-deck-was-built-up).

Windows can use `tools/build_legacy.ps1` with Idf/Output/Python parameters
or call Python directly. Optional `--wsl Ubuntu --cargo-home /linux/cache/cargo
--rustup-home /linux/cache/rustup` selects WSL Rust; paths are translated by
wslpath, while IDF uses Windows paths. All tools/build environment paths are
operator parameters. The builder always rebuilds the Rust archive first,
checks IDF/submodule cleanliness and pins, runs fmt/Clippy, validates the linked
ELF/header/map and records artifact/source hashes in `manifest.json`.
Generated binaries remain outside Git.

The configuration guard (`tools/check_config.cmake`) rejects a non-P4 target, a
nonlegacy revision range, a CPU clock other than 360 MHz, PSRAM without caps allocation
or with XiP, and a profiler without its scheduler settings. The C source rejects other
IDF versions. The build then checks the link: every owner (media bridge, screen, USB
host) and the Rust exports for MIDI, the UAC fill, the mix and the engine; Rust frames
of at most 2 KiB on the 8 KiB USB client task, the UAC fill's call chain within 4 KiB
of it, and the load run's within the 96 KiB media client stack; and no read/write
filesystem or SD write/erase API.

Use the [offline recovery/layout analysis](../../docs/boards/JC1060_LEGACY_RECOVERY.md)
before preparing a hardware operation. The historical scripts and frozen ZIP
are preserved as evidence, not the recommended execution tools.

ESP-IDF **v6.1.1**, commit `051e4c4eb20346e043cdd47bc388fde75ff8af63`,
owns the bootloader, legacy memory map, runtime and console. The Rust static
library uses stable **1.95.0** and the existing `riscv32imafc-unknown-none-elf`
target. Rust panics call C `abort`; no unwinding crosses the ABI.

Images from s316 on are built with v6.1.1; before, v6.1 (`fff9895c`). It is a bugfix
release: the same compilers, Python requirements and heap-caps values, and for this board
chiefly the USB HAL no longer aborts on a channel error, flash writes stay in IRAM, PPA
submissions cannot be stranded, and the PVT clock stays on. A Web Remote update replaces
only the app, so the board keeps the v6.1 bootloader it was flashed with over UART0.

The CMake link orders IDF's GCC runtime before the Rust archive. The archive's
precompiled compiler-builtins contains some soft-float C helper objects, even
though its Rust objects use the same single-float ABI as IDF. IDF's matching
runtime must supply those helper symbols. Linker ABI checks remain enabled;
do not suppress mismatch errors. The link map must identify every actually
selected object.

## Read-only media bridge contract

The opt-in Rust `media-bridge` feature implements a single-slot read protocol
and an `OwnedBlockDevice` client using the existing shared block/IO/session
crates. It does not enable an IDF peripheral or alter any diagnostic profile.
Reads are limited to 4096 bytes over 512-byte sectors. Invalid ranges/lengths
reject before enqueue. The worker owns a request until IO/DMA stops; completion
returns its original owned buffer on success, short read, error or stale lease.
Invalidation precedes teardown, and remount waits for the old slot to drain.

Canceling a submitted future retains its pending ticket in the client and its
buffer in the task/queue. Call `recover_pending()` before another read; dropping
the client requires the persistent owner to drain the completion. Dropping an
unpolled future drops its never-submitted buffer normally. The protocol provides
no write trait or persistence API and contains no unsafe code. Its synchronous
queue methods must be serialized by the future platform transport, with waker
registration/recheck and notification on completion/invalidation.

Reproduce the host and target type/build gates (Rust 1.95.0):

```sh
cargo +1.95.0 test --locked --manifest-path firmware-idf/legacy-jc1060/rust-core/Cargo.toml --features media-bridge
cargo +1.95.0 clippy --locked --manifest-path firmware-idf/legacy-jc1060/rust-core/Cargo.toml --features media-bridge --tests -- -D warnings
cargo +1.95.0 build --locked --release --manifest-path firmware-idf/legacy-jc1060/rust-core/Cargo.toml --features media-bridge --target riscv32imafc-unknown-none-elf
```

On the deck, the C media owner (`sd_bridge.c`) alone holds the card or stick and a
512-byte internal DMA-capable bounce buffer. Rust keeps its own owned arrays and copies
from the DMA-complete C buffer synchronously; no Rust request, future or retained buffer
pointer crosses C. Only the dedicated media client task waits on its notifications.

## Product load preflight (host-tested)

The opt-in `media-load` feature runs the product's Library load preflight over
the same mounted exFAT volume: audio-file stat, Rekordbox ANLZ DAT/EXT import
and the candidate's source cues. The preflight itself lives in the shared
`ruzina-media-load` crate, which the native firmware's Library load lane also
uses, so both platforms share one implementation. `FsLoadFiles` checks the
live lease and catalog publication around every filesystem operation, cache
hits included. `media_load::preflight` returns analysis only if both are still
current after the last read; the caller rechecks them at its own commit.

The catalog, the deck's load gate and the commit stay with the caller. Host
tests use a real exFAT image read through `ReadQueue`/`ReadClient`: removal
during an analysis read, cancellation followed by drain and a reload under a
new lease, and a warm volume cache after removal.

Analysis publication allocates. The target form `idf-media-load` registers a
global allocator (`idf_alloc`) that takes every Rust allocation from the IDF
PSRAM heap (`MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT`) with the layout's alignment,
following ADR-008. There is no internal-RAM fallback: the build initializes PSRAM
for capability allocation, or every allocation fails and the panic handler aborts.
These buffers are CPU-only; no DMA or cache coherency is claimed.

```sh
cargo +1.95.0 test --locked --manifest-path firmware-idf/legacy-jc1060/rust-core/Cargo.toml --features idf-media-load
cargo +1.95.0 build --locked --release --manifest-path firmware-idf/legacy-jc1060/rust-core/Cargo.toml --features idf-media-load --target riscv32imafc-unknown-none-elf
```

## Shared catalog import (host-tested)

`media_load::import_catalog` (feature `media-load`) imports
`PIONEER/rekordbox/export.pdb` from the mounted exFAT volume through the shared
`ruzina_media_load::pdb` import, which native firmware also uses. Tracks, name
tables and playlists go to a `VecCatalogStage`, which publishes catalog and
playlists together or not at all. `FsCatalogFiles` checks the live lease
around every read. A host test imports a catalog from a real exFAT image and
passes its track through the load preflight. Another removes the card during
a PDB page read and publishes nothing. The volume identity is still a test
value; a device profile must derive it from the exFAT volume.


## How the deck was built up

The deck engine grew one owner at a time, each a build profile of its own, run on the
board and kept until the next one took it in. Since 2026-12-10 the build has only the
deck engine; the profiles below, their sdkconfig fragments and their tools are in the
tag `bringup-archive`.

| Profile | What it added | Record |
|---|---|---|
| `pure-ram`, `flash-build-only` | The first image on the v1.3 unit: four scalar Rust calls from RAM, then a flash-backed build | [arrival](../../docs/boards/JC1060_ARRIVAL_2026-10-30.md), [recovery](../../docs/boards/JC1060_LEGACY_RECOVERY.md) |
| `memory-task` | PSRAM at 80 MHz with caps allocation, FP context switching, the EQ benchmark | |
| `display-touch` | The DSI panel and GT911 touch (`ruzina_panel_start`, `ruzina_touch_poll`) | |
| `sd-readonly`, `sd-file-readonly` | A private read-only FatFs instance over the SD card | |
| `sd-rust-bridge`, `sd-rust-exfat` | The C SD owner with a Rust client; then the shared Rust exFAT reader | |
| `sd-rust-load` | The Rekordbox import and load preflight in Rust on the board | [device run](../../docs/reviews/2026-10-31-legacy-sd-rust-load-profile.md) |
| `sd-rust-load-display` | The status screen (`load_display.c`), still built without `--slint-ui` | [device run](../../docs/reviews/2026-10-31-legacy-load-display.md) |
| `usb-host`, `usb-midi` | The USB host on the HS port; the FLX4's MIDI into the Rust controller session | [USB MIDI](../../docs/reviews/2026-10-31-legacy-usb-midi.md) |
| `deck-ui` | SD load, screen and USB host together | [deck UI](../../docs/reviews/2026-10-31-legacy-deck-ui.md) |
| `deck-audio` | USB audio to the controller: a test tone | |
| `deck-play` | Deck 1 decoded and played | [deck play](../../docs/reviews/2026-11-01-legacy-deck-play.md) |
| `deck-mix` | Both decks through the product render graph | [deck mix](../../docs/reviews/2026-11-01-legacy-deck-mix.md) |

## `deck-engine` profile

`deck-engine` (Rust `idf-deck-engine`) is the build. The media client task loads the
catalog and tracks from the sticks (or the SD card), the USB client task runs the
controller's MIDI and audio, both decks play through the product render graph, and the
product deck engine, `ruzina-deck`'s `DeckProductState`, is in charge of transport.

- **Decoding.** Each deck decodes its track (MP3, FLAC, WAV at 16, 24 or 32 bits or
  float, or AIFF/AIFC; 88.2 and 96 kHz halved,
  [WAV and AIFF](../../docs/reviews/2026-12-08-wav24-aiff.md)) into its own PSRAM ring.
- **Render.** On the USB client task, `ruzina-audio-runtime`'s `FixedRateRenderGraph`
  renders 128-frame blocks: per-deck resampling to 48 kHz with the Tempo fader as
  pitch; trim, EQ and filter; the channel faders, crossfader, master gain and the MAIN
  limiter; the PFL and MAIN headphone mix. The FLX4's mixer controls drive
  `ruzina-mixer`'s `MixerState`, as on the native firmware.
- **Outputs.** MAIN goes to FLX4 channels 1/2 (the MASTER output), and the headphones
  to 3/4. With MAIN OUT on EXT DAC (the Settings page or the Web Remote's SETUP), MAIN
  goes to a PCM5102A on JP1 instead (`main_dac.c`,
  [wiring](../../docs/boards/JC1060_PCM5102A_WIRING.md)); the headphones stay on the
  controller. With the S2 MK3 or the Inpulse 500, MAIN stays on the controller whatever
  was chosen. Master Volume and Headphone Level start at a quarter until each knob moves.
  A level the controller's profile has no knob for stays full, since the controller's
  own audio hardware sets it (the S2 MK3's MAIN and headphones). The headphones keep a
  −12 dB ceiling. HEADPHONES SPLIT on the Settings page (or
  the Web Remote's SETUP) puts the master in mono on the left and the cue in mono on
  the right ([split mono](../../docs/reviews/2026-12-08-cue-split.md)).

- **Controls.** Every controller event reaches the engine. It handles Play
  and CDJ CUE (return, set, preview), the Tempo faders, and the jog: scrub
  while paused, bend while playing, and under Shift a search of 40 ms a tick. The Hot
  Cue pads set and recall local hot cues. A tap on a deck card's overview seeks in the
  track that card shows. Censor (Shift + PLAY on the FLX4) held on a playing deck plays
  the history backwards while the deck runs on, and the release returns to it
  ([Censor](../../docs/reviews/2026-12-08-censor.md)); `deck_censor_stats` counts it.
  The Hot Cues page's MEMORY list stores, deletes and resets the track's memory cues,
  which the Hot Cue journal keeps
  ([memory cue editing](../../docs/reviews/2026-12-08-memory-cue-edit.md)).
- **Effects.** Playback and pause gate the render, and seeks reopen the
  deck's decoder at the target (`StreamChange::SeekMilliseconds`).
- **Feedback to the engine.** The renderer reports each deck's position back
  to the engine. A loaded track is committed with `commit_track_load` once its
  producer has decoded it.
- **Load lock.** Every Load goes through `ruzina-deck`'s `load_admission`. With LOAD
  LOCK on (the default, a switch on the Settings page kept on flash), a Load to a deck
  that plays, has a Play pending or is being scratched is refused. With LOAD LOCK off, a
  playing deck loads.
- **Feedback to the owner.** The Play LEDs follow the engine. The screen
  header shows `> m:ss` or `| m:ss` per deck, and the log adds
  `deck_engine_stats`.
- **Loops, scratch and FX.** Loops and scratch render from a played-audio history
  ([loops](../../docs/reviews/2026-11-05-loops.md),
  [scratch](../../docs/reviews/2026-11-05-scratch.md)), and Beat FX and Pad FX run in the
  render graph ([FX](../../docs/reviews/2026-11-05-fx.md)). The owner tried the Delay
  effect and the Beat FX channel switch on s203 ("Radi").

See [deck engine](../../docs/reviews/2026-11-01-legacy-deck-engine.md) for the profile
as first built, when scratch, loops and FX were only counted and a playing deck refused
every Load.

## UAC fill-phase diagnostics

For the later OFF-by-default substage/scheduler diagnostic, use
`build_legacy.py --uac-profile` (PowerShell wrapper: `-UacProfile`). It selects Rust `idf-uac-profile` and
`CONFIG_RUZINA_UAC_PROFILE`; normal profiles do not contain substage clocks or
scheduler hooks. Build verification rejects mismatched config/symbols and
checks the actual compiled FreeRTOS switch hooks. Do not patch the IDF checkout.

The profile retains the whole-fill/phase statistics below and adds coherent
worst/latest-over-budget callback records, exclusive Rust stage durations and
completed USB-task switch-out intervals. All formatting stays on the logger.
Scheduler windows slightly bracket the original fill window; `away_us` is not
task-only CPU time or a measurement of ISR time without a task switch. Check
validity flags and do not double-count graph/source pulls or nested intervals.
This measures a cause; it does not change priorities, gain or DSP, and it does
not qualify a slow image. Read the [execution record](../../docs/reviews/2026-11-01-uac-callback-profiling-execution.md)
for word layout, tests, exact packages and remaining physical gates.

`fill_max_us` retains its boot-cumulative maximum across all fills, including
prefill, recovery and failed fills. The diagnostic adds bounded, saturating
per-phase counters without changing render/transport behavior or gain:

- `uac_fill_phase`: `initial_prefill`, `recovery_prefill` and `callback` each
  report count, first and maximum wall time, failures, `gt_3000` (>3000 us) and
  `ge_6000` (>=6000 us). Phase statistics and their first samples are cumulative
  since boot (`scope=BOOT`), not reset by a reconnect.
- `uac_fill_first`: first attempted fill in the current connection, tagged by
  generation; phase numbers 0/1/2 map to the three names above. `seen=0` means
  no fill has occurred in that connection (for example, allocation failed).
- `after_iso_submit` flags mean an audio transfer had previously been
  successfully submitted in that connection, not that it remains in flight.
  EP0 control submissions do not set them. Maximum-context flags refer to the
  first sample attaining that maximum.

Measurements cover the same Rust fill call as the existing maximum and include
preemption; they are not task-only CPU time. Failed fills are counted. Counts
and elapsed durations clamp at `UINT32_MAX`. Snapshots use the existing one-slot
queue and priority-1 logger; no formatting or allocation is added to callbacks.
The three phase counts account for all measured fill attempts until saturation.

This instrumentation diagnoses the [12260 us campaign result](../../docs/reviews/2026-11-01-review-fix-device-results.md).
It does not establish a timing improvement or change the registered 6000 us
rejection criterion. See the [follow-up execution](../../docs/reviews/2026-11-01-uac-timing-execution.md)
before choosing a package or accessing the device.
