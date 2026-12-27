# JC1060: wiring and turning on the PCM5102A MAIN DAC

Written 2026-12-14, before the module arrived; updated 2026-12-23. Plan and pin audit:
[JC1060_EXTERNAL_AUDIO_PLAN.md](JC1060_EXTERNAL_AUDIO_PLAN.md).
Status: **PLAYS** since s317 with XSMT on GPIO47 (the owner, 2026-12-22). On s319 the owner
heard no click (2026-12-23).

> **XSMT and the firmware:** GPIO47 (like all of GPIO39 to 48) gets its power from the
> P4's internal LDO 4. Up to s316 the USB-stick images never turned it on, so GPIO47 could
> not lift the mute and the DAC stayed silent while the I2S counters looked right. From
> s317 the firmware turns it on. On an older image leave JP1 pin 10 empty and take XSMT to
> 3.3 V (JP1 pin 3).

The PCM5102A plays MAIN. The FLX4 keeps the headphones, and its own MAIN outputs are
silent while the external DAC is chosen (the owner's choice, 2026-12-14). The deck still
needs a controller attached to play: the controller's USB stream paces the mix, and the
DAC gets the same MAIN frames.

## 1. Check the module before wiring

PCM5102A modules differ. Look at the one that came, and compare:

| Module pin or pad | Wanted | Why |
|---|---|---|
| SCK | to ground (often a solder bridge on the front) | the DAC makes its own clock from BCK; there is no MCLK wire |
| FMT | low | I2S format |
| FLT | low | normal-latency filter |
| DEMP | low | no de-emphasis |
| XSMT | to GPIO47 (s317 or later), **not** tied high | the deck mutes the DAC at boot and while it changes output |
| VIN | 3.3 V from JP1 | note whether the module has its own regulator (most take 3.3 to 5 V) |

Many modules set FLT, DEMP, XSMT and FMT with solder pads on the back (often labelled
H1L to H4L). If XSMT is bridged to high there, take that bridge off before wiring it to
GPIO47; otherwise GPIO47 drives against 3.3 V. If you would rather not touch the pads,
tie XSMT to 3.3 V (or leave its bridge to high) and do not wire GPIO47: the deck still plays, but may click at boot,
restart and output changes.

The module that came (2026-12-21) is the common purple board with a 3.5 mm jack and its
own regulators:

- **Input row:** SCK, BCK, DIN, LCK, GND, VIN. DIN comes before LCK there, and after it on
  JP1: the two wires cross.
- **Nine-hole row,** from the SCK corner on the front: FLT, DEMP, XSMT, FMT, A3V3, G, R, G,
  L. The RCA sockets go to L, G, R, G: L and R to the centre pins, G to the shells.
- **Pads on the back:** H1L is FLT, H2L DEMP, H3L XSMT, H4L FMT. The middle pad is the
  signal. H1L, H2L and H4L go to the L side (check with a meter which side is ground); H3L
  stays open.
- **SCK** has a wire to JP1 pin 6 (ground).

## 2. Wires (JP1, the 26-pin Expand IO header)

| Signal | JP1 pin | P4 GPIO | Module pin |
|---|---:|---:|---|
| 3.3 V | 1 (or 3, 18) | — | VIN |
| Ground | 5 (or 6, 16) | — | GND |
| Bit clock | 7 | 1 | BCK |
| Word clock | 9 | 2 | LCK (LRCK) |
| Data | 11 | 3 | DIN |
| Clock input to ground | 6 | — | SCK |
| Soft mute (s317 or later) | 10 | 47 | XSMT |

JP1 pins 2 and 4 are VOUT-BAT, not a regulated supply: do not use them. Pin 8 is not
connected. Source: the Expand IO block of the JC1060 V1.0 schematic
(`D:/BoardEvidence/JC1060-20261030-COM3/pin-audit-20261031/expand-io.png`). Check the
header's pin 1 on the board itself before wiring: the physical marking has not been
compared with the V1.0 schematic.

Keep the three clock and data wires short (10 to 15 cm) and next to a ground wire.
Wire with the deck unpowered.

## 3. Turn it on

1. Power the deck with the FLX4 attached. The serial log shows
   `main_dac xsmt_ldo=4 mv=3300 result=ESP_OK` (from s317) and
   `main_dac init=ESP_OK port=1 bck=1 lck=2 din=3 xsmt=47`. The pins stay quiet, and
   XSMT low, until the external DAC is chosen.
2. Connect the module's outputs to the amplifier or speakers, at low volume.
3. Settings, **MAIN OUT: EXT DAC** (or SETUP on the Web Remote). MAIN fades out on the
   FLX4 over 10 ms and fades in on the DAC. The log shows
   `main_dac start rate=48000 result=ESP_OK`.
4. Play a track. MAIN TRIM, the channel faders, crossfader and master level act on the
   DAC as they did on the FLX4. The FLX4's headphones are unchanged.
5. **MAIN OUT: CONTROLLER** brings MAIN back to the FLX4 (`main_dac stop`).

The choice is saved like the other settings and comes back after a restart.
EXT DAC turns to **DAC FAILED** only when the I2S driver would not start; MAIN is
silent then. The deck cannot tell whether a module is wired: with nothing on the pins,
EXT DAC simply plays to nobody.

With a Traktor Kontrol S2 MK3 or a DJControl Inpulse 500 attached, EXT DAC reads
**UNAVAILABLE** and MAIN plays on the controller, whatever was chosen. The S2 sets MAIN's
level in its own hardware, so the DAC would play at full level with no knob for it; the
Inpulse mixes its own headphones from MAIN. The choice is kept and counts again with the
next controller. Not in s323 or earlier: there, choose CONTROLLER before one of them
attaches.

### No sound

The counters below only show what leaves the P4. If they look right and the module is
silent, on its own 3.5 mm jack as well, measure on the module against GND while a track
plays on EXT DAC:

| Point | Should be | If not |
|---|---|---|
| VIN, A3V3 | 3.3 V, about 3.1 to 3.3 V | the supply wire or JP1 pin |
| XSMT | about 3.3 V | muted: an image before s317, or the wire to pin 10 |
| SCK, FLT, DEMP, FMT | 0 V | the SCK wire, or pads H1L, H2L, H4L |
| BCK, LCK | about 1.6 V | the wires to pins 7 and 9 |

With both decks paused LCK keeps its 1.6 V and DIN falls to about 0 V. The other way
round, the two are swapped.

## 4. What to check on the first run

Every ten seconds once the DAC has run, the log prints:

```
main_dac_stats running=1 rate=48000 starts=1 written=... sent=... dropped=... starved=... queued=...
  dma_frames=... dma_overflows=... short_writes=... last_error=ESP_OK uptime_ms=...
```

- `written` (frames the USB audio fill handed over) and `sent` (frames given to the
  I2S DMA) should grow at 48 000 a second and stay close together: the I2S clock and
  the FLX4's stream keep step (they come from the same crystal). `queued`, the frames
  between them, should stay between about 100 and 700.
- `dropped`: frames that found the ring full. A count that keeps rising means the
  clocks drift apart.
- `starved`: the times the ring ran empty and the DAC played silence. It should not
  rise while a controller is attached; it does once the controller is pulled out.
- `dma_frames`: frames the I2S has clocked out, silence included, against `uptime_ms`:
  the rate on the pins. `short_writes` and `last_error`: writes the driver cut short.

By ear: no clicks at EXT DAC and CONTROLLER changes, at boot, or at a restart (with
XSMT wired); MAIN and the headphones' cue in time for beatmatching; level and stereo
sides right (left channel on the module's L output).

## Not done yet

- Without a controller, nothing paces the mix: MAIN is silent on the DAC too. Playing
  from the screen alone needs the I2S clock to drive the mix (left for later, owner
  2026-12-14).
- The headphone DAC (TLV320DAC3100) of the plan is not part of this.
- The I2S interrupt is not placed in IRAM: during a flash write the DMA may repeat a
  buffer. Flash writes (settings, Hot Cues) wait until no deck plays.
