# Current development status

Updated 2027-01-01. This page is the one place that names the board's images; the other
documents link here.

## Releases

| Release | Built from | Same firmware source as | On a board |
|---|---|---|---|
| [0.1.0-beta.3](https://github.com/dvucinozd/Ruzina/releases/tag/v0.1.0-beta.3), 2026-12-31 | main `17bccb08`, the flags of s327 | s327 | Played on the owner's board on 2026-12-31 |
| [0.1.0-beta.2](https://github.com/dvucinozd/Ruzina/releases/tag/v0.1.0-beta.2), 2026-12-27 | main `88b126b1`, the flags of s324 | s324 | Played on the owner's board on 2026-12-27 |
| [0.1.0-beta.1](https://github.com/dvucinozd/Ruzina/releases/tag/v0.1.0-beta.1), 2026-12-23 | main `acf94b84`, the flags of s319 | s319 | Ran on the owner's board on 2026-12-27 |

- **Files:** a signed `.ddjota` for the Web Remote, a zip for a first installation with
  esptool (not tried yet), and checksums.
- **Version:** the deck compares build numbers (`s324`), and a beta has none. So the
  page asks before it installs a beta, and again before anything after it.
- **How one is made:** [publishing a release](../firmware-idf/legacy-jc1060/README.md#publishing-a-release).
- **What 1.0 needs:** [the gate](RELEASE_1_0.md), with what is done and what is open.

## The board's images

- **On the board:** s328 (app `22315e7e…`, version `s328`), in slot ota_0: beta 3 with the
  [update of the Wi-Fi chip](boards/JC1060_C6_WIFI_FIRMWARE.md#the-decks-own-update), built
  with the same flags from `d530be32` (#306). Sent from the PC over Wi-Fi on 2027-01-01, it
  came up with its network, the FLX4 and both sticks ready. The owner switched the deck off
  and on: still s328. The owner's C6 already has 2.12.11, and the deck did not restart to
  update it, as it should not; the update itself has not run. Nothing has been played on it
  yet.
- **Before it:**
  - The public `0.1.0-beta.3`, in the other slot, ota_1: main `17bccb08` with the flags of
    s327. Sent from the PC over Wi-Fi on 2026-12-31, it came up with the FLX4 and a stick ready.
    The owner: "sve radi". Switched off and on, it was still the beta, with LAST RESTART at
    POWER ON. On 2027-01-01 the owner played the S2 MK3 and the Inpulse 500 on it: "sve radi
    bezprijekorno".
  - s327 (version `s327`), no longer in a slot: s326 with the page rail's Beat FX and Settings
    icons swapped, built from `aea1a768`. Sent over Wi-Fi on 2026-12-31; it ran 2813 s with no
    reset.
  - s326 (version `s326`), no longer in a slot: s325 with the Overview's meters
    clear of PLAY and CUE, and CLEAR back on an upright phone, built with the same flags from
    `3e6294e6`. Sent over Wi-Fi on 2026-12-31. The owner: "vumetri su sad odvojeni i sve
    radi".
  - s325 (version `s325`), no longer in a slot: the
    [Midnight Club](reviews/2026-12-31-midnight-club.md) screen and Web Remote, built with
    s324's flags from `f15e0344`. Sent over Wi-Fi on 2026-12-31 with no sticks and no
    controller attached. It ran 4269 s with no reset. Then the owner played both decks from the
    sticks and switched the deck off and on (still s325): "sve je uredno". The owner also saw
    the Overview's meters run into PLAY and CUE; s326 parts them. The frame times are not
    measured.
  - The public `0.1.0-beta.2`, no longer in a slot: main `88b126b1` with the flags of s324. Sent
    from the Web Remote on 2026-12-27; it started with the FLX4 and both sticks ready and
    MAIN on the PCM5102A. The owner switched the deck off and on (still the beta) and played
    both decks: "radi".
  - s324 (version `s324`), no longer in a slot: built with `--fs-host` from `ce3c9f42` (#296). MAIN
    stays on a controller the external DAC does not suit, and the Web Remote's titles and
    commands match what the engine holds.

    A seek with the number of the start before was refused ("Deck restarted: try again"),
    both decks were seen playing, and the owner: "sve radi na ploči". **UNAVAILABLE** had not
    been seen on the board then: it needs the S2 MK3 or the Inpulse 500.
  - s322 (version `s322`), no longer in a slot: built from `4f60aad9` (#295), with
    **Last restart** on the deck's SETTINGS page. The owner read the row on the screen,
    switched the deck off and on (still s322), moved the new power cable while a deck played,
    with no reset, and used the second stick: "sve je uredno".

    The reason, the time, the tasks and the ticks in its text are right. The two addresses
    are not where the cores stopped: the bootloader starts the chip's recording again, so the
    app only reads its own address. They are gone since s323, which was never sent.
  - s321 (version `s321`), no longer in a slot: s320 with the reset codes and each core's address,
    last task and ticks, built from `34a852f4` (#294). 988 s with no reset, the decks not
    seen playing.
  - The public `0.1.0-beta.1`, no longer in a slot: sent on 2026-12-27, it ran 407 s with no
    reset, and both decks were seen playing on it.
  - s320 (app `71526afb…`, version `s320`), no longer in a slot: s319 with **LAST RESTART** in
    the Web Remote's SETUP, built from `f83e925a`. The deck had restarted by itself several
    times on 2026-12-23. s320 read `WATCHDOG after 796 s` once and `POWER ON` once, both
    while the decks played, and then the owner moved the CN2 power cable: it reset at once,
    and the next reading was `WATCHDOG after 2 s`. So a bad 5 V contact can also freeze a
    core. On 2026-12-27, with a new cable and a power switch in its 5 V wire, s320 ran for
    952 s with no reset, 12 minutes of it at 100 % brightness.
  - s319 (app `6f93e56f…`, version `s319`), no longer in a slot: built with
    `--fs-host` from `f3aa5501` (#284). It is the final USB layout: the power on CN2, the
    FLX4 alone on the FS port, the hub with both sticks on HS. Sent from the Web Remote on
    2026-12-23 and kept: after a power cycle the deck still ran it.

    The owner: "sve radi na portu 7". Watched over Wi-Fi for 15 minutes at 100 % brightness:
    both decks played, each from its own stick, MAIN on the PCM5102A, with no reset and no
    Wi-Fi drop. The FLX4 and then each stick came out while a deck played, and MAIN OUT went
    to the controller and back; the FLX4 and USB 2 were seen to come back. The owner heard no
    click on the external DAC. There is no serial log (COM3 is gone, and CN2 carries the
    power), so its fills and underruns are not measured.
  - s318 (app `b988ca57…`, version `s318`), no longer in a slot: built with `--fs-host` from
    `31b8206a` (#284). The FLX4 is recognised on the FS port and its MIDI works, but no
    track can be loaded there: the FS FIFO split was too big, so its audio never started
    ([final layout](#still-to-come), step 2). Of use only with the FLX4 back on the hub.
  - s317 (app `6ff1a1aa…`, version `s317`), no longer in a slot: built from
    `7c4700de` (#290), main `8ad87e9d` with the supply of GPIO47 turned on, so XSMT can
    lift the mute of the external DAC ([wiring](boards/JC1060_PCM5102A_WIRING.md)).

    On 2026-12-22 the owner wired the PCM5102A for MAIN. On s316 it was silent with XSMT
    on GPIO47, though the I2S sent 48 000 frames a second with none dropped, and played
    with XSMT on 3.3 V. s317 was sent from the Web Remote and kept the same day: LDO 4
    came on (`ESP_OK`), and with XSMT back on GPIO47 the DAC plays; 0/0 underruns, the
    longest fill 2.2 to 2.3 ms after each boot. The same evening it ran the load test on CN2's power
    ([final layout](#still-to-come), step 1).
  - s316 (app `a7504ca0…`, version `s316`), no longer in a slot: built from
    `424a3278`, the same tree as main `00b2961b` (#288). It is s315 built with ESP-IDF
    v6.1.1 instead of v6.1, a bugfix release: the USB HAL no longer aborts on a channel
    error that comes before the halt, flash program and erase stay in IRAM, a PPA
    submission can no longer be stranded, the PVT clock stays on, and stale L1 lines of
    the app's flash mappings are invalidated. The board keeps its v6.1 bootloader, which
    boots it.

    Sent from the Web Remote into ota_1 and kept on 2026-12-21. The owner checked both
    sticks, the FLX4 on both decks, the screen and the lanes, touch and the Web Remote:
    "sve radi", 0/0 underruns. Then the same image went into ota_0 (the Web Remote's
    `older=1`, since it is not newer than the one running) and was kept, so an OTA under
    v6.1.1 works; s315 was overwritten. After each boot the longest fill was 2.0 to
    2.9 ms. The S2 MK3's headphones are still not checked.
  - s315 (app `2b2ec5f8…`, version `s315`), no longer in a slot: built from
    `3e8cc5fd`, the same tree as main `65fc078e` (#285, #286). It adds to s312:
    - **Headphones in full where the controller sets their level (#285):** the deck's
      −12 dB headphone ceiling also held for the S2 MK3, whose headphone level is in its
      own audio hardware, so at the top of its knob the owner heard about a fifth of the
      level (2026-12-19, on s312). The ceiling now holds only while the deck sets the level
      (the FLX4, or no controller); the S2 MK3 and the Inpulse 500 get the headphones in
      full. The FLX4 is unchanged.
    - **Lanes without blocks (#286):** the owner saw the lane waveform as blocks, without
      peaks. Each pixel took the loudest of itself and its two neighbours, and zoomed in, a
      Rekordbox detail column was drawn flat across several pixels, its height in 3-pixel
      steps. Now a column lands in one pixel, a lone peak stays one pixel wide, zoomed in
      the lane slopes between columns, and the top pixel of each column is blended
      (`lane_column.rs`, PC-tested).

    Sent from the Web Remote and kept on 2026-12-20. The owner played both decks on the
    FLX4 and looked at the lanes at several zooms: "waveform izgleda puno bolje", 0/0
    underruns, the longest fill 2.9 ms. A lane frame took 0.1 to 1.7 ms on average; the
    longest, 41 to 57 ms, were the whole-lane redraws at a zoom change (on s312, while
    playing, up to 33 ms). The S2 MK3's headphones are not yet checked on s314 or s315.
  - s314 (app `a1166dcb…`, version `s314`), no longer in a slot: built from `2f816445`, main
    `4659f681` with #285 (the headphones in full) only. Sent from the Web Remote and kept
    on 2026-12-19: the FLX4 bound, MIDI and audio, 0/0 underruns; the longest fill
    32 ms, at the flash write that keeps the new image during boot, as on s304 and s311.
  - s312 (app `7167c469…`, version `s312`), no longer in a slot: built from
    `c53bba32`, the same tree as main `a14ee54b` (#282). It adds the smaller findings of
    the outside review of main `8807b2cf` (2026-12-15) to s311:
    - **External DAC (04):** every request is answered, so a stop and a start that land
      before the DAC's task looks no longer leave it "starting" for good. If the driver
      takes nothing for 20 writes in a row, the stream stops and MAIN shows the DAC failed.
    - **Touch (06):** the GT911 is used only once its ID and size have passed; before, a
      rejected one stayed in use, and a width of 1 would have divided by zero.
    - **Web Remote waits (09):** a wait counts the time it really took, whole ticks of
      10 ms, so a LOAD or a seek gives up after the 250 ms and 1.25 s it says, not five
      times that. A request is taken with its own arguments, never a newer one's.
    - **Settings (10):** the saver reads its clock when it decides, so a change made just
      then waits its two quiet seconds instead of counting as ages old.
    - **AIFC (11):** `in24` needs a size field of 24, `in32` and `fl32` 32; a sample rate
      with a fraction is refused.
    - **Search:** the library list is redrawn once typing pauses for 150 ms.

    Sent from the Web Remote and kept on 2026-12-15. The owner checked touch, changed the
    brightness (saved once, after the quiet wait, and still 45 % after), used the Web
    Remote's LOAD, seek and search, played the `fl32` and `twos` test tracks, and played
    both decks on the FLX4: 0/0 underruns, the longest fill 6.0 ms, at boot. The DAC
    paths, a rejected GT911 and a stalled USB task during a web LOAD did not come up.
  - s311 (app `d164b3f2…`, version `s311`), no longer in a slot: built from `a83a996a`, the
    same tree as main `047d5c59` (#280). It adds findings 01–03 of the outside review of
    main `8807b2cf` to s310:
    - **UAC2 mix rate (03):** the USB audio fill gave the mix the UAC1 selection's
      rate, which a UAC2 alternate does not have, so the S2 MK3 would have been mixed at
      0 Hz, in silence. The rate now comes from the stream. Host-tested; no S2 here.
    - **MIDI IN after a refused submit (01):** a refused Bulk-IN submit left MIDI with
      nothing in flight and no retry. The client task now tries again after 100 ms,
      doubling up to 2 s, while the device stays.
    - **A controller plugged back quickly (02):** new devices were looked at before the
      controller that went away was closed, while `device` was still its handle, so a
      controller back at once was taken for a would-be stick and closed. The old one
      now closes first, and new devices wait until it has.

    Sent from the Web Remote and kept on 2026-12-15. The owner played on the FLX4,
    pulled it out and put it back twice (MIDI and audio bound again each time), and took
    USB 2 out and back while the other deck played: "sve radi", 0/0 underruns. The
    longest fill was 34 ms, at the flash write that keeps the new image during boot, as
    on s304. A refused MIDI submit and a held controller close did not come up, so those
    two paths ran only in code review.
  - s310 (app `e6820ec1…`, version `s310`), no longer in a slot: built from `5f8999ec`, the
    same tree as main `d4c6b8c0`. It adds the last fixes from the outside review of
    2026-12-14 to s308:
    - **Wi-Fi password and OTA edges (#276, S-04 and S-11):** a new password goes to the
      access point first. Only once it runs with it does the Settings page show it and
      NVS keep it. An install refuses an empty read buffer before anything is read, and a
      failed begin counts as touching the update slot.
    - **Small fixes (#277, S-05, S-01, P-05, P-06):** the C HTTP reader takes a
      Content-Length that is one number (a malformed one is answered 400 at once, one
      longer than any bundle 413); AIFC plays `twos`, `in24`, `in32` and 32-bit float
      `fl32`; a local upload hashes the bundle once; the Web Remote reads a deck's colour
      once, builds the library list in one step and redraws it at most every 150 ms
      while typing.

    Sent from the Web Remote and kept on 2026-12-14. From the PC: a malformed length got
    400, a too long one 413, and a 7 MB curl upload 413 before it sent the body. The
    owner played an `fl32` and a `twos` test track, both exported through rekordbox, and
    checked the Web Remote's search. Fills 0/0 underruns, the longest 2.6 ms.
  - s309 (app `99c443ee…`, version `s309`), no longer in a slot: #276 alone, on main
    `de1c0a53`. The owner set a password from SETUP, joined with it, saw it on Settings,
    then put the default back: both changes `ESP_OK`. Fills 0/0, the longest 2.1 ms.
  - s308 (app `6f36d312…`, version `s308`), no longer in a slot: main
    `a6b8ddda`, built from it. It adds two changes to s306:
    - **Start levels (#273, review finding V-04):** Master Volume and Headphone Level
      start at a quarter only for a knob the controller's profile reports. A level with
      no knob stays full, since the controller's own audio hardware sets it (the S2
      MK3). Nothing changes on the FLX4.
    - **Cover IDCT in 32 bits (#274, review finding P-04):** the board's RISC-V has no
      64-bit multiply. A prototype (s307) decoded each 240 by 240 cover again in four
      variants: about 280 ms with the 64-bit IDCT, 140 ms with a 32-bit one, 80 ms
      without one, 20 ms for the entropy decoding alone. On s308 a cover's first decode
      took 196–292 ms (6 covers, mean about 251 ms), against 329–466 ms (mean about
      386 ms) on s304 to s306, with other tracks.

    Sent from the Web Remote and kept on 2026-12-14. Fills 0/0 underruns, the longest
    3.2 ms.
  - s306 (app `0bc66b89…`, version `s306`), no longer in a slot: dirty
    rectangles side by side drawn as one (#271, built from `93a55c67` = main `8dfc8739`).
    A tap on an empty Hot Cue pad on s304 drew 410 rows in three ranges per line, and each
    range of each line went to the PPA alone, so copying took about 150 ms of a 206 ms
    frame. The vendored Slint renderer now joins rectangles that share rows when that adds
    at most two screen rows of pixels per row. Sent from the Web Remote and kept on
    2026-12-14. The owner tapped empty pads on the Hot Cues page with both decks playing:
    410 ranges instead of 1230, the copy 4.0–4.2 ms, the frame 39–42 ms instead of
    206–210 ms, 0/0 underruns.
  - s305 (app `aaf7b746…`, version `s305`), no longer in a slot: Slint's own
    crates, `i-slint-core` and `i-slint-renderer-software`, built at opt-level 3 (#269,
    review finding P-01; built from the same change on main `fd47f423`, main `482028c9`).
    Sent from the Web Remote and kept on 2026-12-14. The owner did the same steps on s304
    and s305 at each page. Slow frames with the same rows drawn: a Library page turn
    (430 rows) took 39.4 ms instead of 47.3 ms, Settings (480 rows) 45.3 ms instead of
    54.9 ms, a whole page 7–10 % less. The Library's mean frame went from 6.6–7.0 ms to
    4.2 ms. Fills were unchanged, 0/0 underruns, and the image is 32 KB smaller.
  - s304 (app `81add0b8…`, version `s304`), no longer in a slot: the console
    line for every controller MIDI event only in a diagnostic build (#267, built from
    `799c6e47` = main `c506ff4e`). On the profile build s303p that line held the USB client
    task 165–184 µs an event and up to 33 ms, so jog and fader moves reached the mix late;
    without it a transfer's ingest took 206–209 µs, at most 2.5 ms. Sent from the Web
    Remote and kept on 2026-12-14. The owner checked it on the FLX4 the same day (jog,
    crossfader, channel faders, EQ, Browse and Load to deck 2): "sve je ok", 0/0
    underruns. One fill of 33.9 ms came at boot, at the flash write that keeps the new
    image, while the FLX4 already streamed.
  - s302 (app `b3223e30…`, version `s302`), no longer in a slot: the render
    graph's skip of a stopped deck (#265, review finding P-02, built from `6b01312e`; main
    `09f268a9` adds only a smaller build of the same code). A deck with effect storage
    skips its EQ, filter and effects once it has gone quiet: no input, no effect on, and
    its output after the effects under half a 16-bit step for a second and a bit, longer
    than the longest echo. Sent from the Web Remote and kept on 2026-12-14. Its profile
    build s301p (`b68542e6…`, no longer in a slot) timed a fill with deck 2 stopped at 717 µs, down
    from 874 µs, and both decks playing at 1010 µs, unchanged. The owner listened on s301p
    the same day: an echo on a deck stopped with the echo turned off rang out to its end,
    and the deck started cleanly when played again; "sve je ok", 0/0 underruns.
  - s299 (app `7bd34e43…`, version `s299`), no longer in a slot: the fixes
    from the outside review of 2026-12-14 (#263, built from `f10edcd1`; main `3067ba0b`
    adds only the load screen's touch, which the deck screen does not use). A device that
    is neither MIDI nor audio is closed so a later controller still binds; a touch poll
    with no new scan is no release; the fill's gap check reads its times as a sequence
    lock; a stored, deleted or reset memory cue redraws the lanes at once; the Web
    Remote's sliders end a drag the browser cancels. Sent from the Web Remote and kept on
    2026-12-14: boot 0/0 underruns, longest fill 2316 µs. The owner checked it at the
    board the same day: memory cue STORE, DELETE and RESET show on the lane at once, a
    held screen CUE and a long Hot Cue press release only when let go, the FLX4 as
    before; "sve je ok", 0/0 underruns, longest fill 2859 µs.
  - s298 (`6cc8283c…`), no longer in a slot: main `0172ec2b`, all of #258 (MAIN on an external
    PCM5102A, its fade-out played to its end before the DAC stops) and the Settings
    page's figures at 27 pixels a line (#260). Sent
    from the Web Remote and kept on 2026-12-14: boot 0/0 underruns, longest fill 1936 µs,
    the FLX4 attached, MAIN OUT on CONTROLLER. No DAC is wired yet
    ([wiring](boards/JC1060_PCM5102A_WIRING.md)). The owner checked it at the board the
    same day: the Settings page shows every line with nothing covered, USB 1 with an
    exFAT stick and no export reads CATALOG ERROR / CHECK EXPORT, and that stick pulled out
    and put back twice while deck 2 played shows MEDIA REMOVED and comes back with no
    crash; "sve je ok", 0/0 underruns, longest fill 2906 µs. CHECK VOLUME (a FAT32 stick)
    was not tried.
  - s297 (`368e8cf7…`), #258 at `ed278c67`, before its last commit, in ota_0. Checked
    through the Web Remote on 2026-12-14 with no DAC wired: EXT DAC chosen while deck 2
    played for 36 s, the I2S sent 48 000 frames a second in step with the fill, no short
    writes, 0/0 underruns, longest fill 2621 µs; back on CONTROLLER the DAC stopped.
  - s296 (`5da70263…`), the same DAC branch with the I2S write fix, in ota_1. With EXT DAC
    chosen for 8.5 minutes the I2S took exactly the frames the fill gave, none dropped
    after the start.
  - s295 (`5eb44fb6…`), the first DAC build: its I2S write did not wait for the DMA and
    lost frames. Replaced by s296.
  - s294 (`13299ee9…`), the hub port recycle fix (#257, main `0973b07b`), in ota_1. The
    owner pulled a bad stick out and put it back six times while deck 2 played: no
    crash, 0/0 underruns, longest fill 2957 µs.
  - s293 (`e42b2c34…`), main `01accdaa`, the fixes from the outside review of `0d5e940`
    (R1–R8, committed straight on main) on top of s292's, in ota_0. Checked through the
    Web Remote and by the owner at the board on 2026-12-13: loads, covers, both sticks
    pulled out and put back while a deck played, a Hot Cue saved and back after a reload,
    stale web Hot Cues refused; "sve radi", 0/0 underruns, longest fill 2934 µs
    ([media turns](reviews/2026-12-12-media-turns.md#on-the-board-s293-2026-12-13)).
  - s292 (`0efeee73…`), main `b95a2db`, the fixes from the whole-main review of `dbcd56f`
    (#240–#245), in ota_1. The owner played it: "sve radi". From s292 on, the Web Remote
    installs only a newer build unless the owner confirms an older one (#245).
  - s291 (`1c8ceb50…`), main `f823260`, both rounds of review fixes (main `2993aac`:
    #233–#235; main `f68993c`: #236 and #237), in ota_0. The owner played the AIFF and
    WAV test tracks to their end, set Hot Cues and stored memory cues on both decks,
    loaded one track on both decks and reloaded: "sve radi", 0/0 underruns, longest fill
    2788 µs ([cue durability](reviews/2026-12-09-cue-durability.md),
    [view identity](reviews/2026-12-09-view-identity.md)).
  - s290 (`c86dcab1…`), main `f68993c`, in ota_1. Kept, never played.
  - s289 (`8aa97062…`), main `c8a3093` with cue edits reaching both decks of one track
    (`1b173b0`). The owner edited memory cues and Hot Cues of one track on both decks and
    reloaded it: "sve radi", 0/0 underruns, longest fill 2819 µs
    ([cue edits on one track](reviews/2026-12-09-cue-edit-safety.md)).
  - s288 (`01026b89…`), main `2993aac`, with split mono, the DDJ-SB3 profile and
    88.2/96 kHz FLAC through the half-band filter, in ota_1. The owner played a 24-bit
    96 kHz FLAC test track on both decks: "sve radi", sources at 48 kHz, 0/0 underruns,
    longest fill 2775 µs ([hi-res FLAC](reviews/2026-12-08-flac-hires.md)).
  - s286 (`4d4c7078…`), 24- and 32-bit WAV, AIFF and 96 kHz sources (`9f18961`, on main
    `5a15aff`, so without split mono). The owner played four generated test
    tracks: "sve radi", 0/0 underruns ([WAV and AIFF](reviews/2026-12-08-wav24-aiff.md)).
  - s287 (`fab1a4bf…`), the headphones as split mono (`3125563`). The owner
    switched SPLIT and STEREO with headphones on the FLX4: "sve radi"
    ([split mono](reviews/2026-12-08-cue-split.md)).
  - s285 (`96189a47…`), the same without the short-loop fix: built, never sent.
  - s284 (`18a0971c…`), memory cues stored, deleted and reset on the Hot Cues page
    (`f41f844`). The owner stored, deleted, reloaded and reset: "Sve radi"
    ([memory cue editing](reviews/2026-12-08-memory-cue-edit.md)).
  - s283 (`b31b2fe8…`), Censor (`4529e63`), in ota_0. The owner held Shift + PLAY on both
    decks: the track plays backwards and returns where it ran on to
    ([Censor](reviews/2026-12-08-censor.md)). main has Censor's seek fix as well (#225).
  - s282 (`994d3826…`), Censor without the backward screen position or its counters, in
    ota_1. The owner heard it only briefly.
  - s281 (`57e6c91f…`), #220, #221 and #222 merged locally on main `eed7d26`, the same
    code as main `ce462a1`. The owner pulled USB 2 out and put it back three times, saved
    a Hot Cue and seeked by the overview ([review fixes](reviews/2026-12-07-review-fixes.md)).
  - s280 (`b36e1622…`), #220 and #221 together: built, never sent.
  - s279 (`7cb4a6fc…`), #220 alone, in ota_1.
  - s278 (`b787729a…`), #219 (`6af0e5b`, the transport fixes from the review of
    `5a592f4`). The owner pulled a stick during a load onto a playing deck.
  - s277 (`2207c691…`), PR #218 (the cover task, import slices, both sticks counted, a
    tap on the overview, Shift and the jog, CUE after the end). The owner tried all of it
    ([load turns](reviews/2026-12-07-load-turns.md)).
  - s275 (`3357e0a8…`), #217 (the Hot Cue spare look, 4 sectors a turn); s273 and s274,
    #215 and #216.
  - s272 (`769eeafa…`), main `0ad0fb6`. On it the owner ran two sticks from the screen
    and the Web Remote, each pulled out while the other played
    ([two sticks](reviews/2026-12-06-two-sticks.md)).
  - s263 to s271, the images of the two-stick steps (#206 to #212), each checked on the
    board before its merge: s263 (`c7329031…`), s264d (the 100 ms port reset wait), s265
    (`a4020492…`), s266 (`3939d04d…`), s267 (`b38e884a…`), s268 (`016b1039…`), s269
    (`1b46d554…`), s270 (`a4d77ab2…`, load timing), s271 (`1d86d614…`)
    ([two sticks](reviews/2026-12-06-two-sticks.md)).
  - s262 (`01e1e68e…`), main `1ac216f`. On it a load while the other deck plays was
    measured, and the RTC's battery checked
    ([review fixes](reviews/2026-12-04-review-fixes.md)).
  - s258 to s261, the images of the fixes from the outside review of main `52b23ad`
    (#200 to #203), each checked on the board before its merge: s258 (`01553124…`),
    s259 (`551db677…`), s260 (`41677079…`), s261 (`8c85ebd0…`)
    ([review fixes](reviews/2026-12-04-review-fixes.md)).
  - s257 (`c15ed2bb…`), main `52b23ad` (a glyph's edge pixels premultiplied with adds and
    shifts).
  - s256p and s255p (profile images of this branch and of main `f5f88d5`, Library page
    turns: lines 15.1 against 16.1 ms).
  - s254f (main `e10cc54` with the brightness cap at 100 %, the load test build).
  - s253 (main `54e2cb9` + #197, the decoders wait for a fill gap).
  - s252p and s251p (profile images of #197 and of main, for its measurement).
  - s250 (main `c4f6224`, the clock in the Wi-Fi report).
  - s249 (main `4c21826` + the clock set from the Web Remote).
  - s248 (main `23ef930` + the RTC read), which logged `rtc found=1 vlf=1 valid=0`.

  - s247 (main `23ef930`, #192 and #193), kept 32 s after boot with no fill over 2.1 ms.
  - s244 (`35c15656…`): main `ac55e33` (#191), ESP-Hosted host 2.12.11 and the Library's
    PLAYLIST button; the owner checked both ("Sve radi").
  - s243 was the same host with the pool on: it asserted at boot
    (`sdio_mempool_create`) and the board went back to s242.
  - s242 (`922f8f08…`), main `763c656` (#186, the last step of
    [S2 MK3 and Inpulse 500 audio](reviews/2026-11-26-s2-inpulse-audio.md)), reflashed over COM3 into ota_0 after the owner
    flashed the C6 with ESP-Hosted 2.12.11; it played on the FLX4 ("Svira").
  - s235 to s241, each the play image of one step of that plan (#179 to #185), each
    checked with the FLX4 and the stick: s235 (`63f4b5d8…`), s236 (`b319f34a…`), s237
    (`ec8ba4fc…`), s238 (`5cf52aa1…`), s239 (`51af436d…`), s240 (`a5f11650…`), s241
    (`aa9090eb…`). s236d (`f22b8891…`) was a diagnostic image with the FLX4 forced to
    44.1 kHz (`--uac-44k1`); it sounded the same.
  - s234 (app `2cc631f5…`), main `73d666b` (#177 and #178,
    [big frames](reviews/2026-11-26-big-frames.md)); s233p (`1d6420bf…`) the same
    branch as a profile image.
  - s232 (app `2779d955…`), main `35d0235` with the Library's count drawn apart from its
    rows (`ogranak/library-redraw`).
  - s231p (app `c6e44bc2…`), the same firmware as a profile image: no step of the Library's
    selection over 30 ms (s230p: 44 to 60 ms).
  - s230p (app `a2bf0b23…`), the profile image of main `9e1dec8`.
  - s229 (app `f57f5908…`), main `9e1dec8` (#175, [the deck screen, page by
    page](reviews/2026-11-26-gui-pass.md)); the owner checked every page on it ("Sve je
    gotovo").
  - s214 to s228, the GUI pass's steps; s215d, s216d and s218d were diagnostic images
    (the screen standing still under the screensaver's shine, and the PPA's time limit).
  - s213 (app `95f00c31…`), the play image of #174. On it the screen held still through
    an update ("ne blica!").
  - s212 (app `28728a57…`) and s211 (app `a1f398fa…`), the same branch before the
    screen's fixes, sent from the Web Remote.
  - s210 (app `0d976bb1…`), the same firmware: the first image with two app slots, flashed
    over USB to ota_0.
  - s209 (app `91b83e13…`), the play image of #173. The owner played on it on 2026-11-25
    ("Sve radi").
  - s208p (app `50175f51…`), the same firmware as a profile image. On it the owner checked
    the profiles, jumps at the largest zoom and the stick put back ("Sve radi").
  - s207 (app `6f8be16a…`), the play image of #172.
  - s205 (app `2f9cd29e…`), the play image of #171 (SETUP, "Sve radi").
  - s203 (app `17de0ea8…`), the play image of #170. On it the owner tried Delay and the
    Beat FX channel switch ("Radi").
  - s201p and s202p (apps `35074ecd…`, `89f53247…`), profile images of the stick work. On
    them the owner pulled the stick out and put it back ("Radi").
  - s200 (app `86c0351a…`), the play image of #169.
  - s199p (app `08c53e6f…`), the same firmware as a profile image with the soak DJ. On
    it the owner tried short loops at the largest zoom, the pitch fader and the zoom ("Sve
    glatko").
  - s198 (app `1f8e8267…`), the play image of #168.
  - s188 (app `eb4d42c3…`), main `d6ef0d0`, the play image of 2026-11-22.
- **Last documented measurements** (profile images, the FLX4):
  - **s189p to s199p (2026-11-25):** the lanes, from main to smooth
    ([smooth lanes](reviews/2026-11-25-smooth-lanes.md)).
  - **s169 and s170:** the fill gap against s163
    ([fill gap](reviews/2026-11-22-fill-gap.md)).
  - **s184p, s185p and s186p:** the redesign's frame rate
    ([redesign on the fill gap](reviews/2026-11-22-redesign-on-fill-gap.md)).
- **Where this comes from:** the dated reviews and the board log in
  `D:\BoardEvidence\JC1060-20261030-COM3` (`FLX4-DAY.md`), as of 2026-12-14.
  - This page does not read the flash: what is on the board right now is whatever its
    boot log's app hash says.
  - The handoff lists the older images and where each flash backup is kept.
- **The SD build** s136 (app `a666ac6e…`) is from before even fills.

## What runs on the board

The owner's JC1060 (ESP32-P4 v1.3, rev103) runs the legacy path: ESP-IDF 6.1.1 (since s316), with the
shared `no_std` Rust core in [`firmware-idf/legacy-jc1060`](../firmware-idf/legacy-jc1060). Each row
below has a dated review with its device evidence, and each review says which kind:
- a device log with counters (underruns, fill times, read times);
- the owner's observation on the board, seen or heard;
- or both.

The long soaks were scripted or unattended, with logs and counters only: nobody listened to
them. The owner's listening checks are separate, shorter runs. The
[handoff](HANDOFF.md) has the full log, newest last.

| Area | On the board | Review |
|---|---|---|
| Two MP3 decks | 59 s clean, 0 underruns, at `opt-level = 3`; owner listened | [dual MP3](reviews/2026-11-03-dual-mp3-opt3.md) |
| Storage and speed | A read-ahead: 8 KiB per stick read, up to 16 sectors from an SD card; QIO 80 MHz flash; 200 MHz PSRAM | [SD reads](reviews/2026-11-04-sd-multisector.md), [flash](reviews/2026-11-04-flash-qio80.md), [PSRAM](reviews/2026-11-04-psram-200m.md) |
| Track formats | MP3, FLAC; WAV at 16, 24 or 32 bits or float, and AIFF/AIFC (s286), AIFC also big-endian `twos`, `in24` and `in32` and 32-bit float `fl32` (s310); 88.2 and 96 kHz WAV and AIFF halved by a half-band filter, 176.4 and 192 kHz refused (Rekordbox exports only 44.1, 48 and 96 kHz); 88.2 and 96 kHz FLAC halved by the same filter (s288), higher FLAC through the resampler alone | [WAV and AIFF](reviews/2026-12-08-wav24-aiff.md), [hi-res FLAC](reviews/2026-12-08-flac-hires.md) |
| Seeks | Indexed MP3 seeks, untagged VBR included | [MP3 index](reviews/2026-11-04-mp3-seek-index.md), [VBR](reviews/2026-11-05-untagged-vbr-seek.md) |
| Long runs | Soaks of 35 to 42 minutes, and 45 minutes of scripted gestures, 0/0 underruns; logs and counters only, nobody listened | [soak](reviews/2026-11-04-soak-autoplay.md), [every control](reviews/2026-11-06-full-control-soak.md), [stick soak](reviews/2026-11-19-stick-soak.md) |
| Music from USB sticks | Two exFAT sticks, USB 1 and USB 2, behind a hub on the HS port; each deck plays from its own track's stick, and the screen's Library and the Web Remote show one stick at a time. A stick pulled out stops only its decks and shows MEDIA REMOVED; put back, it is read again with no restart; one that is in but cannot be read says why: CHECK VOLUME / USE EXFAT, CATALOG ERROR / CHECK EXPORT or STICK FAILED / PULL IT OUT, and READING / PLEASE WAIT while it is read (s293; only READING seen on the board); its playlists go with it, and the Web Remote's SETUP shows each stick (NO STICK, READING… or its tracks). No SD card. A track loads onto one deck while the other plays: the decoders stop for at most 326 ms of a 1.49 s reserve, 0/0 underruns over 14 loads (s262). A cluster chain that loops ends in an error | [stick behind a hub](reviews/2026-11-19-usb-stick-hub.md), [8 KiB reads](reviews/2026-11-19-stick-8k-reads.md), [put back](reviews/2026-11-25-stick-reinsert.md), [review fixes](reviews/2026-12-04-review-fixes.md), [two sticks](reviews/2026-12-06-two-sticks.md), [review fixes](reviews/2026-12-07-review-fixes.md) |
| Loops and scratch | From a played-audio history, with 5.8 ms crossfades | [loops](reviews/2026-11-05-loops.md), [scratch](reviews/2026-11-05-scratch.md) |
| Censor | Shift + PLAY held on a playing deck plays the history backwards while the deck runs on; the release fades back in 10 ms; the screen shows the backward position (s283) | [Censor](reviews/2026-12-08-censor.md) |
| Beat FX and Pad FX | In the render graph, Delay and the channel switch included (s203); FX page by touch; the Overview's FX column in the effect's colour | [FX](reviews/2026-11-05-fx.md), [FX by touch](reviews/2026-11-12-fx-touch.md), [redesign](reviews/2026-11-22-redesign-on-fill-gap.md) |
| Hot Cues | From Rekordbox, own ones in a flash journal, erased ahead; a bank stays queued until the flash holds it, a failed save is reported, and a failed journal opens again while no deck plays; a bank saved while a load of its deck waits goes with that load (s293) | [Hot Cues](reviews/2026-11-06-hot-cues.md), [erase ahead](reviews/2026-11-13-hot-cue-erase-ahead.md), [page](reviews/2026-11-12-hot-cues-page.md), [review fixes](reviews/2026-12-04-review-fixes.md), [reopen](reviews/2026-12-07-review-fixes.md) |
| Memory cues | Rekordbox memory cues on the lane, the HOT CUES page and the SAMPLER pads; STORE, DELETE and RESET in the MEMORY list, the track's own list kept in the Hot Cue journal (s284); an edit reaches both decks of one track, and a late one does nothing (s289) | [memory cues](reviews/2026-11-17-memory-cues.md), [editing](reviews/2026-12-08-memory-cue-edit.md), [both decks](reviews/2026-12-09-cue-edit-safety.md) |
| FLX4 LEDs | Pad modes, SYNC, PFL, Smart buttons, Beat FX ON | [LEDs](reviews/2026-11-06-controller-leds.md) |
| SYNC and Quantize | Beat sync, continuous SYNC, Quantize | [beat sync](reviews/2026-11-11-beat-sync.md), [continuous](reviews/2026-11-13-continuous-sync.md), [Quantize](reviews/2026-11-12-quantize.md) |
| Master Tempo | Its own keylock; with SYNC, phase within 1 ms | [Master Tempo](reviews/2026-11-13-master-tempo.md), [stops](reviews/2026-11-13-mt-phase.md), [controller](reviews/2026-11-14-mt-on-controller.md), [with SYNC](reviews/2026-11-16-sync-mt-line.md) |
| USB audio fill and the screen | The screen waits for gaps between fills and draws Slint's lines and the lane caches through the PPA from internal RAM; on s170, 5.5 % of Master Tempo fills over 3 ms (s163: 18.3 %), all under 5 ms | [fill contention](reviews/2026-11-21-fill-contention.md), [fill gap](reviews/2026-11-22-fill-gap.md) |
| Deck screen | Slint, with waveforms drawn by Rust; the Midnight Club design since s325 (2026-12-31), larger text in bold on dark neutral surfaces: rekordbox 3-band waveforms with a mint playhead, 814×200 lanes (zoomed in, the lane slopes between the export's columns, a peak stays one pixel wide and its top pixel is blended, since s315: the owner saw blocks) with a phase strip between them (deck 1 coral, deck 2 blue; no offset label since 2026-12-06), taller deck cards with a stripe in their deck's colour and 80-pixel overviews and Hot Cue flags on the overview page; an empty deck's card keeps a loaded one's layout (NO TRACK, 00:00); a tap on a card's overview seeks there (s277), only in the track it shows and to the end of any length (s281); larger PLAY, CUE, MT and Q; Library with ten larger rows, sort buttons, BPM ±4 % and key colours; Croatian letters. The pages can be drawn on the PC (`examples/render_screens.rs`) | [screen](reviews/2026-11-10-deck-screen.md), [palette](reviews/2026-11-21-rust-palette.md), [layout](reviews/2026-11-21-screen-layout.md), [Library filters](reviews/2026-11-21-library-filters.md), [redesign](reviews/2026-11-22-redesign-on-fill-gap.md), [GUI pass](reviews/2026-11-26-gui-pass.md), [Midnight Club](reviews/2026-12-31-midnight-club.md), [letters](reviews/2026-11-13-latin-glyphs.md), [load turns](reviews/2026-12-07-load-turns.md) |
| Screen speed | Big frames 84 → 61 ms (Library), 50 → 41 ms (Settings); the lanes and the phase strip move at every refresh (61 a second); a PPA copy that does not end in 50 ms hands the drawing to the CPU, so the screen cannot stand still on it. Since s305 Slint's own crates are built at opt-level 3: a Library page turn 39.4 ms instead of 47.3, Settings 45.3 ms instead of 54.9. Since s306 dirty rectangles side by side are copied as one: a tap on an empty Hot Cue pad 39–42 ms instead of 206–210 | [draw speed](reviews/2026-11-16-screen-draw-speed.md), [UI pool](reviews/2026-11-16-ui-pool.md), [redesign](reviews/2026-11-22-redesign-on-fill-gap.md), [smooth lanes](reviews/2026-11-25-smooth-lanes.md), [GUI pass](reviews/2026-11-26-gui-pass.md) |
| Playlists and covers | Rekordbox's playlist tree in the Library, each deck's cover; since s293 a cover is read after the decks' audio, in 4 KiB steps from its own queue slot, and waits while a playing deck has less than 250 ms of audio ready | [playlists and covers](reviews/2026-11-16-playlists-covers.md), [media turns](reviews/2026-12-12-media-turns.md) |
| Settings | LOAD LOCK, VINYL/CDJ, brightness, MAIN trim, headphones STEREO or SPLIT (master left, cue right; s287), MAIN OUT on the controller or an external DAC (s298; a PCM5102A plays since 2026-12-22, s317, with no click heard, [wiring](boards/JC1060_PCM5102A_WIRING.md)), screensaver wait, kept on flash | [settings](reviews/2026-11-17-settings.md), [screensaver](reviews/2026-11-21-screensaver.md), [split mono](reviews/2026-12-08-cue-split.md) |
| USB layout and power | Both USB ports are hosts (`--fs-host`, s319): the FLX4 alone on the FS port at full speed, the hub with the sticks on HS, and the board's power on CN2 with no computer attached. Images without the flag run everything on the HS port | [still to come](#still-to-come), [USB topology](boards/JC1060_USB_TOPOLOGY.md) |
| Controllers | The FLX4, the controller of every image on the board, checked control by control on s304 (2026-12-14). The S2 MK3 (s312, beta 3) and the Inpulse 500 (beta 3) have played on it too. Master Volume and Headphone Level start at a quarter only for a knob the profile reports (s308). DDJ-400, DJ2GO2 Touch, S2 MK3, Inpulse 500 and DDJ-SB3 profiles are chosen by VID:PID; of these the S2 MK3 and the Inpulse 500 have run on this hardware. The DDJ-SB3 gets 16-bit audio where its descriptor says 24-bit, and its VINYL button flips the jog setting. Audio for the Inpulse 500 (UAC1 at 44.1 kHz with explicit feedback, native headphones) and the S2 MK3 (UAC2 at high speed, clock negotiated, 125 µs packets) is written and host-tested against their captured descriptors. The S2 MK3 played on s312 (2026-12-19), its headphones 12 dB too quiet at the top of its knob: the deck's −12 dB headphone ceiling now holds only while the deck sets their level (#285), which is in beta 3. On 2027-01-01 the owner played both on beta 3: "sve radi bezprijekorno"; the S2's headphone level was not reported separately. When the deck refuses a controller's audio it logs why. The Web Remote's SETUP lists the profiles | [profiles](reviews/2026-11-21-controller-profiles.md), [in SETUP](reviews/2026-11-25-profiles-and-polish.md), [S2 and Inpulse audio](reviews/2026-11-26-s2-inpulse-audio.md), [DDJ-SB3](reviews/2026-12-08-ddj-sb3.md) |
| Boot screen and screensaver | The owner's wordmark with a shine sliding across it; the screensaver on black with one of the owner's sayings each minute; a press only wakes it, from the screen, the Web Remote or the FLX4 (the owner, 2026-12-12) | [screensaver](reviews/2026-11-21-screensaver.md), [GUI pass](reviews/2026-11-26-gui-pass.md) |
| Wi-Fi and Web Remote | The deck's own network (C6 via ESP-Hosted, 2.12.11 on both sides since s244). A console page that works upright and sideways: overviews, meters, Hot Cues 1–8, EQ knobs, mixer, a library of USB 1 or USB 2, four connections, soft takeover; a SETUP view for the deck's settings and information, the network's password, the controller profiles and firmware updates. A new password goes to the access point first and is kept only once it runs (s309) | [network](reviews/2026-11-15-wifi-in-the-deck-image.md), [takeover](reviews/2026-11-15-fader-takeover.md), [connections](reviews/2026-11-16-web-connections.md), [console](reviews/2026-11-22-web-remote-console.md), [SETUP](reviews/2026-11-25-web-remote-setup.md), [password](reviews/2026-11-25-web-remote-network.md) |
| Clock (RTC) | The Epson RX8025T at 0x32 on I2C0, the touch panel's bus, with a CR1220 backup battery since 2026-12-05: it keeps the time switched off (`vlf=0 valid=1`). The deck sets its clock from it at start; the Web Remote's page sends its own time when the deck's is unset or more than 5 s off, SETUP shows it, and the Wi-Fi report (every 30 s) ends in `clock=` with the time in UTC, or `none` | [review fixes](reviews/2026-12-04-review-fixes.md) |
| Firmware updates | A `.ddjota` bundle signed with the owner's Ruzina key (`ruz-001`), sent from SETUP into the app slot the deck is not running (two 6 MiB slots); kept once its Web Remote listens again, else the bootloader goes back. Upload, keep and rollback tried on s210 to s213; UPDATING FIRMWARE stands still on screen while the slot is written. Since s247 a new image is kept only at a moment no deck plays. Since s260 an update holds the decks, a second upload at once is refused, and the restart waits for the install's answer. Since s292 only a newer build installs without the owner's word. Since s310 a malformed length is answered 400 and one longer than any bundle 413, before the body is read | [OTA](reviews/2026-11-25-web-remote-ota.md), [keep waits](reviews/2026-12-02-ota-keep-waits.md), [GUI pass](reviews/2026-11-26-gui-pass.md), [review fixes](reviews/2026-12-04-review-fixes.md) |

## Still to come

- **The final layout** is done (planned with the owner 2026-11-26, on the board since
  2026-12-23, s319): the board's power on CN2, the FLX4 alone on the FS port, and a hub on
  the HS port for **two music sticks**. Before it, the FLX4 and both sticks shared the hub
  on the HS port. The console is on UART0 (CN2, GPIO37/38, 921600 baud; see the
  [UART0 service link](boards/JC1060_UART0_SERVICE.md)). Its steps:
  1. **The supply:** done. There is no USB meter, so it was checked by load:
     - 2026-12-02, s254f (`--full-brightness`): 17 minutes on the PC's USB power at 100 %
       brightness with the FLX4 and a stick on the hub, both decks playing and loading: no
       reset, no brownout, no USB drop ([review](reviews/2026-12-02-full-brightness.md)). The
       50 % brightness cap is gone since.
     - 2026-12-08, s281: 11 minutes on the PC's port with the hub, the FLX4 and both sticks,
       the hub's own supply unplugged: no reset, no USB drop, 0/0 underruns
       ([hub unpowered](reviews/2026-12-08-hub-unpowered.md)).
     - 2026-12-22, s317 on CN2's power, no PC on the board: 20 minutes with the FLX4 and one
       stick on the hub, about 17 of them at 100 % brightness and 8 with both decks playing.
       No reset, no Wi-Fi or USB drop, and the owner found CN2's connector not hot.
     - 2026-12-23, s319 on CN2's power: 15 minutes at 100 % brightness with the FLX4 on the FS
       port and both sticks on the hub, no reset.

     Everything on either port's VBUS comes straight from `USB5V_IN`, with no current limit
     ([USB topology](boards/JC1060_USB_TOPOLOGY.md#vbus-and-power)), and all of it runs
     through CN2's MX1.25 connector, commonly rated about 1 A a contact. The FLX4 asks for up
     to 500 mA, a stick 100 to 300 mA. Never two live 5 V sources on `USB5V_IN`: no computer
     on either USB-C port while CN2 is powered.
  2. **Both USB ports as hosts:** done (#284). The build flag `--fs-host` installs esp-usb on
     both P4 controllers (`peripheral_map = BIT0 | BIT1`, `main/usb_host_enum.c`): HS for the
     hub with the sticks, FS for the controller. Images without it install on HS alone, as
     before. What it takes:
     - **The console:** the FS PHY leaves USB Serial/JTAG, so COM3 and its copy of the console
       go (`sdkconfig.fs-host.defaults`). The console stays on UART0, and images come by OTA,
       or over UART0 with BOOT.
     - **The pins:** the P4 puts its FS host on GPIO26/27 (UART1 here) unless told otherwise;
       the flag moves it to the FS connector's GPIO24/25.
     - **A FIFO split per port:** esp-usb ignores a custom split on two ports, and its own
       leaves the FS port's periodic OUT 128 bytes, under the FLX4's 384-byte packet. A small
       change to the vendored esp-usb lets each port take its own
       ([notice](../firmware-idf/legacy-jc1060/third_party/esp-usb-NOTICE.md)): HS keeps the
       deck's, FS gets 576 bytes of periodic OUT (`usb_fifo_plan_fs`). The log prints both
       (`S6_USB_FIFO port=HS` and `port=FS`).
     - **What went wrong on s318:** the FLX4's MIDI worked, but no track could be loaded and
       the decks stayed IDLE. A load is taken in the audio fill, which runs only while the
       controller's audio streams. The FS split wanted 228 FIFO lines, and the FS controller
       has about 200 (256 less those it keeps; worked out, not read from a log), so esp-usb's
       own split applied. It now needs 196, and s319 plays.
  3. **The FLX4 at full speed on the FS port:** done. Its audio (4 channels, 48 kHz, 16 bit,
     384 bytes a millisecond) fits a full-speed isochronous endpoint (up to 1023), and on
     s319 both decks play through it. The UAC code chooses by speed
     (`ruzina_legacy_uac_select`). A UAC2 controller (the S2 MK3) is refused at full speed, so
     it needs the HS port.
  4. **Two sticks:** done ([two sticks](reviews/2026-12-06-two-sticks.md)), at first with the
     FLX4 on the same hub. The sticks must be high-speed: a full-speed one behind the hub has
     no transaction translator. In order, one PR each:
     1. Done in #206: two slots in `main/usb_msc.inc`, each stick its own device,
        transfers and semaphores, the first plugged in USB 1; a stick never taken as the
        controller. A USB 3 stick behind the hub needs 100 ms after its port reset
        (`CONFIG_USB_HOST_EXT_PORT_RESET_RECOVERY_DELAY_MS`); at the default 30 ms it
        failed to enumerate.
     2. Done in #207: a transport per source, an owner task and a read queue for each
        slot. USB 2 is read once (its first sector) and is otherwise left alone.
     3. In three parts:
        1. Done in #208: a stick pulled out during a read no longer restarts the app when
           it comes back: only a transfer left in flight does (s265 showed the restart).
        2. Done in #209: a mount and a Rekordbox catalog for USB 2, read while the decks
           play (189 tracks in 0.7 s on s267, 0/0 underruns with a deck playing).
        3. Each deck decodes from its own track's stick, and a stick pulled out stops
           only the decks playing from it. In two parts:
           1. Done in #210: the engine (a session per stick, a load names its stick, a
              stick gone stops only its decks).
           2. Done in #211: the client task (`idf_media_bridge/sticks.rs`): one task for
              both sticks and both decks for its whole life. Each stick's session starts
              once its catalog is in; a track's cues and screen view are read at its load,
              not in a pass at boot.
     4. Done in #212: the screen's Library: USB 1 / USB 2, as on a CDJ, with each stick's playlists.
        USB 1 and USB 2 sit under PLAYLIST; the Library shows one stick's tracks and
        playlists, and LOAD on the controller or the page loads from it. A stick that is
        not in is grey; one pulled out shows MEDIA REMOVED. The C display, the soak DJ and
        the Settings page's track count followed in #218.
     5. Done in #213: the Web Remote: the source in its library, status and loads. Each stick has its
        own listing and revision (`/api/library?source=2`, `library_revisions` in the
        status), a load names its stick (`source=2` with that stick's revision), and each
        deck reports the stick its track came from. The page has a USB 1 / USB 2 switch
        above the search. A stick pulled out takes only its own listing away.
     6. Done on s272 (2026-12-06): each stick pulled out while the other played, from the
        screen and the Web Remote; 0/0 underruns, no restart. The 690 ms stall at boot is
        fixed in #217 (131 ms on s275); #218 decodes covers on their own task and slices the
        catalog import (60 to 74 ms on s277, [load turns](reviews/2026-12-07-load-turns.md)).
        Since `01accdaa` (R8) a cover is read after the decks' audio, from its own queue
        slot in 4 KiB steps: on s293 a cover job took 58 to 123 ms in all, with no break in
        the sound ([media turns](reviews/2026-12-12-media-turns.md#on-the-board-s293-2026-12-13)).
- **Headphones on a second DAC** (TLV320DAC3100): not started; see the [external audio plan](boards/JC1060_EXTERNAL_AUDIO_PLAN.md).
- **Other controllers on hardware:**
  - **Inpulse 500:** a full-speed device, so on the FS port with `--fs-host`, whose FIFO
    split holds its 540-byte packet; without the flag directly on the HS port. Never behind
    the hub: esp-usb has no transaction translator. Expect
    `rate=44100` and `usb_uac_feedback ep=81` with its counters. It played on beta 3 on
    2027-01-01, with no log.
  - **S2 MK3:** on the HS port, since its audio needs high speed; it played on s312 and, on 2027-01-01, on beta 3. In MIDI mode (hold left FLX while plugging it in). Expect
    `usb_uac_clock … state=READY` and `packets_per_transfer=48`. Watch `packet_errors`:
    the donor saw HS ISO loss and a bus drop under jog use.
  - **DDJ-400 and DJ2GO2 Touch:** neither has been tried.
  - **DDJ-SB3:** full speed, so on the FS port with `--fs-host`. Expect `usb_uac select` with
    sample bytes 2 at 48 kHz; the donor heard it clean at 44.1 kHz only.

## Open

- **USB audio fill:** no underruns, and since the fill gap every measured Master Tempo
  fill stays under 5 ms. Some still go over the 3 ms target. Each figure belongs to its
  own image and workload:
  - **s170, profile image, gate always on** (the soak DJ, then Master Tempo on both decks,
    15 minutes; [fill gap](reviews/2026-11-22-fill-gap.md)): 5.5 % over 3 ms, longest
    4168 µs.
  - **s184p, profile image, gate limited to the frame's slot** (the first minutes of a
    run): 22 % over 3 ms, longest 4.6 ms
    ([redesign on the fill gap](reviews/2026-11-22-redesign-on-fill-gap.md)).
  - **s189p, profile image of main `fd4cbb7`** (15 minutes): 15.3 % over 3 ms, longest
    4.24 ms.
  - **s197p, profile image with smooth lanes** (8 minutes, 4 without Master Tempo and 4
    with it; [smooth lanes](reviews/2026-11-25-smooth-lanes.md)): 13.5 % over 3 ms,
    longest 4.81 ms.
  - **s208p, profile image of #173** (10 minutes, Master Tempo for the last part;
    [profiles and fixes](reviews/2026-11-25-profiles-and-polish.md)): Master Tempo fills
    13.1 % over 3 ms, longest 5.14 ms; plain fills 0.1 %, longest 3.94 ms.
  - **s230p, profile image of main `9e1dec8`** (the GUI pass; 8 minutes, two 44.1 kHz
    tracks, no FX, on the overview, 4 minutes without Master Tempo and 4 with it):
    Master Tempo fills 7.6 % over 3 ms, longest 4.37 ms; plain fills 0.2 %, longest
    3.85 ms; 0/0 underruns, no lane misses. Slint now takes about 3.2 ms a frame on the
    overview (s208p: 0.14 ms), about 58 frames a second; the lanes are copied at every
    refresh. A first run with a 48 kHz track and the Library open is not comparable
    (20.3 % over 3 ms, longest 4.74 ms).
  - **s252p, profile image with the decoder gap** (8 minutes, 4 without Master Tempo and
    4 with it; [decoder gap](reviews/2026-12-02-decoder-fill-gap.md)): Master Tempo fills
    1.7 % over 3 ms (s251p, main: 15.1 %), longest 3727 µs (4036); 0/0 underruns. The
    decoders now wait for a gap between fills, as the screen does.
  - **Play images s293 to s317** (no profiler; each run on the board is under its image
    above): 0/0 underruns in every run. s318 and s319 gave no serial log. Where it was read, the longest fill was 2.1 to
    3.2 ms, except one of 32 to 34 ms at the boot of s304, s311 and s314, at the flash
    write that kept the new image while the FLX4 already streamed.
- **Screen:**
  - The lanes and the phase strip move at every refresh
    ([smooth lanes](reviews/2026-11-25-smooth-lanes.md)).
  - Loops, zooms and the pitch fader keep the lanes moving: each lane has a spare cache
    (s199p).
  - No lane misses on s208p (they were about once in 80 s), and putting the stick back no
    longer lengthens a fill ([profiles and fixes](reviews/2026-11-25-profiles-and-polish.md)).
  - Slint's scene preparation was 16 to 26 ms of a big frame (Library, Settings). Since
    s305 Slint's own crates are built at opt-level 3, which takes 7 to 10 % off a whole
    page.
  - A tap on an empty Hot Cue pad drew 410 rows in three ranges a line, each copied by
    the PPA alone: 206 ms on s304. Since s306 ranges side by side go as one: 39–42 ms.
  - A step of the Library's selection drew every row from the selected one down to the
    count under the buttons ("3 / 25"): Slint merged the two into one dirty rectangle,
    44 to 60 ms a step (s208p, s230p). The count now waits for a frame without row
    changes; on s231p no step went over 30 ms. A whole page (a page turn, opening the
    Library) still takes 60 to 96 ms, about half of it the scene's preparation.
  - Since s233p the PPA copies a band of Slint's lines while the next band is drawn in the
    other half of the strip ([big frames](reviews/2026-11-26-big-frames.md)): a page turn
    55 ms (s231p 63), opening the Library 80 ms (s231p 89). Of a page turn's 29 ms of
    preparation, the dirty tracking over the whole item tree takes 14 ms and the items
    12 ms, 7.6 ms of it the texts (events 50 to 52).
  - Since s246p every Text that can change has a height, so a page turn no longer
    measures its texts in the dirty tracking: a page turn 43.8 ms (s245p 55.8), its dirty
    tracking 3.2 ms (14.4) ([text heights](reviews/2026-11-27-slint-text-heights.md)).
    Opening the Library is unchanged at about 70 ms.
  - A PPA copy that never ended stood the screen still under the screensaver's shine
    (s214). Copies are now waited for 50 ms at most, then the CPU draws; the boot screen,
    screensaver and UPDATING FIRMWARE are drawn by the CPU
    ([GUI pass](reviews/2026-11-26-gui-pass.md)).
- **Final USB layout, not measured:** the fills and underruns with the FLX4 on the FS port.
  That needs a serial log: an adapter on CN2's TX0 and GND while the supply feeds VIN
  ([service link](boards/JC1060_UART0_SERVICE.md#a-log-while-cn2-carries-the-power)).
- **S2 MK3 and Inpulse 500:** both played on beta 3 on 2027-01-01 without a fault, by ear.
  Not reported one by one: the S2's headphone level (#285), its run on the HS hub beside the
  sticks, and EXT DAC reading UNAVAILABLE. Their fills and packet errors are not measured.
- **Hub:** a stick seated badly attaches at full speed and stops the hub's events until a
  warm restart.
- **Boot:** on the hub, the FLX4 drops and enumerates again once at every boot
  (`Enqueue URB error: ESP_ERR_INVALID_STATE`); it then works. Not known on the FS port.
- **Left from the outside reviews:** V-06 of 2026-12-14, the recovery of an audio stream
  with feedback. It needs a fault in the stream of a Hercules or an S2; none was reported on
  2027-01-01.
- **SD (SD build only):** an SD clock failure at the first boot after a flash.
  - Since s132 the card is tried three times ([retry](reviews/2026-11-18-sd-retry.md)).
    This has not yet been seen working on a failing boot.
  - Since s116 the failure no longer takes the Wi-Fi's slot down with it
    ([SD slot](reviews/2026-11-16-sd-slot-teardown.md)).
- **Web Remote:**
  - SETUP covers the deck's settings, its network's password, a list of the controller profiles and firmware updates; profiles cannot be uploaded, and the network's name stays.
  - Firmware updates: a `.ddjota` bundle signed with the Ruzina key (`ruz-001`) goes to the slot the deck is not running, with rollback (tried on s210 to s213; every image since has come this way). During an upload the screen shows UPDATING FIRMWARE and USB audio stalls; there is no pull from a server.
  - The C6's firmware: since s328 the deck carries ESP-Hosted 2.12.11 for it and writes it at start over an older one ([how](boards/JC1060_C6_WIFI_FIRMWARE.md)). The update has run on the PC only, against a made-up C6; on the board s328 rightly left the owner's C6 alone, which has 2.12.11 already. Whether the factory's 2.3.2 takes it is not known.
  - The network's default password is a build setting; the owner's own is kept in NVS.

## Evidence layers

- **Physical:** the JC1060 above, on the legacy path, each with its image and its kind of
  evidence (log and counters, the owner's observation, or both).
- **Host:** [`firmware-rust`](../firmware-rust/README.md), the shared crates' tests.
- **Native `esp-hal` firmware and the desktop simulator** (silicon rev 302 and up), in
  [ruzina-apta](https://github.com/dvucinozd/ruzina-apta) since 2026-12-11: compiles only; this unit is rev103.
- **The JC8012:** not qualified.

The bring-up campaign of 2026-11-01 to 2026-11-03 (s07, history 44) is
[archived](reviews/2026-11-03-checkpoint-archive.md).

## Native/shared host matrix — historical pre-legacy integration snapshot

The native firmware and the simulator this table names moved to
[ruzina-apta](https://github.com/dvucinozd/ruzina-apta) on 2026-12-11.

The table below describes the native/shared owners and simulator. Its target
and hardware columns do not erase the later legacy adapter evidence above.
Use dated per-image reports for legacy physical observations.

PASS = verified at the named layer; PARTIAL = some implementation/wiring only;
OPEN = required work remains; NOT RUN = no physical execution evidence;
N/A = outside the named component. A host PASS never implies hardware PASS.

| RP / component | Shared logic / host tests | Simulator wired | Target | Hardware | Next gate / evidence entry |
|---|---|---|---|---|---|
| 01 PDB title | PASS | PASS demo catalog | compile-only owners | NOT RUN | Real MSC/import; media-import fixtures |
| 02 S3CP v2/v3/v4 | PASS | PASS HTTP→install→rescan over RAM | compile-only owners | NOT RUN | Real controller MIDI/LED/initialization and storage |
| 03 CUE / VINYL / CDJ | PASS | PASS state/transport | compile-only owners | NOT RUN | Physical MIDI/audio; deck tests |
| 04 Load admission | PASS | PASS | compile-only owners | NOT RUN | Real queue/race timing; load-admission tests |
| 05 Memory/loop/source cues | PASS | PASS | compile-only owners | NOT RUN | Audible loop/preview acceptance; deck/runtime tests |
| 06 Playlists | PASS | PASS demo tree | compile-only owners | NOT RUN | Real export import; catalog/browser tests |
| 07 Artwork / PWV4 | PASS | PASS cover/waveform | inactive display contracts | NOT RUN | Panel/PSRAM and actual media; UI goldens |
| 08 MP3 index/seek | PASS | N/A: Session has no audio DSP | compile-only owner | NOT RUN | Broker fairness/latency; codec_streams tests |
| 09 UAC / MAIN clock | PASS contracts | N/A: no USB device transport | standalone crate check; no driver | NOT RUN | Physical USB adapter, descriptor capture, listening |
| 10 USB roles / MAIN changes | PASS contracts | PARTIAL state/demo | no board role activation | NOT RUN | Port/power map and teardown receipts |
| 11 Settings | PASS fake flash / power cuts | PASS HTTP config and RAM-backed flash | standalone crate; no board flash owner | NOT RUN | Durable target adapter |
| 12 Web/C6 | PASS HTTP / upload leases / async JS | PASS settings/profile/resources/log APIs | standalone no_std core; no C6 driver | NOT RUN | C6 network and TLS |
| 13 Signed OTA | PASS incremental HTTP→fake A/B and rollback | Firmware metadata; upload 503 without trust/slot adapter | standalone crate; no flash/TLS adapter | NOT RUN natively; the legacy JC1060 has the slot adapter, upload, keep and rollback ([OTA](reviews/2026-11-25-web-remote-ota.md)) | Native trust/slot adapter; pull and TLS |
| 14 Resources / regression | PASS bounded contracts | PASS Health + resources/log snapshots | runtime-health compile-only | NOT RUN | Measured board budgets; heap values explicitly unavailable |
| 15 Reconnect fencing | PASS | PARTIAL synthetic media lifecycle | compile-only owners | NOT RUN | Real attach/detach/recovery stress |
| 16 Headphone gain | PASS packer/render contracts | N/A: no audible output | no physical UAC packer wiring | NOT RUN | Per-controller channel map/level/listening |
| 17 MT starvation/cache | PASS synthetic regressions | N/A: no audio DSP | compile-only owners | NOT RUN | Guition timing/cache/DMA budgets |
| 18 Import/transport edges | PASS fixtures | PARTIAL demo/session | compile-only owners | NOT RUN | Real export/controller acceptance |
| 19 Extra controllers | OPEN optional | OPEN | OPEN | NOT RUN | Absolute PFL semantics if latching controller enters R1 |
| 20 Pro DJ Link | OPEN optional | OPEN | OPEN | NOT RUN | Separate scoped contract; not phase A |

Guition board selection starts the scheduler and optional diagnostics. It does
not start the product USB/storage/audio owners. `integration-check` compiles
owner modules and intentionally cannot be combined with a board selector.
Standalone crate compilation does not establish a firmware dependency or wiring.

The simulator uses fixed demonstration tracks and per-process RAM settings;
Session controls do not render audible DSP. Decoder/render/packer tests run
separately against actual shared audio logic. `/`, assets, `/api/status`,
`/api/control`, `/api/library`, `/api/load`, profile/config upload and management
GET routes are implemented. Upload bodies are bounded, single-flight and
cancelled on deadline/EOF. Recording routes remain 501. The demo OTA upload
returns 503 because no trust/project/slot adapter has been selected; its full
HTTP→incremental install→boot/rollback path is tested with explicit synthetic
trust and the A/B device model in ruzina-ota.
Recorder remains outside R1; APTA remains OFF/unmerged for the product.

Remaining host/acceptance work includes permitted real-export/capture fixtures
and selecting the product OTA trust/project/slot adapter. The phase B log names
the implemented composition tests and remaining boundaries. Physical work follows
phase C after unit identity, backup and recovery.
Both Guition models need independent qualification. Headphones always remain on
the controller while an initialized external DAC may take stereo MAIN.
