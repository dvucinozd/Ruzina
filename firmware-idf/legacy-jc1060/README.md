# JC1060 legacy ESP-IDF / Rust experiment

This separate experiment addresses the received unit on COM3, whose eFuse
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
([two sticks](../../docs/reviews/2026-12-06-two-sticks.md)). Lower diagnostic profiles retain their previous startup.
See the [implementation record](../../docs/reviews/2026-11-02-resource-readiness.md)
for verification and open physical gates. That record is from 2026-11-02, when s07 was
the accepted image. Which image the board keeps now, and the last one measured, is on the
[status page](../../docs/DEVELOPMENT_STATUS.md#the-boards-images).

## Build recipes for the deck screen image

The board runs `deck-engine` with the Slint deck screen. Two recipes, from the
repository root in the pinned IDF environment (below), each into a NEW output directory.

**Play image, music from the USB sticks.** These are the flags in the build manifest of
s281, the image kept for play (`--version` names the image; see the
[status page](../../docs/DEVELOPMENT_STATUS.md#the-boards-images)):

```sh
python firmware-idf/legacy-jc1060/tools/build_legacy.py --idf "$IDF_PATH" --output /absolute/new/play --variant deck-engine --slint-ui --fill-iram --usb-stick --version s281
```

Add `--soak-autoplay` for the soak DJ (both decks keep loading and playing).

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

| Flag | What it does | Requires |
|---|---|---|
| `--variant deck-engine` | The product deck engine in charge of transport, with the mix | — |
| `--slint-ui` | The Slint deck screen with the live decks; also builds in the deck's Wi-Fi and Web Remote (ESP32-C6 over ESP-Hosted) | `deck-engine`, no `--producer-profile` |
| `--no-wifi` | Leaves the Wi-Fi and Web Remote out of the screen image | Only matters with `--slint-ui` |
| `--version NAME` | The image's version in its app description (for example `s211`), shown on the Web Remote and named by a firmware bundle | — |
| `--usb-stick` | Media from up to two exFAT sticks (USB 1 and USB 2) behind a hub on the HS port; no SD card | `deck-engine` |
| `--fill-iram` | The USB audio fill code in internal RAM | — |
| `--soak-autoplay` | The soak DJ: both decks keep loading and playing, with a gesture every few seconds; a deck the operator paused stays paused, and the controller keeps working | `deck-engine`, no `--producer-profile` |
| `--uac-profile` | The fill profiler: `uac_profile` records and the overlap counts | `deck-engine` |
| `--screen-still` | The screen stands still every other 30 s, to compare fills with and without it | `--uac-profile` and `--slint-ui` |
| `--fill-gap-cycle` | The screen stops waiting for gaps between fills every other 30 s, to compare fills with and without the wait | `--uac-profile` and `--slint-ui`, no `--screen-still` |
| `--uac-44k1` | A board check: the controller streams at 44.1 kHz where it can, through the 48 → 44.1 kHz conversion (s236d) | `deck-engine`, no `--producer-profile` |
| `--usb-debug` | The USB host's hub, port and enumeration logs at debug level | — |
| `--contention-bench` | A boot bench: the fill timed while the other core repeats one kind of the screen's memory work. Never in a play image: on s165 it left artefacts at the screen's edges | `--uac-profile` and `--slint-ui` |

- **PowerShell:** `tools/build_legacy.ps1` passes only `-UacProfile` of these flags. For
  the recipes above, call Python directly.
- **CI:** the [legacy CI](../../.github/workflows/legacy-idf.yml) builds
  `--soak-autoplay --slint-ui --fill-iram` for pull requests and `main`: from the SD card
  with and without `--uac-profile`, and once with `--usb-stick`. It also builds the flags
  of the image the board plays, `--slint-ui --fill-iram --usb-stick` without the soak DJ,
  and runs the Rust core's tests and clippy for that image's `idf-web-remote`. Those are
  build checks of the pushed source. A CI image is not the image the board keeps, which
  the status page names by its app hash.

## Reproducible offline tools

S5 adds an independent `--variant memory-task` profile, selected by
`sdkconfig.memory.defaults`. Scalar/pure-RAM profiles continue to reject PSRAM.
Memory/task selects legacy 360 MHz, HEX PSRAM 80 MHz with capability allocation,
no XiP/rodata relocation, an exclusive 64 KiB scratch region, internal comparison
buffer, allocation-failure/heap guards, and same-core then dual-core FP workers.
The optional Rust `memory-task` feature links the existing audio EQ crate.
The FP hold loop keeps ft0/fa1 live, atomically publishes an active flag after
FP initialization, and executes four million exact f32 increments without
voluntary yields. Another same-core task must observe that flag before using
the FPU; zero mismatches and nonzero such observations are required.
The bounded C-owned stereo EQ buffers use a documented pointer/length ABI.
The 256-frame 44.1 kHz block benchmark includes EQ initialization and processing;
its preset deadline is 5804 us, with no audio/DMA qualification implied.

For an upgrade from the S4 baseline, `prepare_flash_plan.py` accepts
`--predecessor-plan /absolute/s04-plan/plan.json`. It verifies the predecessor
payload hashes and overlays them on the factory backup to construct the expected
live sectors and a recovery back to S4. Full-factory recovery remains a separate
origin 0 dump restore. Live sectors must match the expected predecessor before
any write. Neither build nor plan preparation communicates with a device.

Activate the pinned IDF environment (GCC esp-15.2.0_20251204, esptool 5.6.0,
Rust 1.95.0 with rustfmt/clippy and the P4 bare target). Use a NEW output directory:

```sh
python firmware-idf/legacy-jc1060/tools/build_legacy.py --idf "$IDF_PATH" --output /absolute/new/output --variant pure-ram
python firmware-idf/legacy-jc1060/tools/build_legacy.py --idf "$IDF_PATH" --output /absolute/new/flash-output --variant flash-build-only
python -m unittest discover -s firmware-idf/legacy-jc1060/tools/tests -v
python firmware-idf/legacy-jc1060/tools/validate_unit.py docs/boards/readiness/jc1060-20261030-com3.json
```

Windows can use `tools/build_legacy.ps1` with Idf/Output/Variant/Python parameters
or call Python directly. Optional `--wsl Ubuntu --cargo-home /linux/cache/cargo
--rustup-home /linux/cache/rustup` selects WSL Rust; paths are translated by
wslpath, while IDF uses Windows paths. All tools/build environment paths are
operator parameters. The builder always rebuilds the Rust archive first,
checks IDF/submodule cleanliness and pins, runs fmt/Clippy, validates the linked
ELF/header/map and records artifact/source hashes in `manifest.json`.
Generated binaries remain outside Git. Both variants are BUILD_ONLY.

`tools/run_ram_probe.py --image IMAGE --manifest MANIFEST` performs only offline
verification. A manifest must explicitly contain `variant: pure-ram`, expected
`bytes` and `sha256`. Obtain those from a reviewed package; do not auto-approve
an arbitrary image by computing its own hash immediately before execution.
The immutable bytes checked are passed to esptool 5.6.0 without reopening a path.
The CLI requires explicit execute/port/unit/output/reset-policy parameters for
any device access. Execution returns incomplete/failure unless scalar and
factory recovery observations both succeed; no hard reset occurs in cleanup.
The hold policy requires a separately recorded operator power disconnect.

Use the [offline recovery/layout analysis](../../docs/boards/JC1060_LEGACY_RECOVERY.md)
before preparing a hardware operation. The historical scripts and frozen ZIP
are preserved as evidence, not the recommended execution tools.

ESP-IDF **v6.1**, commit `fff9895c82d744c7237be8847347bdd1b07c6643`,
owns the bootloader, legacy memory map, runtime and console. The Rust static
library uses stable **1.95.0**, the existing
`riscv32imafc-unknown-none-elf` target and the actual `ruzina-deck` crate.
No new third-party Rust dependencies are needed. The C caller exercises the
scalar ABI with positive, zero, negative and clamped pitch values. The archive
has no HAL, executor, allocator, mutable global state or peripheral access.
Rust panics call C `abort`; no unwinding crosses the ABI.

From the repository root, with the pinned Rust toolchain installed:

```sh
cargo +1.95.0 build --locked --release --target riscv32imafc-unknown-none-elf --manifest-path firmware-idf/legacy-jc1060/rust-core/Cargo.toml --target-dir firmware-rust/target/legacy-jc1060/rust
```

Then activate a clean ESP-IDF v6.1 environment. Set `RUZINA_RUST_ARCHIVE`
to the absolute path to
`firmware-rust/target/legacy-jc1060/rust/riscv32imafc-unknown-none-elf/release/libruzina_legacy_idf_core_probe.a`:

```sh
idf.py -C firmware-idf/legacy-jc1060 -B firmware-rust/target/legacy-jc1060/idf -DRUZINA_RUST_ARCHIVE=/absolute/path/to/libruzina_legacy_idf_core_probe.a build
```

The CMake link orders IDF's GCC runtime before the Rust archive. The archive's
precompiled compiler-builtins contains some soft-float C helper objects, even
though its Rust objects use the same single-float ABI as IDF. IDF's matching
runtime must supply those helper symbols. Linker ABI checks remain enabled;
do not suppress mismatch errors or assume this small proof covers all DSP
or runtime helpers. The link map must identify every actually selected object.

For a separate **pure-RAM** build, append `sdkconfig.ram.defaults` after
`sdkconfig.defaults` in `SDKCONFIG_DEFAULTS`, with its own `SDKCONFIG` and build
directory. Pass absolute paths in the semicolon-separated list. This selects
`CONFIG_APP_BUILD_TYPE_RAM=y` and `CONFIG_APP_BUILD_TYPE_PURE_RAM_APP=y`;
the app omits flash access and reports `flash_bytes=NOT_MEASURED`.
IDF's automatically printed `write-flash` instructions are not applicable to
this RAM experiment. The observed run used esptool's `load_ram` operation
directly against ROM, after checking the image hash, revision range,
SRAM/SPM segment ranges and exact unit identity.

Use a new build/config directory for this experiment. Do not reuse a v3.x
sdkconfig. CMake rejects a non-P4 target, a nonlegacy revision range, PSRAM
activation or a CPU clock other than 360 MHz. The C source rejects other IDF
versions. The app itself refuses any observed revision other than 103 or
flash geometry other than 16 MiB in the flash-backed build. The pure-RAM variant
does not initialize or measure flash. None of these checks verifies the physical
model, panel, wiring or recovery path.

On 2026-10-30 the flash-backed image passed **BUILD/LINK ONLY**. The pure-RAM
image also executed on the v1.3 unit at a reported 360 MHz; four scalar calls
returned expected values twice. This is not a flashed or qualified product. PSRAM,
display, touch, SD, USB host, network, storage writes and audio are disabled.
Do not flash generated bootloader/partition/application files until the C01
backup, recovery and board-specific programming-layout review are complete.
The generated default IDF layout is not an approved replacement for factory
partitions. The scalar calls verify only this small ABI boundary;
they do not qualify DSP timing, FPU context switching or product behavior.

**Known recovery limitation:** after pure-RAM execution, the tested native USB
soft reset returned to ROM but normal flash boot repeated HP watchdog resets.
A subsequent ROM flash-attach also failed. Stop repeated software attempts and
perform a complete power disconnect before further probing. The owner did so;
ROM RDID and factory boot worked again, and the owner confirmed the factory
display. Cold recovery and its operator result are in the unit record. Do not
describe this experiment as warm-reset/reconnect-qualified or use it as the
product runtime foundation yet.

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

The separate `sd-rust-bridge` builder variant enables `idf-media-bridge` and
`CONFIG_RUZINA_SD_RUST_BRIDGE`. It supplies a concrete IDF owner task on core 0
and a diagnostic Rust client task on core 1. The C owner alone holds card/host/
LDO4 and a 512-byte internal DMA-capable bounce buffer. Rust retains its own
owned 512-byte arrays and copies from the DMA-complete C buffer synchronously;
no Rust request/future/layout or retained buffer pointer crosses C. State uses
one shared IDF portMUX, with wake notifications delivered after unlocking.
The static task waker targets a persistent diagnostic task, never a freed TCB.
Only that dedicated client task waits on notifications; SDMMC never blocks a
shared async executor. This is a diagnostic task runner, not product execution.

The bridge repeats a Rust-owned read of raw sectors 0..7 and compares FNV1a on
each pass. It does not link FatFs, mount Rust exFAT or open the known fixture.
Read failure invalidates the lease before returning completion/host teardown.
Queued/active buffers remain in persistent Rust state; teardown is held if an
active request cannot be returned. Reinsertion requires app restart. Host
FFI shims exercise the Rust export boundary/concurrent protocol; actual IDF
SMP, DMA/cache and physical removal remain exact-image runtime gates. Do not
transfer C/FatFs file acceptance to this raw-block profile. The shared Rust
filesystem path and asynchronous product executor remain subsequent work.

`sd-rust-exfat` is a separate opt-in extension selecting the shared Rust
partition/exFAT reader and pure-Rust SHA-256 for the same deterministic fixture.
It retains the transport's one-sector C bounce buffer and uses a 32768-byte
diagnostic client stack. MBR/superfloppy and bounded GPT discovery reuse the
shared partition parser; the chosen exFAT header/partition bounds and main boot
checksum must validate. No C/FatFs mount, file handle or write API is involved.
The file check covers every byte, full SHA-256, EOF and the same 10 seek cases.
One tick/16 KiB is deliberately yielded, so this is not a throughput benchmark.

The external media lease is checked before/after filesystem operations and
before publishing success, including cache/EOF/seek paths. Canceling mount or
read retains the outer block client; discard the interrupted volume/file, drain
`recover_pending`, and mount again. The host tests exercise this with a real
shared exFAT reader over synthetic sector data and pending transport reads.
Device runtime, physical removal and product executor/commit gates are recorded
separately; they are not established by the synthetic tests or a target build.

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
following ADR-008. There is no internal-RAM fallback: a profile that selects
it must initialize PSRAM for capability allocation, as the memory profile does,
or every allocation fails and the panic handler aborts. These buffers are
CPU-only; no DMA or cache coherency is claimed. No IDF profile selects
`idf-media-load` yet, and the allocator has not run on the device.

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


## `sd-rust-load` profile

The opt-in `sd-rust-load` variant (`CONFIG_RUZINA_SD_RUST_LOAD`, Rust
`idf-media-load`) runs the shared media load path on the read-only Rust SD
bridge. The client task, on a 49152-byte stack, does the following:

1. Mounts the exFAT volume.
2. Derives the volume identity as the native USB0 owner does.
3. Imports `PIONEER/rekordbox/export.pdb`.
4. Runs the load preflight (audio stat, ANLZ DAT/EXT) for every track.
5. Repeats steps 3 and 4 once a second.

Every SD write command stays denied. Rust allocations come from caps-allocated
PSRAM, and the profile initializes PSRAM like the memory profile: 80 MHz, boot
init, caps-only, no XiP. The client refuses to start if PSRAM is not
initialized. The CMake guard and the build tool reject the variant without
these settings, or together with the fixture run.

Telemetry lines are `rust_load pass=N event=E value=V stack_free=…
psram_free=… psram_min=…`. The events are:

| Event | Value |
|---|---|
| 1 | Partition first LBA |
| 2 | Catalog track count |
| 3 | Playlist nodes |
| 4 | `index << 8 \| outcome` per track; printed on pass 1, or when stale |
| 5 | Tracks loaded with analysis in this pass |
| 6 | Failure, `stage << 8 \| code` |

Track outcomes are 0 for analysis loaded, 1 for no analysis, 2 for a source
error and 3 for stale. Failure stages are 1 mount, 2 allocation, 3 import and
4 stale.

The page buffer and the import and preflight futures live in the PSRAM heap.
Passed by value, they made one poll frame 168 KiB and overflowed the task
stack on the board. The build tool rejects any Rust frame over 24 KiB
(`tools/stack_frames.py`).

This is a diagnostic, not a qualified product path. The stack-fixed image ran
on JC1060 with one real export (25 tracks): every track loaded analysis, PSRAM
stayed flat, and removal, reinsertion and cold return were clean. See the
[device run](../../docs/reviews/2026-10-31-legacy-sd-rust-load-profile.md#first-device-run-2026-10-31-owner-present).

## `sd-rust-load-display` profile

`sd-rust-load-display` (`CONFIG_RUZINA_LOAD_DISPLAY`) is the `sd-rust-load`
profile plus a status screen on the New_Panel. `display_touch.c` now exposes
`ruzina_panel_start()`, the same DSI, LDO3, reset, init-table and DPI bring-up
that the `display-touch` diagnostic uses. The panel starts with a dark frame
before the SD owner. The GT911 touch controller is polled through the shared `ruzina_touch_start()` and `ruzina_touch_poll()`, which the touch diagnostic
also uses; the profile still excludes that diagnostic.

`load_display.c` draws the screen with a 12x24 bitmap font: `font24.h`, a
subset (U+0020..U+017F) of Terminus Font under SIL OFL 1.1. See
`main/FONT_LICENSE.txt`; `tools/make_font.py` regenerates the subset. The screen
shows:
- the pass, track count, tracks with analysis and playlist count;
- free and minimum PSRAM, the client stack and the owner state;
- up to 34 tracks in two columns, as "artist - title". A colored mark shows
  each track's pass-1 outcome: green analysis, yellow none, red source error
  or stale, grey pending;
- a detail panel for the tapped track: BPM, key, duration, beat, hot-cue and
  memory-cue counts, and its PWAV preview drawn as a mirrored waveform.

A tap on a track row highlights it and calls the Rust
`ruzina_legacy_load_select`. At its next track boundary, the load task
preflights that track out of turn and calls `ruzina_bridge_load_detail`. That
call carries the catalog fields, the analysis counts and up to 400 preview
peaks, lent for the call only. C logs a `load_detail` line with an FNV digest of
the peaks and copies the detail for the screen. Each press is logged as
`load_touch`.

Data flow:
- The load telemetry callback and the new `ruzina_bridge_load_title` copy
  scalars and a bounded UTF-8 prefix into a shared status block, under a short
  critical section. Rust lends the title bytes only for the duration of the
  call.
- A priority-1 task on core 0 alone draws into the scanned-out framebuffer.
  It redraws only changed 24-pixel row bands and writes each band back from
  cache.

Expect tearing during a redraw. The CPU now writes to the active frame, which
the `display-touch` gate did not cover. Without a card, the screen shows the
owner's stopped state. On JC1060 with the 25-track export, the screen and
the load ran together across the boot, app restarts, removal, reinsertion and
a cold return. PSRAM was lower only by the framebuffer, and passes were about
2 % slower. See the [device run](../../docs/reviews/2026-10-31-legacy-load-display.md#device-run-2026-10-31-owner-present).
## `usb-host` profile (USB host enumeration diagnostic)

`usb-host` (`CONFIG_RUZINA_USB_HOST_ENUM`) is an isolated, flash-backed
diagnostic for the HS (UTMI) Type-C port. It has no SD, display or PSRAM, and
the CMake guard and its test enforce that.

It installs the vendored USB Host Library (`third_party/esp-usb-1.6.0`, see
`third_party/esp-usb-NOTICE.md`) and logs each attached device:
- `usb_attach`: address, speed, VID/PID, class, configuration, max power,
  manufacturer and product;
- every `usb_iad`, `usb_iface` and `usb_ep` descriptor;
- a `usb_config_walk` summary of the configuration descriptor.

Each detach is logged as `usb_detach`. The diagnostic claims no interface and
starts no transfer.

The board's VBUS is hard-wired to `USB5V_IN`. The topology and the test-safety
rules are in `docs/boards/JC1060_USB_TOPOLOGY.md`. The build tool checks two
things:
- this variant links the library and none of the SD or display sources;
- no other variant defines `usb_host_install`.
## `usb-midi` profile

`usb-midi` (`CONFIG_RUZINA_USB_HOST_MIDI`, Rust `idf-controller-midi`) extends
`usb-host`. It claims the first USB-MIDI streaming interface and keeps one
Bulk-IN transfer outstanding. Each payload is lent to the Rust semantic
controller session (`rust-core/src/controller_midi.rs`), which embeds the M2.5
golden DDJ-FLX4 S3CP profile.

Every delivered event is logged as `midi_event deck= control=Name(n) kind=
value= max=`, where kind is 1 pressed, 2 relative, 3 absolute, 4 pad, 5 deck
action or 6 beat-FX target. On detach, `usb_midi_stop` logs the totals.

On the transfer side:
- An IN error is retried from the client task after 100 ms, only while the
  device is still present.
- The session static is built at compile time, so it never lands on the 8 KiB
  client stack. The build tool rejects any Rust frame over 2 KiB in this
  variant.

Bulk-OUT carries a diagnostic LED output: a 1.5 s lamp test of every profile
output on claim, Play toggling its LED and the Cue LED following the hold. On JC1060 the FLX4's buttons, faders, crossfader
and jogs reached the session with 0 drops
([device run](../../docs/reviews/2026-10-31-legacy-usb-midi.md#device-run-2026-10-31-owner-present)).
## `deck-ui` profile

`deck-ui` is the one profile that combines owners: the Rust SD load, the
status screen with touch, and the USB host with FLX4 MIDI and LEDs. Its
defaults are `sd-rust-load`, `load-display` and `deck-ui`, and Rust builds
with `idf-media-load` and `idf-controller-midi` together.

Rust turns the semantic events into library actions
(`ruzina_bridge_midi_ui`):
- the browse encoder moves the screen's selection and requests the track's
  detail, exactly as a tap does;
- the browse press re-requests it;
- Load on deck 1 or 2 shows the selected track as `D1` or `D2` in the header.

The CMake guard allows the USB host beside SD and the display only in this
full combination. The build tool checks all three owners and limits the MIDI
exports to 2 KiB frames. See
[deck UI](../../docs/reviews/2026-10-31-legacy-deck-ui.md).
## `deck-audio` profile

`deck-audio` (`CONFIG_RUZINA_USB_HOST_UAC`, Rust `idf-controller-audio`) is
`deck-ui` plus the first USB audio. After the MIDI claim, Rust picks the
controller's playback format with `ruzina_uac::descriptor::select`. On the
FLX4 that is AudioStreaming interface 1, alternate 2: 4 channels, 16-bit,
48 kHz, 384 bytes per 1 ms.

C then claims that interface. It sends `SET_INTERFACE` and, when the
endpoint supports it, `SET_CUR` 48 kHz, with the request bytes built by
`ruzina_uac::stream::ControlRequest`. It keeps four isochronous OUT
transfers of six 1 ms packets queued on endpoint `0x01`. esp-usb fits at most
(64 − 3) high-speed microframes per transfer, so eight 1 ms packets do not
fit. Each completion is
refilled through `ruzina_legacy_uac_fill`, which uses `ruzina_uac`'s
`Cadence` and `pack`.

The source is a diagnostic tone, not the deck engine: 1 kHz at −24 dBFS on
the headphone pair (channels 3 and 4). It plays on the left while deck 1's
Play latch is on and on the right while deck 2's is. MAIN stays silent. The
log shows `usb_uac` (format and claim) and `usb_uac stream=`, then every 5 s
`usb_uac_stats`, and `usb_uac_stop` on detach.

## `deck-play` profile

`deck-play` (`CONFIG_RUZINA_DECK_PLAY`, Rust `idf-deck-play`) is `deck-audio`
with deck 1's track in place of the tone.

- **Load and decode.** The controller's Load on deck 1 hands the selected
  track to the SD load task. After its first pass, that task decodes the
  track's audio file (MP3, FLAC, WAV at 16, 24 or 32 bits or float, or AIFF; 88.2 and
  96 kHz halved, [WAV and AIFF](../../docs/reviews/2026-12-08-wav24-aiff.md)) with
  `ruzina-audio-runtime`'s
  `SourceDecoder`, into a 65536-frame PSRAM ring.
- **Playback.** The USB client task resamples the ring to 48 kHz with the
  product's `ResamplerState` and plays it on both headphone channels while
  deck 1's Play latch is on.
- **Controls.**
  - Cue pauses deck 1 and returns its track to the start.
  - The Headphone Level knob sets the gain, from −36 dBFS before it first
    moves up to −12 dBFS at full turn.
- **Status.** The screen's status line shows the codec and rate. The log adds
  `deck_play_stats` (played frames, underruns, buffered frames, rate) to the
  UAC statistics.
- **Stack.** The SD client task has 96 KiB here, because the MP3 decoder
  builds 24 KiB values on the stack. The build checks the deepest direct call
  chain under the load run (`load-run-stack.log`).

See [deck play](../../docs/reviews/2026-11-01-legacy-deck-play.md).

## `deck-mix` profile

`deck-mix` (`CONFIG_RUZINA_DECK_MIX`, Rust `idf-deck-mix`) plays both decks
and mixes them with the product's own render graph.

- **Decoding.** The SD load task decodes deck 1 and deck 2, each into its own
  PSRAM ring. Deck 2's decoder is allocated at its first Load.
- **Render.** On the USB client task, `ruzina-audio-runtime`'s
  `FixedRateRenderGraph` renders 128-frame blocks:
  - per-deck resampling to 48 kHz, with the Tempo fader as pitch;
  - trim, EQ and filter;
  - the channel faders, crossfader, master gain and the MAIN limiter;
  - the PFL and MAIN headphone mix.
- **Controls.** The FLX4's mixer controls drive `ruzina-mixer`'s
  `MixerState`, as on the native firmware.
- **Outputs.** MAIN goes to FLX4 channels 1/2 (the MASTER output), and the
  headphones to 3/4.
- **Safety.** Master Volume and Headphone Level start at a quarter until each
  knob moves, and the headphones keep a −12 dB ceiling.
- **Split mono.** HEADPHONES SPLIT on the Settings page (or the Web Remote's SETUP)
  puts the master in mono on the left and the cue in mono on the right; the MIX knob
  then does nothing ([split mono](../../docs/reviews/2026-12-08-cue-split.md)).
- **Telemetry.** The log adds `deck_mix_stats` with underruns and buffered
  frames per deck, limited MAIN samples and `fill_max_us`.
- **Stack.** The build checks the call chain under the UAC fill against the
  8 KiB USB client task (`uac-fill-stack.log`).

See [deck mix](../../docs/reviews/2026-11-01-legacy-deck-mix.md).

## `deck-engine` profile

`deck-engine` (`CONFIG_RUZINA_DECK_ENGINE`, Rust `idf-deck-engine`) is
`deck-mix` with the product deck engine, `ruzina-deck`'s `DeckProductState`,
in charge of transport.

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

## UAC fill-phase diagnostics (`deck-mix` / `deck-engine`)

For the later OFF-by-default substage/scheduler diagnostic, use
`build_legacy.py --variant deck-engine --uac-profile` (PowerShell wrapper:
`-Variant deck-engine -UacProfile`). It selects Rust `idf-uac-profile` and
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
