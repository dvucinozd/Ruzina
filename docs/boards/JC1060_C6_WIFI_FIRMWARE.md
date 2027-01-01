# JC1060: updating the Wi-Fi chip's firmware

The JC1060 has a second chip for Wi-Fi, an ESP32-C6, with firmware of its own. Ruzina is
built for **ESP-Hosted 2.12.11** on it. Boards come from the factory with an older one
(2.3.2 on the owner's).

There are two ways to bring it up to date:

- **The deck does it itself**, in every release after 0.1.0-beta.3: [below](#the-decks-own-update).
  Nothing to do but wait.
- **By hand**, with an Arduino sketch and a computer: [the steps](#do-you-need-the-sketch).
  For 0.1.0-beta.3 and older, which do not change the C6, or if the deck's own update fails.

Neither has updated a C6 yet. The first image with the deck's own update, s328, runs on the
owner's board since 2027-01-01, but that C6 already had 2.12.11, so there was nothing to do.

## The deck's own update

Ruzina carries the C6's firmware inside its own. At start, before its network comes up, it
asks the C6 for its version. If that is older than 2.12.11:

1. The screen shows **UPDATING WI-FI CHIP**. Keep the deck switched on. The decks do not play
   meanwhile.
2. The deck restarts by itself, and its network comes up with the new firmware.

LAST RESTART in SETTINGS then says `RESTART for the updated Wi-Fi chip`. If it says
`RESTART, Wi-Fi chip not updated`, the C6 refused a step. The deck does not try again until
it is next started, so switch it off and on.

It needs no internet, computer or second cable, and it leaves the same version or a newer one
alone.

- **If the power goes during it,** the C6 starts its old firmware: the new one goes to its
  other slot, and the C6 changes over only once all of it is in and passes its own check.
- **After an update from the Web Remote,** the deck first keeps its own new firmware. The
  C6's turn comes at the start after that.
- **What is not known:** whether the factory's 2.3.2 works with it on the board. Espressif's
  source has the same update commands, with the same numbers, in 2.0.17 and in 2.12.11, and
  the smaller slots of 2.0.17 still hold the new firmware. The sources of 2.3.2 itself were
  not found.

The file and its licences: [notice](../../firmware-idf/legacy-jc1060/c6/NOTICE.md).

## Do you need the sketch?

**Not yet tried as written.** The owner's C6 went from 2.3.2 to 2.12.11 on 2026-11-27,
through an Arduino program on the ESP32-P4 that was not recorded. The sketch here does the
same job from the same Espressif file. It has passed a compiler check only, and has not run on a board.

- **A factory board and 0.1.0-beta.3 or older:** yes, do this before you install Ruzina. Whether Ruzina's Wi-Fi works
  with the factory's 2.3.2 is not known. Without Wi-Fi the deck has no Web Remote and no
  updates over the air.
- **A deck whose Web Remote already opens:** no.
- **A deck that runs Ruzina without Wi-Fi:** yes, if its own update did not help. This replaces Ruzina on the board, so
  install it again afterwards. The network's password can go back to the default.

## What you need

- A computer with the [Arduino IDE](https://www.arduino.cc/en/software) and a USB-C data cable.
- In its Boards Manager, **esp32 by Espressif Systems, version 3.3.11**. Later 4.x versions
  are built on another ESP-IDF and are not checked here.
- A 2.4 GHz Wi-Fi network with internet.
- The sketch [`tools/c6_update/c6_update.ino`](../../tools/c6_update/c6_update.ino).

## Steps

1. **Take everything off the board:** no 5 V on CN2, no controller, no hub. The computer
   powers the board, and two supplies at once would be shorted together.
2. Connect the computer to the USB-C port marked **Full Speed**. If the computer does not
   find the board, unplug it, hold **BOOT**, plug it in and let go.
3. **Save a backup** of the board's flash on the
   [installer page](https://ruzina.top/install.html), then close that page so that it lets go
   of the port. The backup holds the main chip's firmware. It does not hold the C6's, and
   this guide has no way back to the C6's old version.
4. Open the sketch and write your network's name and password at its top.
5. Set these in the **Tools** menu:

   | Setting | Value |
   |---|---|
   | Board | ESP32P4 Dev Module |
   | Chip Variant | Before v3.00 |
   | USB Mode | Hardware CDC and JTAG |
   | USB CDC On Boot | Enabled |
   | Partition Scheme | Huge APP (3MB No OTA/1MB SPIFFS) |
   | Erase All Flash Before Sketch Upload | Disabled |

6. Upload it and open the Serial Monitor at 115200. If nothing appears, press **RESET**.
7. Leave the cable in until it ends. It prints the C6's version, joins the network, sends
   the firmware, restarts and reads the version again.

   | Last line | Meaning |
   |---|---|
   | `DONE: the C6 is up to date. Install Ruzina now.` | The C6 runs 2.12.11 |
   | `NOT UPDATED: …` | The line above says why; the new firmware was not started. Press RESET to try again |
   | Only dots after `Joining the network` | The name or password is wrong, or the network is 5 GHz only |

8. Install Ruzina from the [installer page](https://ruzina.top/install.html). The backup from
   step 3 is the one to keep: a new one would hold this sketch.

## What the sketch does

- **Bus:** the Arduino core's ESP32-P4 board uses the same pins to the C6 as the JC1060:
  CLK 18, CMD 19, D0 to D3 on 14 to 17, reset 54
  ([C6 link](../reviews/2026-11-14-c6-link-probe.md)).
- **File:** `https://espressif.github.io/arduino-esp32/hosted/esp32c6-v2.12.11.bin`,
  Espressif's own build, 1 226 800 bytes. Its header names an ESP32-C6, the project
  `network_adapter` and version 2.12.11 (read on 2027-01-01).
- **Check:** the C6 is told to start the new firmware only when the SHA-256 of all it was sent is
  `5b05e1530e122881ffeeea3ce2e930963cef6fcc79f930cf0994bf9cb9d709cb`.

On a board with a serial log, Ruzina prints the C6's version at start:
`wifi c6_firmware=2.12.11`.
