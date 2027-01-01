# Third-party code and fonts

Ruzina's own code is under the [GNU GPL, version 3](LICENSE) (`GPL-3.0-only`). The parts
below keep their own licences, all of which allow use in a GPL-3.0 program.

| Part | Licence | Text |
|---|---|---|
| [Pajoniiir](https://github.com/dvucinozd/Pajoniiir), the C firmware Ruzina started from | MIT | [Pajoniiir-MIT.txt](LICENSES/Pajoniiir-MIT.txt) |
| [Slint](https://slint.dev/) 1.18.1, the deck screen's toolkit | GPL-3.0-only (one of its three licences, the one Ruzina uses it under) | [GPL-3.0-only.txt](firmware-idf/legacy-jc1060/third_party/i-slint-renderer-software-1.18.1/LICENSES/GPL-3.0-only.txt), [changes](firmware-idf/legacy-jc1060/third_party/slint-renderer-NOTICE.md) |
| [ESP-IDF](https://github.com/espressif/esp-idf) 6.1.1 and the components in it | Apache-2.0; components have their own (FreeRTOS MIT, lwIP BSD) | [ESP-IDF's list](https://docs.espressif.com/projects/esp-idf/en/latest/esp32p4/COPYRIGHT.html) |
| ESP-Hosted 2.12.11 | Apache-2.0; protobuf-c BSD-2-Clause | [LICENSE](firmware-idf/legacy-jc1060/third_party/esp-hosted-2.12.11/esp_hosted/LICENSE), [notice](firmware-idf/legacy-jc1060/third_party/esp-hosted-NOTICE.md) |
| ESP-Hosted slave 2.12.11, the Wi-Fi chip's own firmware, which the deck's image carries | Apache-2.0, with Espressif's Wi-Fi libraries in binary form; FreeRTOS MIT, lwIP and wpa_supplicant BSD, protobuf-c BSD-2-Clause | [notice](firmware-idf/legacy-jc1060/c6/NOTICE.md) |
| esp-usb 1.6.0, with changes | Apache-2.0 | [LICENSE](firmware-idf/legacy-jc1060/third_party/esp-usb-1.6.0/usb/LICENSE), [changes](firmware-idf/legacy-jc1060/third_party/esp-usb-NOTICE.md) |
| Guition's panel start-up table | Apache-2.0 | [licence](firmware-idf/legacy-jc1060/third_party/Guition-BSP-Apache-2.0.txt), [notice](firmware-idf/legacy-jc1060/third_party/NOTICE.md) |
| nanomp3-core 0.2.0 | MIT or Apache-2.0 | [MIT](firmware-idf/legacy-jc1060/third_party/nanomp3-core-0.2.0/LICENSE-MIT), [Apache-2.0](firmware-idf/legacy-jc1060/third_party/nanomp3-core-0.2.0/LICENSE-APACHE) |
| nanoaudio-mp3 0.1.1 | MIT | [LICENSE](firmware-idf/legacy-jc1060/third_party/nanoaudio-mp3-0.1.1/LICENSE) |
| Terminus Font, the start-up text | SIL OFL 1.1 | [FONT_LICENSE.txt](firmware-idf/legacy-jc1060/main/FONT_LICENSE.txt) |
| [DejaVu Sans](firmware-idf/legacy-jc1060/rust-core/ui/fonts), regular and bold, the deck screen's text | Bitstream Vera licence | [DejaVu-fonts.txt](LICENSES/DejaVu-fonts.txt) |
| [esptool-js](https://github.com/espressif/esptool-js) 0.7.1, the website's installer | Apache-2.0 | [LICENSE](site/vendor/esptool-js-LICENSE.txt) |
| Other Rust packages | MIT, Apache-2.0, BSD, Zlib, ISC, Unicode-3.0 and similar | Named with their versions in the [firmware's](firmware-idf/legacy-jc1060/rust-core/Cargo.lock) and the [workspace's](firmware-rust/Cargo.lock) lock files |

A new dependency's licence must allow GPL-3.0 use too; add it here if its code or font
ends up in the firmware.
