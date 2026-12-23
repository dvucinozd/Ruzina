# Vendored Slint software renderer (`i-slint-renderer-software` 1.18.1)

`i-slint-renderer-software-1.18.1/` holds the crates.io package of the same name and
version, the one `slint =1.18.1` already locked. `rust-core/Cargo.toml` puts it in place
of the registry copy with `[patch.crates-io]`.
- Copied from the local cargo registry. Nothing was downloaded for it.
- The package's `.cargo-ok`, `.cargo_vcs_info.json` and `Cargo.lock` are left out.
- **License:** as upstream: `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR
  LicenseRef-Slint-Software-3.0`, the texts in its `LICENSES/`. The firmware uses
  Slint under GPL-3.0-only, like [Ruzina itself](../../../THIRD_PARTY.md).
- **Per-file SHA-256** of all 17 files as upstream ships them: `upstream-files.json`. The
  changed files' upstream and patched digests are pinned in
  `tools/source_budget/vendor-patch.json`; `tools/source_budget/verify_vendor.py` checks
  both in CI.

## The changes

Two files, each change under a `Ruzina (JC1060 deck screen)` comment (or a
`Ruzina (JC1060 deck screen):` doc comment).

### Glyphs at their own size

`draw_functions.rs`, in `draw_texture_line`, under a `Ruzina (JC1060 deck screen)`
comment: a fast path for a glyph drawn at its own size.
- **When it applies:** an alpha map, no rotation, one source pixel per target pixel, and
  whole-pixel offsets. Text on the deck screen always meets these.
- **What it does:** it reads the glyph's row directly. It skips clear pixels and writes
  solid ones without blending.
- **What it drops:** the general path steps through the source in fixed point, with
  divisions and remainders for tiling, for every glyph on every line.
- **Fallback:** anything else, or a row the fast path cannot read in full, takes the
  general path as before.
- **Same pixels:** on the host, the Overview, Library, Hot Cues and Settings pages drew
  the same pixels (frame checksums) with and without the change.

On the host, at `opt-level = 3`:
- a full Library page drew in about 660 µs instead of about 818 µs;
- Settings drew in 150 µs instead of 174 µs.

### A glyph's edge pixels

Also in that fast path: a pixel a glyph only partly covers gets its color premultiplied
by the coverage without `PremultipliedRgbaColor::premultiply`.
- **How:** red and blue share one 32-bit multiply (a 16-bit half each), green takes its
  own, and each division by 255 is `(x + 1 + (x >> 8)) >> 8`, exact for any product of
  two bytes. The pixel then blends as before.
- **Same pixels:** the test `glyph_edge_premultiply_is_exact` compares every color byte
  and coverage with the division, and every coverage and alpha with `premultiply`; on the
  host the deck's eight screens (`render_screens`) hashed the same with and without it.
- **On the host:** a Library page turn's lines took about 234 µs instead of 281 µs
  (medians of five alternating runs).
- **On the board:** a Library page turn's lines took 15.1 ms instead of 16.1 ms (means of
  24 and 20 turns, s256p against s255p, ranges apart); the whole turn, about 43.8 ms,
  barely moved, since preparing the scene and copying take the rest.

### Timing the scene's preparation

`lib.rs`: `SoftwareRenderer::set_probe_clock` gives the renderer a clock, and
`SoftwareRenderer::scene_prep` returns where the last `render_by_line` call's preparation
of the scene went (`ScenePrep`):
- the dirty tracking over the whole item tree;
- going over the items to make the scene's commands, and of that, the texts;
- sorting the commands by line;
- the texts gone over and their glyphs.

Without a clock nothing is timed and the drawing is unchanged; with one it reads the clock
about twice per text. The deck screen logs these parts for its slow frames (events 50 to
52).

### Rectangles side by side drawn as one

`lib.rs`, in `prepare_scene`: `join_side_by_side` joins each two rectangles of the dirty
region that share rows into the rectangle around them, when that adds no more than
`JOIN_PIXELS_PER_ROW` (2048) pixels for each row they share.
- **Why:** rectangles side by side give each line of their rows a range of its own. The
  board's lines (`ruzina-screen-lines`) gather the lines of one range into blocks for the
  PPA, so with several ranges per line every range of every line went alone, about
  120 µs each. A tap on an empty Hot Cue pad on s304 drew 410 rows in three ranges, and
  copying them took 150 ms of a 206 ms frame.
- **Same pixels:** what it adds was drawn before and is drawn the same. On the host,
  `render_screens` checks that the frame drawn in parts matches the whole screen drawn
  anew after 1000 Library page turns and after 200 Hot Cue taps; the test
  `join_side_by_side_joins_what_shares_rows_cheaply` covers the rule.
- **On the host:** a Hot Cue tap drew 410 ranges instead of 1230.

To move to a newer Slint, copy that version's package and carry these changes over, or
drop the fast path if upstream draws glyphs at their own size without the general path.
