# The Wi-Fi chip's firmware

`esp32c6.bin.zz` is Espressif's ESP-Hosted slave 2.12.11 for the ESP32-C6, unchanged,
packed with zlib by [pack_c6.py](../tools/pack_c6.py). The deck's firmware carries it and
writes it to the board's ESP32-C6 when that one has an older version
([c6_update.h](../main/c6_update.h)).

- Source: `https://espressif.github.io/arduino-esp32/hosted/esp32c6-v2.12.11.bin`, the
  file Arduino's own C6 update uses, downloaded 2027-01-01
- Size: 1226800 bytes, packed 713805
- SHA-256: `5b05e1530e122881ffeeea3ce2e930963cef6fcc79f930cf0994bf9cb9d709cb`
- Built by Espressif on 2026-07-20 with ESP-IDF v5.5.5, project `network_adapter`
- Source code: [esp-hosted-mcu](https://github.com/espressif/esp-hosted-mcu), `slave/`,
  and ESP-IDF v5.5.5

It is a separate program for another chip; the deck's firmware only stores and sends it.

Licences: ESP-Hosted and ESP-IDF are Apache-2.0, and so are Espressif's Wi-Fi libraries in
it, which come without source code. The components in ESP-IDF have their own licences
(FreeRTOS MIT, lwIP BSD, wpa_supplicant BSD;
[the list](https://docs.espressif.com/projects/esp-idf/en/v5.5.5/esp32c6/COPYRIGHT.html)),
and protobuf-c is BSD-2-Clause. The Apache-2.0 text is in
[ESP-Hosted's LICENSE](../third_party/esp-hosted-2.12.11/esp_hosted/LICENSE).

A new version goes in together with the same version of the ESP-Hosted host in
`third_party/`: `pack_c6.py` refuses any other.
