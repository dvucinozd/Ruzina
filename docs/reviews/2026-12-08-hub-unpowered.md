# The hub without its own power, under load

Dated 2026-12-08. Board: the owner's JC1060 on the PC's USB power (COM3), image s281
(app `57e6c91f…`, the same code as main `ce462a1`). The FLX4 and both sticks sat on the
hub on the HS port as before, but the hub's own supply was unplugged: the hub, the FLX4
and the sticks all drew from the board's `USB5V_IN`, and so from the PC's port
([USB topology](../boards/JC1060_USB_TOPOLOGY.md#vbus-and-power)). Logs in
`D:\BoardEvidence\JC1060-20261030-COM3` (`s281-hub-unpowered`,
`s281-hub-unpowered-load`).

## Why

Until now the hub had its own supply ([two sticks](2026-12-06-two-sticks.md)). The
[full-brightness check](2026-12-02-full-brightness.md) showed the PC's port holding the
board at 100 % brightness with the FLX4 and one stick. This run asks the same of the PC's
port with the hub and two sticks on it too.

## The run

The owner started the board with the hub unpowered. A passive capture (no restart) took
2 minutes at idle, from 246 to 365 s of uptime, then 11 minutes of load, from 409 to
1068 s. During the load:
- brightness 100 % (read back from the Web Remote: `"percent":100`);
- both decks playing, with loops;
- four tracks loaded onto a deck while the other played, two from each stick;
- 9653 controller events.

| What | Result |
|---|---|
| Resets, brownout | none: uptime ran on from 246 to 1068 s across both captures |
| USB | no detach; the FLX4's connection stayed at generation 1; both sticks ready (25 and 189 tracks) |
| Underruns | 0/0 |
| USB audio | `iso_errors=0`, `submit_errors=0`; `packet_errors` went from 1 to 5 during the load |
| Fills during the load | 109 000, 127 of them over 3 ms (0.12 %), the longest 3862 µs |
| Loads | 4 of 4 done (`event=16`); one more press was refused (`refused_loads=1`) |

The refused press is the load admission's (a Play pending or a scratch on that deck),
not the supply. The four lost packets brought no underrun.

## What it shows

On the PC's USB power the board carries the hub, the FLX4 and two sticks at full
brightness, with both decks playing and loading, for 11 minutes. For today's layout the
hub's own supply is not needed.

## Not covered

- The board's boot with the hub unpowered: the captures began 246 s after it.
- Longer than 11 minutes, and a weaker PC port.
- Power on CN2: everything would then run through its MX1.25 connector, commonly rated
  about 1 A a contact. That is still to be checked by load
  ([status](../DEVELOPMENT_STATUS.md#still-to-come)).
