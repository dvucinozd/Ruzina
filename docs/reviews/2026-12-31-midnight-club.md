# The deck screen and the Web Remote redrawn: Midnight Club

Date: 2026-12-31. Branch: `ogranak/midnight-club`, from main `7d3cc697`.

The owner locked one design, "Midnight Club Precision", for the JC1060's screen and for
the Web Remote, and handed over a draft of every page. This record covers what was built
from them, what differs from the drafts and why, and what was checked.

## The palette

- **Surfaces:** canvas `#0B0D11`, cards `#14171F`, buttons `#1E232E`, hairlines `#262C3A`.
- **Pigments:** coral `#F26430` (deck 1), cobalt `#4C8DFF` (deck 2), mint `#34D399` (what
  runs or fits), amber `#F0B429` (CUE, tempo, sorting, warnings).
- **What is on** takes a dark tint of its pigment and a 2 px border, never a full fill.
- **Waveforms:** lows cobalt, mids amber, highs white; the playhead and bar triangles mint.
- **Hot Cues:** A to D coral, cobalt, mint, amber, and E to H the same again.

[The palette picture](../palette/ruzina-screen-palette.png) has every colour as written and
as the RGB565 panel shows it.

## The deck screen

`rust-core/ui/overview.slint` and the colours in `rust-core/src/slint_ui.rs`.

- **Overview:** each deck's badge, PLAY, CUE, cover and meter sit on one card; PLAY has a
  status light. The deck cards have a stripe in the deck's colour, and the time left and
  the tempo are the large numbers.
- **Library:** ten rows of 42 pixels, titles at 18 px bold, a badge on a track that is on a
  deck, and larger buttons on the right.
- **Hot Cues:** two cards of eight tall pads, the letter large at the bottom right.
- **Beat FX:** three zones: the effects with icons over the channels, the beat over the
  depth slider, and one tall FX ON.
- **Settings:** the sticks and decks in one strip, seven settings with 40-pixel buttons,
  the figures at the right. The limiter is mint at 0 samples and amber above it; the last
  restart is amber when it was not a switch-on, a reset or the firmware's own.
- **Bold text:** the Slint compiler embeds only a family's first face, so bold was drawn
  as regular before. `build.rs` now embeds DejaVu Sans regular and bold from `ui/fonts`.

**Unchanged:** the rectangles Rust draws in, their compile-time checks, every callback and
property, and the height on every Text that can change.

**Different from the drafts:**

- The waveforms and overviews keep their places and sizes, which the drafts moved a little.
- The Library keeps ten rows, as its paging needs, where the draft has eight.
- The playhead is mint; one table of the handoff has it white.
- Settings no longer shows the audio buffered per deck: the strip has no room for it.

## The Web Remote

`firmware-rust/crates/ruzina-web/web`: the page, its style and its script. The routes, the
JSON and the Rust side are unchanged, and nothing is loaded from outside the deck.

- **Wide screens** show both decks, their pads and the mixer at once.
- **Phones** have DECKS, MIXER, LIBRARY and SETUP; a deck's controls fit without scrolling.
- **The knobs** show their value, the Library marks the tracks on the decks, and a message
  goes away after 8 s.
- `style.css` is 34 KB; the handoff's goal was 28 KB. The largest file, which sets the
  server's buffer, is the script at 39 KB, under its goal of 42 KB.

## Checked

- **Web Remote:** 27 page tests; the crate's 35 and 13 tests; clippy. In a browser with a
  pretend deck at 1280×800, 768×1024, 390×844, 360×740 and 844×390: no sideways scrolling,
  no script errors, no outside requests.
- **Deck screen:** every page drawn on the PC with the board's renderer and compared with
  the drafts; a partly redrawn page matches a whole one. The host tests and clippy of every
  build the CI has, and the Python tool tests.
- **On the board:** s325, built from `f15e0344`, started and ran 4269 s with no reset, with
  no sticks and no controller attached, and served the new page. Then the owner looked at
  the waveforms and the Library with real tracks, played both decks and switched the deck
  off and on: "sve je uredno".
- **Not measured:** the frame times while both decks play. Bold text covers more pixels than
  regular.

## After the first image

The two fixes are in s326, on the board since 2026-12-31. The owner: "vumetri su sad odvojeni i
sve radi".

- **The Overview's meters:** the owner saw them overlap the buttons. They stood 2 pixels
  from PLAY and CUE, and their mint ran into PLAY's mint border. The buttons, the badge and
  the meters are 2 pixels narrower, which leaves 6 pixels between them.
- **CLEAR on an upright phone:** the DECKS view did not show it, and 4B LOOP always sets a
  new loop, so a loop could not be ended there. CLEAR is back beside 4B LOOP, under SYNC,
  and everything still fits at 390×844 and 360×740. A page test guards it.
- **The page rail's icons:** the owner asked for the last two to change places. The gear now
  opens Beat FX and the faders open Settings (after s326).
- **The pictures** in the manual, the README and the website show the new design. The deck's
  render has the new Overview put on its screen, not a new render.
