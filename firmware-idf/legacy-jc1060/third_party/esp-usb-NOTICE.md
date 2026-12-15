# Vendored USB Host Library (`espressif/usb` 1.6.0)

`esp-usb-1.6.0/usb/` holds all 28 files of the Espressif component registry
archive `espressif__usb-v1.6.0.zip`, unmodified except for two changes, in
`src/ext_port.c` and `src/hcd_dwc.c` (see below). The archive was downloaded on
2026-10-31 with the owner's approval from
`https://components-file.espressif.com/components/espressif/usb/1.6.0/`.

- Archive SHA-256: `dad8417428e553efbd886dad0397b84069352114c8eb21c102eb19b3ee26e4d7`
  (162303 bytes)
- Registry `component_hash`: `99eee72ea224d9117d4c342442717a1f20bf8112e2ab5d7d7038b827874f4c92`
- Upstream: `github.com/espressif/esp-usb`, path `host/usb`, commit
  `630f1c4e61f71d62bb57ff1b840931da24c3329f`
- License: Apache-2.0 (the `LICENSE` file and SPDX headers in every source)
- Manifest: `idf >=5.5.3`. The pinned IDF here is 6.1.0.

Review notes:
- The build script only registers sources. It has no downloads, external
  processes or install hooks.
- No source registers a startup hook (`ESP_SYSTEM_INIT_FN` or a constructor),
  so profiles that do not call the library link none of it.
- For IDF 6.x it uses the in-tree `esp_hal_usb` and `esp_hw_support` USB PHY
  driver, which has no ESP32-P4 revision gate.

The project lists this directory in `EXTRA_COMPONENT_DIRS`. Only the USB host
diagnostic requires it. `.gitattributes` keeps the files byte-identical, and
the build manifest hashes them with the other sources. There is no managed or
wildcard registry dependency.

## The changes

### A stale port change on recycle

`src/ext_port.c`, `handle_recycle()`, under a `Ruzina (JC1060 deck)` comment: a
port whose status is outdated (a SetPortFeature or ClearPortFeature is still in
flight) is left to the status that follows, as a port with `status_lock`
already was, unless the port is gone. Before it, a stick pulled out of the hub
during a port reset could reach the recycle while the cleared C_CONNECTION
change was still in the cached `wPortChange`, and the assert after it
(`ext_port.c:790` in 1.6.0) restarted the deck (s293, 2026-12-13). The same
assert is reported upstream in a fork, tyeth-ai-assisted/esp-usb#3; Espressif
had no fix by 2026-12-13.

- Upstream `src/ext_port.c` SHA-256:
  `0760b3c8ef14813db621b66c19d27caea5391793c592ca480b6ce18121797736`
- To move to a newer esp-usb, check whether its `handle_recycle()` still
  asserts on a stale change, and carry the change over if it does.

### Each root port's FIFO split

`src/hcd_dwc.c`, under `Ruzina (JC1060 deck)` comments: a weak
`ruzina_usb_port_fifo()` that chooses nothing, and a call to it in
`hcd_port_init()` right after the split from the Kconfig bias. When it returns
true, its RX, non-periodic and periodic TX line counts replace that split for
the port. esp-usb ignores `fifo_settings_custom` once it installs on more than
one port, and the P4's HS and FS controllers have FIFOs of different sizes. The
deck's `--fs-host` image installs on both (`main/usb_host_enum.c`) and defines
the hook (`main/usb_fifo.h`): on HS the split it already gave as a custom FIFO,
and on FS room for one 540-byte isochronous packet. Every other image leaves the
weak default, so its split is as before.

- Upstream `src/hcd_dwc.c` SHA-256:
  `f7be5cff2be70176baab93e1b4e643e1d5bd3cd56383f01cc79392c76c5adc15`
- To move to a newer esp-usb, check whether it accepts a FIFO split per port
  on a dual install; carry the hook over if it does not.
