# Ruzina Rust workspace

The shared Rust crates of the deck: semantic controls, controller profiles, decks, media
identity and file systems, Rekordbox analysis, bounded decoding, render and FX, USB audio,
the mixer, settings, the Web Remote, OTA and the APTA adapter. The ESP-IDF deck
([`firmware-idf/legacy-jc1060/rust-core`](../firmware-idf/legacy-jc1060/rust-core)) links
them by path. The native `esp-hal` firmware and the desktop simulator, in
[ruzina-apta](https://github.com/dvucinozd/ruzina-apta), take them by git, pinned to one Ruzina commit.

Released M2.5 is the functional reference. The controller-profile parser reads S3CP
format versions v2, v3 and v4; how many controllers and profiles are qualified on a board
is a separate question (the JC1060 runs the DDJ-FLX4, the S2 MK3 and the Inpulse 500). See the
[parity plan](../docs/M2_5_PARITY_PLAN.md) for transport/library features and unfinished
services; existing host-tested foundations do not establish complete release parity.

## Boundaries

- Product crates own semantic controls, controller profiles, decks, media identity,
  Rekordbox analysis, bounded decoding/render/FX and headphone routing. None of them
  takes board resources.
- Optional `ruzina-apta-adapter` converts native analysis behind neutral
  ownership/publication contracts. It is excluded from default product graphs; its tests
  with the native firmware's product runtime are in ruzina-apta.

## Toolchain and checks

Pinned Rust 1.95.0, recorded in the manifests and the committed lockfile. From this
directory:

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked -p ruzina-apta-adapter --all-features --release
python3 tools/check_docs.py
```

## Current scope

WAV, AIFF/AIFC, MP3 and FLAC sources feed the same bounded PCM/history/render path. Loops, scratch,
Master Tempo, FX, PFL and output completion are host tested. The JC1060 streams UAC to
the FLX4 on the ESP-IDF path, with listening checks; see the
[status page](../docs/DEVELOPMENT_STATUS.md). Headphones always use the controller's UAC
channels; on the ESP-IDF deck MAIN can go to an external DAC instead.

See the [status page](../docs/DEVELOPMENT_STATUS.md) and [validation](../docs/VALIDATION.md).
