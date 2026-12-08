# Native firmware plan and next steps

Updated: 2026-10-30, with a backend note on 2026-11-21 (brought up to date 2026-12-07). This page is the plan for the
native `esp-hal` firmware (`apps/m1-firmware`, silicon rev 302 and up) and the shared host
crates. The first JC1060 reports incompatible v1.3 silicon on COM3;
see the [arrival/ESP-IDF assessment](boards/JC1060_ARRIVAL_2026-10-30.md).
Native v3.2 policy remains unchanged. See the authoritative [status matrix](DEVELOPMENT_STATUS.md)
and [review fix execution log](reviews/2026-10-27-astra-implementation-log.md).
Compilation, host behavior and physical acceptance remain distinct.

**Two backends.** Where this page says a target adapter, driver or physical sink is
missing, that holds for the native backend. The JC1060 rev103 legacy path
([`firmware-idf/legacy-jc1060`](../firmware-idf/legacy-jc1060), ESP-IDF 6.1) already has,
with device evidence on the [status page](DEVELOPMENT_STATUS.md#what-runs-on-the-board):
- Wi-Fi through the ESP32-C6 over ESP-Hosted (`ruzina_wifi_start` in `main/probe.c`) and
  the Web Remote over `ruzina-web`;
- settings kept on flash (`ruzina_legacy_settings_service`, RP-11's `ruzina-settings`
  record);
- each deck's cover on the Slint screen (RP-07);
- Rekordbox exports read from two exFAT USB sticks (USB 1 and USB 2), each deck playing
  from its own track's stick (`rust-core/src/idf_media_bridge/sticks.rs`);
- own Hot Cues in a flash journal, written by the client task
  (`rust-core/src/idf_media_bridge/sticks.rs`);
- FLX4 audio: MAIN on channels 1/2 and the headphones on 3/4
  (`rust-core/src/controller_audio.rs`); the Inpulse 500's, the S2 MK3's and the
  DDJ-SB3's audio is written and host-tested but has not played on the board;
- signed firmware updates from the Web Remote into two app slots with rollback
  (`rust-core/src/deck_ota.rs`, `main/ota_slot.c`, `tools/ota_bundle.py`; RP-13's
  `ruzina-ota`), since 2026-11-25.

Open on both backends: pull OTA and TLS, writable media (profile uploads to a card or
stick), an external DAC on MAIN, and the JC8012. The native backend also lacks the OTA
slot/trust adapter.

For continuation by another agent, read the [handoff](HANDOFF.md) first. It
records the exact branch/worktree, source pins, next batches, constraints and
verification boundaries. RP-01..08, RP-11 and RP-15/18 are host-implemented
(RP-07 cover display in the simulator only; RP-11 settings without a target
flash owner); RP-12 and RP-13 have host contracts with fake transports and
slots. The simulator has an HTTP server and Web Remote page for status,
controls and library loads, plus profile/config uploads and diagnostic snapshots.
OTA upload is unavailable (503) in the demo Session without an explicit trust/slot
adapter; HTTP-to-OTA composition is covered with the synthetic A/B device model.
On the native backend there is no C6 driver, TLS or target flash adapter. The host
parts of RP-09/10/14/16/17 exist (UAC, USB roles, MAIN change, headphone
packing, MT regression; no USB adapter or board budgets). The remaining work
includes HTTP-to-owner integrations, fixture expansion, board qualification
and adapters. This is not complete M2.5 parity.

## Implemented software

The shared crates and simulator cover semantic two-deck control, data-driven
controller profiles, durable Hot Cue record/journal policy, loops/Beat Jump/Sync,
Rekordbox PDB/DAT/EXT analysis, bounded WAV/MP3/FLAC source decoding, PCM history,
scratch/Master Tempo, mixer/FX, separate MAIN/headphone routing and output
completion. Host failure tests cover media replacement/removal, stale completions,
backpressure, source errors and persistence containment.

The Slint simulator provides interactive decks, Library, Hot Cues, session
settings, mixer/PFL/FX and health/analysis views, with the Ruzina emblem as the
fallback cover and the M2.5 idle screensaver (2 min, playback inhibits, the
waking input reaches no deck) showing the owner-supplied branding. Its media,
timing and audio environment are simulated. The reference output sink does not establish physical
I2S/UAC timing or listening acceptance.

Optional APTA conversion/worker/service/lifecycle logic is adopted selectively.
It has bounded banks and generation-safe publication, stopped-deck scheduling
and captured state/reason diagnostics. The original integration branch is still
unmerged. APTA remains OFF on Guition and outside default dependency graphs.

## M2.5 functional baseline and next software batches

The original foundation was M2.2. Released M2.5 at `20f1c3f0` is now the
functional reference; later shared-P4 beta/master fixes are evaluated separately.
The [pinned parity audit](M2_5_PARITY_PLAN.md) records implementation evidence,
RP-01..20 tasks, requirement mappings and acceptance for each batch:

1. **RP-01/02 (host-implemented):** PDB title index correction, independent
   import fixtures and end-to-end S3CP v2/v3/v4 compatibility, including bounded
   output initialization and the M2.5 Smart CFX/FILTER_ALWAYS channel-filter
   gate. Firmware wiring is compile-only. The upload transaction and its Web admission
   are host-implemented and called by the simulator HTTP adapter over RAM
   storage; the target SD write adapter remains open.
2. **RP-03/04/05/15/18:** CUE hold-preview/PLAY commit and explicit VINYL/CDJ
   (RP-03 host-implemented, including the B13a tempo nudge and paused scrub), shared load
   admission (RP-04 host-implemented: default-on LOAD LOCK verdict, single-flight
   permits and PLAY-vs-LOAD fencing before audio replacement), loop/memory/source
   cue behavior (RP-05 host-implemented, with the M2.5 MEMORY list in the simulator),
   reconnect fencing (RP-15 host-implemented) and PDB row/EXT cue/loop-range
   edges (RP-18 host-implemented; remote CUE tap waits for the Web Remote).
3. **RP-06/07/08:** ordered playlist hierarchy (RP-06 host-implemented, with a
   simulator PLAYLISTS/BACK tree view), artwork/PWV4 (RP-07 host-implemented: PWV4 and
   memory-cue markers, artwork references, bounded baseline JPEG decoder and
   cover/logo in the simulator deck; target display open) and cold MP3
   seek/duration (RP-08 host-implemented: bounded frame
   index, exact indexed cold seeks, scanned untagged duration), preserving
   existing sample-exact decoder behavior.
4. **RP-11/12/13:** durable settings (RP-11 host-implemented in
   `ruzina-settings`: versioned A/B records, durable-before-publish owner,
   explicit M2.5 import), C6/Web contracts (RP-12 host contracts in
   `ruzina-web` with a fake transport) and signed OTA/readiness state
   machines (RP-13 host contracts in `ruzina-ota`: signed `.ddjota`,
   strict channel document, verify-before-erase/switch install, pending
   candidate confirm/rollback) with host fault injection before physical
   activation.
5. **RP-09/10/14/16/17:** UAC descriptors/packets/clocks, board-owned USB roles,
   MAIN switching, headphone gain ownership and bounded cache/diagnostic behavior
   (host contracts in `ruzina-uac`, `main_change`, board `usb` roles and
   service `resources`, plus the MT starvation regression and the exact-phase
   48 to 44.1 kHz converter; physical streams and board budgets remain open).

The first four batches and host portions of the fifth can proceed before board
arrival. Current host coverage does not close these newly identified gaps.
RP-19 extra-controller/absolute-PFL work and RP-20 Pro DJ Link are optional;
native APTA, recorder and disabled donor UI are not added to R1 by inference.

## Prepared Guition work

- Separate board profiles, scheduler-only BSPs and chip minimum 302.
- Immutable boot/service records over native USB Serial/JTAG.
- Separate basic, flash RDID, PSRAM and combined-memory package variants.
- Raw capture/ingestion with identity, capacity and failed-probe checks.
- Inactive panel/touch adapter contracts and source fingerprints for both models.

PSRAM scratch success covers only the 64 KiB CPU-cached span at 80 MHz. Physical
size/retention, cache maintenance, DMA and production clocks remain unqualified.
Panel tables and touch payloads are not included or selected for an arriving unit.

## Board arrival sequence

1. Record model/unit/PCB/panel markings and observed silicon/flash/PSRAM identity.
2. Capture factory logs, verify a factory backup and establish ROM recovery.
3. Select a board-specific programming procedure, boot the minimal Rust image,
   and retain exact programming/readback/image/log evidence.
4. Qualify flash and PSRAM probes, then actual memory/allocator/cache ownership.
5. Implement/qualify display, backlight and touch per exact panel/unit.
6. Qualify SD power/media lifecycle and USB data/power/backfeed before peripherals.
7. Connect the shared product owners and qualify controller MIDI/UAC and stereo
   MAIN DAC routing, headphones, latency, listening and sustained load.

Both models require their own results. JC1060 touch reset/interrupt mapping,
JC8012 GSL3680 payload provisioning, USB-FS package mapping and shared host-power
policy remain explicit board questions. See the [matrix](boards/GUITION_HARDWARE_MATRIX_2026-10-20.md).

## Further software and release work

On the native backend, target adapters for settings persistence, transactional writable
media workflows, signed A/B OTA/rollback/readiness, C6 transport/networking and Web
Remote are unfinished; their RP-11/12/13 rules exist only as host contracts there.
Physical audio sinks and controller-specific headphone channel maps are not
implemented/qualified there. The rev103 legacy path has the settings, C6 and Web Remote
adapters, the FLX4 channel map and local signed OTA with rollback (see **Two backends**
above); writable media, pull OTA and TLS are open on it too. Musical analysis accuracy, device performance,
sanitizer/fuzz campaigns and long-duration physical soak are separate gates.

The Rust product is named **Ruzina**; Pajoniiir remains the C donor's name.
The [handoff](HANDOFF.md) records the decisions on persisted and wire names.

The only deployed-board targets are the two Guition models. `integration-check`
exists solely to type-check reusable owner combinations; it acquires no board
resources or product tasks. No Guition runtime feature is inferred from it.

See [architecture](M1_RUST_ARCHITECTURE.md), [requirements](M1_RUST_PRODUCT_REQUIREMENTS.md),
[first boot](boards/GUITION_FIRST_BOOT_2026-10-20.md) and [validation](VALIDATION.md).
