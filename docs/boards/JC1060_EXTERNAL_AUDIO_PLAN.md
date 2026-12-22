# JC1060 external MAIN and headphone audio: future development

Recorded: 2026-11-01, at the owner's request. Revised 2026-12-08: MAIN uses a
PCM5102A instead of a PCM5122, and the MAIN output has no `Auto` choice (the
owner's decision; see [MAIN DAC choice](#main-dac-choice)).
Status: **MAIN PLAYS (PCM5102A, 2026-12-22) / HEADPHONE DAC PLANNED, NOT WIRED**.

Update 2026-12-14: the PCM5102A was ordered, and the firmware for MAIN on it is written
(step 4 below, with the MAIN output setting of step 6): see
[JC1060_PCM5102A_WIRING.md](JC1060_PCM5102A_WIRING.md) for the wires, the module check
and how to turn it on. The headphone DAC (steps 5 and 6) is not started.

Update 2026-12-23: the module is wired and plays MAIN since s317, with XSMT on GPIO47 and no
click heard on s319. Left of this plan: the headphone DAC.

This is a continuation task, not an instruction to drive pins or replace the
current firmware. It applies to the observed JC1060P470C_I_W_Y v1.3 unit only.
The physical PCB marking has not been confirmed against the supplied V1.0
schematic. No evidence is transferred to JC8012 or native v3.2 boards. Keep
the native minimum revision **302** unchanged.

## Intended modules and behavior

| Function | Proposed module | Control address |
|---|---|---|
| Stereo MAIN | PCM5102A module with RCA L/R outputs, as the donor's MAIN | none (set by pins) |
| Stereo headphones / CUE / PFL | TLV320DAC3100 breakout, as on Adafruit 6309 | `0x18` |

These are proposed development modules, not physically qualified or confirmed
as purchased. The owner's headphones are **Audio-Technica ATH-M20x**, specified
at 47 ohms and 96 dB/mW. Actual headphone output level, clipping, noise and
channel separation still need measurement/listening acceptance on the module.
Keep the TLV320 speaker amplifier disabled when using its headphone output.

Two independent stereo mixes are required. The PCM5102A module's RCA outputs
carry MAIN only; the CUE/PFL mix needs the second DAC. Start with two
I2S TX controllers, each carrying its own stereo mix; shared clocks are an
optional later optimization, not a condition of this pin budget.

Planned Settings behavior:

| Setting | Choices and semantics |
|---|---|
| MAIN output | `Controller` or `External DAC`, chosen by hand. No `Auto`: the PCM5102A cannot be asked whether it is there. |
| Headphone output | `Controller` or `External headphone DAC`, independently of MAIN. Preserve Controller as the existing default; do not invent an automatic headphone fallback. |

An unavailable explicitly selected output must be shown as unavailable and
muted on its own lane. The deck can tell this for the controller and the TLV320,
not for the PCM5102A: with `External DAC` chosen, MAIN streams to its pins
whether a module is wired or not. Use bounded fade/drain/rebind/fade-in transitions for
planned changes, immediate revocation on loss, and no credit for stale DMA/UAC
completions. A MAIN change must not alter the headphone mix, level or route.
For the TLV320, I2C ACK alone is not readiness: configure/read back the device
and establish the stream before publishing it as usable.

Settings select the destination of digital audio. Headphones plug into the
selected device's jack. One common jack switching between controller analog
output and external analog output would require a separately designed analog
switching circuit; it is outside this two-module wiring plan.

## MAIN DAC choice

The first plan proposed a Waveshare PCM5122 Audio Board (A), at I2C `0x4C`. The
PCM5122's I2C lets the deck read the DAC back, which an `Auto` MAIN output would
need to know a DAC is there, and gives register mute and volume. The owner does
not need `Auto` (2026-12-08), so MAIN uses the simpler PCM5102A:

- no I2C: format, filter, de-emphasis and mute are set by pins;
- it makes its own clock from BCK when SCK is tied to ground, so it needs no MCLK
  pin (the PCM5122 plan relied on the same);
- the donor (Pajoniiir) plays MAIN through one: BCK/LCK/DIN on GPIO1/2/3 with SCK
  grounded on its M3 board, the same three GPIOs this plan gives MAIN.

What it costs: the deck cannot tell whether the module is wired or powered, and
software fades replace register mute. The module's XSMT pin, if driven from
GPIO47, mutes it in hardware at boot and while the stream is rebound.

Module straps to check on the exact module (many tie them by solder jumpers):
SCK to ground, FMT low (I2S), FLT low (normal latency filter), DEMP low (no
de-emphasis), XSMT high to play (or on GPIO47).

**Power of GPIO45 to 47 (2026-12-22):** GPIO39 to 48 take their IO supply from the P4's
internal LDO 4. The USB-stick images did not turn it on until s317, and XSMT on GPIO47
kept the DAC muted. The TLV320's I2C on GPIO45/46 below needs the same supply.

## Important correction: separate external I2C bus

Do **not** simply attach the TLV320DAC3100 to the existing GPIO7/8 bus. The
vendor JC1060 demo configures the onboard **ES8311 at `0x18`**, colliding with
the TLV320DAC3100. Leaving ES8311 unused in software does not remove a powered
device from the bus.

Keep existing I2C0 on GPIO7/8 for touch/onboard devices. Put the TLV320 on
**I2C1**, with candidate SDA45/SCL46, as the only device there (the PCM5102A has
no I2C). Check actual addresses, pullups to
3.3 V, bus ownership and rise times before activation. Any HAT EEPROM wiring
must also be checked; Raspberry Pi's automatic driver-loading mechanism is
not part of our firmware.

## Candidate JP1 pin assignment

Source: the `Expand IO` block of the supplied JC1060 V1.0 electrical schematic,
not the mechanical structure drawing. The ten candidate GPIOs on JP1 are
`1, 2, 3, 4, 5, 32, 33, 45, 46, 47`. GPIO20 is not counted as free because the
schematic assigns it to touch interrupt. C6 service/control pins are not free
P4 GPIOs and are excluded.

| Signal | P4 GPIO | JP1 physical pin |
|---|---:|---:|
| PCM5102A MAIN BCK | 1 | 7 |
| PCM5102A MAIN LRCK / LCK | 2 | 9 |
| PCM5102A MAIN DATA to DAC DIN | 3 | 11 |
| TLV320 headphone BCLK | 4 | 13 |
| TLV320 headphone LRCK / WS | 5 | 15 |
| TLV320 headphone DATA to DAC DIN | 32 | 19 |
| External I2C SDA | 45 | 14 |
| External I2C SCL | 46 | 12 |
| TLV320 RESET | 33 | 21 |
| PCM5102A XSMT (soft mute), optional | 47 | 10 |

This uses **9 of 10 candidate GPIOs**, or all 10 with XSMT: six audio signals, two
external I2C signals and one reset. Both DACs derive their clock from BCLK (the
PCM5102A with SCK grounded, the TLV320 by its PLL), so no MCLK pin is required. Optional interrupt, jack-detect or
hardware-mute lines are not allocated by this plan.

The candidate map avoids display GPIO0/23, existing I2C GPIO7/8, SD GPIO39..44,
onboard codec audio pins and the known C6/Ethernet/USB nets. This is a source
audit, not continuity or runtime proof. GPIO numbers and JP1 physical pin
numbers are different namespaces; confirm connector orientation and populated
hardware before wiring. The Waveshare 40-pin Raspberry Pi header cannot be
plugged directly into JP1; use a verified adapter or wiring harness.

Power is a separate gate. PCM5102A modules differ: some take 3.3 V only, others
5 V through their own regulator; their logic inputs are 3.3 V. Check the exact
module. Verify the actual supply rail and current budget with USB/controller
and display active. JP1 pins 2/4 are labelled `VOUT-BAT`; do not treat that
label as proof of a suitable regulated 5 V source. Confirm common ground and
module regulator/pullup wiring before connecting either module.

## Implementation sequence for the next development batch

1. Re-read the latest handoff, physical unit identity, source schematic and
   active pin owners. Confirm JP1 numbering, continuity, supply voltage/current,
   exact module variants and the absence of conflicts on the physical board.
2. Introduce the optional external-headphone requirement and route/settings
   tests deliberately. Current controller-only requirements and tests describe
   the existing implementation; this plan is its future extension, not an
   already enabled alternate route. Preserve controller defaults and distinct
   MAIN/PFL mixes. Update architecture/requirements when implementing it.
3. Add a disabled-by-default JC1060 external-audio profile and board pin contract.
   Keep I2C0/touch ownership intact and give I2C1 one external-audio control
   owner. Test address collision prevention and initialization failures offline.
4. Implement I2S TX and safe mute/start/stop for MAIN on the PCM5102A first.
   Verify its straps, BCK/LRCK/sample rate, channel polarity, amplitude, the
   XSMT mute if wired, and silence at start and stop before integrating product
   playback.
5. Add TLV320 reset/PLL/headphone-driver sequencing and a second independent
   stereo stream. Verify ATH-M20x levels, silence, clipping, separation and
   power-cycle behavior. Disable the unused speaker amplifier.
6. Add persistent Settings and independent output owners. Cover unavailable
   manual selections, stale completions, controller detach, TLV320 loss/recovery
   and bounded route changes while preserving the other lane.
7. Run simultaneous MAIN/PFL with display, touch, SD reads and controller UAC/MIDI.
   Measure DMA/CPU/PSRAM load, underruns, clock accuracy/drift and transition
   noise. Qualify the exact flashed image and record operator observations.

Pinned IDF 6.1 exposes three I2S instances and two HP I2C controllers. Its P4
HAL selects XTAL as the default I2S source below revision 3, rather than the
v3 PLL default. Do not copy a v3 clock assumption into this v1.3 profile; two
working streams and their timing remain target qualification gates.

## Provenance and remaining acceptance gates

Local source package:
`C:/Users/Daniel/Desktop/ESP-BOARDS/JC1060P470C_I_W_Y`.

- Electrical schematic: `5-Schematic/JC1060P470C_I_W_Y-V1.0.pdf`, SHA-256
  `ae3f41fe9a66b201358ef8cf1f531fdced68c63f84c8bde36e23cde5132a23ee`.
- Existing ES8311 address/pins: `1-Demo/Demo_Arduino/JC1060P470C_I_W_Y_New_Panel/mp3_player/mp3_player.ino`, SHA-256
  `918901455e4409288cd03a8ba63072d6822a701f7e6cd1cc3127423e2564ea16`.
- Initial pin audit checked main `bd52402160af27a3e234f7647d703a847644817b`.
  Re-check current owners before implementation; development continues elsewhere.
- Local review renders and candidate JSON:
  `D:/BoardEvidence/JC1060-20261030-COM3/pin-audit-20261031`.

Primary references:
[PCM5102A](https://www.ti.com/product/PCM5102A),
the donor's MAIN wiring (Pajoniiir `README.md`, "Other boards", and
`docs/GETTING_STARTED_JC4880.md`, "There is no PCM5102A audio"),
the PCM5122 first proposed:
[Waveshare module](https://www.waveshare.com/pcm5122-audio-board-a.htm),
[Waveshare pin/power documentation](https://www.waveshare.com/wiki/PCM5122-Audio-Board-A),
[TLV320 module](https://www.adafruit.com/product/6309),
[TLV320 pinout](https://learn.adafruit.com/adafruit-tlv320dac3100-i2s-dac/pinouts),
[PCM5122](https://www.ti.com/product/PCM5122),
[TLV320DAC3100](https://www.ti.com/product/TLV320DAC3100),
[ATH-M20x specifications](https://www.audio-technica.co.jp/pdf/support/ATH-M20x_UM.pdf),
[IDF 6.1 I2S](https://docs.espressif.com/projects/esp-idf/en/v6.1/esp32p4/api-reference/peripherals/i2s.html).

Open: physical board/connector match, harness, power budget, drivers/settings,
two-output clocking, level/listening, transitions, reconnect/cold boot and
combined-load qualification. No COM3 access, wiring, flash or physical DAC test
was performed for this planning record. Historical bring-up evidence is unchanged.
