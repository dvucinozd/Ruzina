# Release 1.0: what has to be true

Written 2027-01-01. This is the gate for **Ruzina 1.0 on the Guition JC1060P470C_I_W_Y with
ESP32-P4 silicon 1.3**, the ESP-IDF firmware in
[`firmware-idf/legacy-jc1060`](../firmware-idf/legacy-jc1060/README.md).

The [R1 gate](M1_RUST_PRODUCT_REQUIREMENTS.md#11-r1-release-gate) is a different one. It asks
for a native `esp-hal` firmware with no ESP-IDF on silicon 3.2 or newer, which lives in
[ruzina-apta](https://github.com/dvucinozd/ruzina-apta). This product cannot meet it and does
not claim to.

**1.0 means:** someone who is not the developer can put Ruzina on a factory board, play a whole
evening with a DDJ-FLX4 and two sticks, and update it later, with the published instructions
alone.

## Required

States: **Done** has evidence on the board. **Repeat** was done on an earlier image and is
done again on the release candidate. **Open** has never been done.

| # | Condition | State |
|---|---|---|
| 1 | **First installation.** A board with its factory firmware is backed up and installed from [ruzina.top](https://ruzina.top/install.html) with the published release. It starts, reads a stick and plays | Open: the page has only run against a simulated chip |
| 2 | **Way back.** That backup, written back, starts the factory firmware again | Open |
| 3 | **Wi-Fi on a factory board.** The deck [updates the C6 itself](boards/JC1060_C6_WIFI_FIRMWARE.md#the-decks-own-update) from the factory's 2.3.2. Then the Web Remote opens on a phone | Open: the update has run on the PC only. On the owner's board s328 had nothing to update |
| 4 | **A whole set.** At least 2 hours of real mixing by the owner in the [final layout](boards/JC1060_USB_TOPOLOGY.md): power on CN2, the FLX4 on FS, two sticks on the hub; with Master Tempo, scratching, loops and FX. No audible fault, no restart (LAST RESTART unchanged), and 0 underruns on both decks in SETTINGS | Open: the long soaks were 35 to 45 minutes, scripted, with nobody listening |
| 5 | **Badly seated stick.** It no longer stops the hub, or the screen or the manual tells the player what happened and what to do | Open: it stops the hub until a restart |
| 6 | **Plugging while playing.** The FLX4 and a stick are pulled out and put back while the other deck plays | Repeat: done on s319 |
| 7 | **Update.** The candidate is installed over the previous release from the Web Remote, and is still there after the deck is switched off and on | Repeat: done on 0.1.0-beta.3 |
| 8 | **Rollback.** A new image that does not come up gives way to the one before it | Done on s210 to s213; repeat only if the boot or update code changes |
| 9 | **Controllers.** The manual and the website call a controller working only if it has played on this board | Done for the FLX4, S2 MK3 and Inpulse 500; the others are marked as not tried |
| 10 | **No known serious fault:** nothing open that stops the sound, restarts the deck, or loses Hot Cues or settings in normal use | Repeat: number 5 is the only one known |
| 11 | **Checks.** CI is green on the tagged commit, and the legacy Python tool tests pass | Each release |
| 12 | **Signing key.** A second, offline copy of the update key exists. Decks take updates signed with that key only | The owner confirms |
| 13 | **Documents.** README, manual, website and release notes describe the candidate and its limits below | Each release |

## Accepted limits, named in the release notes

- **Sound stops during a firmware update.** Updates are made at home with both decks stopped.
- **The Wi-Fi password is `12345678`** until the owner of the deck changes it in SETUP. The
  manual says to change it.
- **A release has no build number**, so the Web Remote asks before it installs one.
- **The Inpulse 500 and the DDJ-SB3** go on the FS port only, never through a hub.
- **Track files** at 176.4 and 192 kHz are refused, except FLAC.

## Not needed for 1.0

They stay on the [open list](DEVELOPMENT_STATUS.md#open):

- fill times and underrun counters by serial log, with the controller on the FS port and with
  the new screen design;
- the S2 MK3's headphone level, its run on the hub beside the sticks, and UNAVAILABLE for EXT
  DAC, each confirmed on its own;
- recovery of an audio stream with feedback (V-06);
- the DDJ-400, DJ2GO2 Touch and DDJ-SB3 on hardware;
- a headphone DAC (TLV320DAC3100).

## The way there

1. Close 1, 2, 3 and 5. Number 1 needs a board with its factory firmware: a second one, or the
   owner's put back from its backup.
2. Build the candidate as the next beta and play number 4 on it. Repeat 6, 7 and 10.
3. If nothing in the firmware changes after that, build the same commit as `1.0.0`, check that
   it installs, starts and plays, and publish it
   ([how](../firmware-idf/legacy-jc1060/README.md#publishing-a-release)). If the firmware
   changes, there is a new candidate.

Number 4 may be tried earlier on beta 3: a fault found there saves a candidate.
