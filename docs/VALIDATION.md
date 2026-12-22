# Validation scope

Host and compile evidence is separate from physical qualification. Every result
belongs to its exact source tree, feature set, toolchain and image. A skipped,
unstarted or waived check is not PASS.

The functional corpus now targets released M2.5. The [parity audit](M2_5_PARITY_PLAN.md)
records the pinned donor/Rust sources, existing 315-test focused run and open
RP-01..20 work. Existing regression success is not a differential parity result.
Each batch must add independent donor-behavior fixtures and failure cases before
its gap can be closed. New shared-P4 beta/master repairs retain separate source
provenance and do not inherit stable M2.5 or other-board hardware acceptance.

## Repeatable checks

From `firmware-rust`:

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked -p ruzina-apta-adapter --all-features --release
node --test crates/ruzina-web/web/tests/app.test.cjs
python3 tools/check_docs.py
```

From the repository root, the legacy path's tool and C harness tests (on Linux or WSL, with
a C compiler) and the check of the vendored sources:

```sh
python3 -m unittest discover -s firmware-idf/legacy-jc1060/tools/tests -v
python3 tools/source_budget/verify_vendor.py
```

The native firmware, the desktop simulator, its UI goldens and the APTA stress campaign
moved to [ruzina-apta](https://github.com/dvucinozd/ruzina-apta) on 2026-12-11, with their
checks.

A real Rekordbox export is compared from a read-only copy of its `PIONEER`
folder, never the stick itself and never committed. The firmware import is
replayed over `export.pdb` (TSV of tracks, playlists and entries), and each
track's analysis over its DAT and EXT:

```sh
cargo run --locked -p ruzina-rekordbox --example export_inspect -- /copy/PIONEER/rekordbox/export.pdb
cargo run --locked -p ruzina-rekordbox --example analysis_inspect -- ANLZ0000.DAT ANLZ0000.EXT
```

Diff the output against a dump made with the pinned donor `rekordbox_pdb.c` and
`rekordbox_anlz.c`; see the 2026-10-24 result in the [handoff](HANDOFF.md).

In ruzina-apta, [P4 CI](https://github.com/dvucinozd/ruzina-apta/blob/main/.github/workflows/rust-esp32p4.yml) lists the complete current
compile/link matrix and independent Guition package variants. Its integration
configurations only compile owner modules; they do not establish a product
runtime or hardware task wiring. Here, [Host CI](../.github/workflows/rust-host.yml)
runs the shared crates' checks above. Inspect exact run annotations if hosted jobs
do not start; account billing/spending errors are infrastructure failures.
[Legacy CI](../.github/workflows/legacy-idf.yml) builds the JC1060 rev103 ESP-IDF 6.1.1
images, `deck-engine` with the Slint screen and the USB stick among them, and runs the
legacy Rust core's host tests and the C test harnesses. It builds only; it does not
qualify an image.

## Evidence retention

Keep generated captures, packages and campaign outputs outside source control
or in CI artifacts. Package manifests bind source/compiler/environment, image ID,
ELF/archive hashes and raw logs. Unit records preserve failure/partial data and
stay NOT_QUALIFIED until the separate physical procedure is reviewed.

Validation history remains available in Git. Current raw validation records and
the pre-cleanup archive are retained outside the checkout, including complete
source/ref snapshots and exact SHA-256 manifests. Build products are not binary
releases and no board was flashed during software preparation or cleanup.

## Physical evidence by board and path

- **JC1060 rev103, ESP-IDF 6.1.1 legacy path** (the owner's unit, v1.3): boot and recovery,
  flash and PSRAM, display and touch, SD and two USB sticks, FLX4 MIDI and UAC audio, the
  Wi-Fi Web Remote, signed updates with rollback, the RTC, listening checks, long
  soaks, MAIN on an external DAC, power on CN2 and the FLX4 on the FS port have device
  evidence. The
  [status matrix](DEVELOPMENT_STATUS.md#what-runs-on-the-board) lists each feature with its
  dated review, and each review names its image and its kind of evidence (log and
  counters, the owner's observation, or both). Still open there: a headphone
  DAC, other controllers than the FLX4, and the items under
  [Open](DEVELOPMENT_STATUS.md#open).
- **JC1060 rev302+ on the native `esp-hal` path, and the JC8012:** still NOT RUN:
  physical first boot/recovery, factory backup/readback, flash/PSRAM probes,
  display/touch, USB/SD power and reconnect behavior, audio/UAC/DAC clocks, latency,
  listening and soak. The rev103 results do not qualify either; each board needs its own
  qualification.
