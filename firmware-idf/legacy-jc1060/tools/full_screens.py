"""Whole deck screens for the manual and the README.

`rust-core/examples/render_screens.rs` draws the pages with the board's Slint renderer,
but what Rust draws itself on the board (the lanes, the phase strip, the meters and the
overviews, `rust-core/src/slint_ui.rs`) is left as the page's background. This tool adds
those parts to the overview, Library, Hot Cues, Settings and FX pages and to the Hot Cues
page with MEMORY open, with slint_ui.rs's areas, colours and drawing rules, from a
made-up 3-band waveform. The decks match render_screens.rs's demo texts: deck 1 at 01:23
of 6:19 in a 4-beat loop with Hot Cues A, B and D, deck 2 at 03:05 of 5:46 following it
with SYNC, with Hot Cues C and E.

The constants below are copies of slint_ui.rs's: change them with it.

    cd firmware-idf/legacy-jc1060/rust-core
    cargo run --example render_screens --features "idf-soak-autoplay idf-slint-ui" -- /abs/pages
    python ../tools/full_screens.py /abs/pages ../../../docs/manual --webp

Without --webp the screens are written as PNG (both need Pillow) or, without Pillow, as
PPM.
"""
import argparse
import math
import random
from pathlib import Path

W, H = 1024, 600
LANE_W, LANE_H, LANES_X = 814, 200, 129
LANES = [(LANES_X, 8), (LANES_X, 232)]
MINIS = [(60, 510, 466, 80), (546, 510, 466, 80)]
MINIS_COVERED = [(60, 548, 466, 45), (546, 548, 466, 45)]
METERS = [(117, 38, 10, 140), (117, 262, 10, 140)]
PHASE = (LANES_X, 208, LANE_W, 24)
PX = LANE_W // 2  # the playhead's middle column
RATE = 150  # detail columns a second, as rekordbox's PWV5
TIP_LOUDNESS = 26
ZOOM_BEATS = 16  # deck_view's default zoom

# The pages render_screens.rs writes, and the names the manual uses for them.
PAGES = {
    "overview": "screen-overview",
    "library": "screen-library",
    "cues": "screen-hot-cues",
    "cues-memory": "screen-memory-cues",
    "settings": "screen-settings",
    "fx": "screen-beat-fx",
}


def c565(value):
    """A colour as the panel shows it: through RGB565."""
    r5, g6, b5 = (value >> 19) & 31, (value >> 10) & 63, (value >> 3) & 31
    return (r5 << 3 | r5 >> 2, g6 << 2 | g6 >> 4, b5 << 3 | b5 >> 2)


BACKGROUND = c565(0x000000)
BEAT_LINE = c565(0x38251E)
BAR_LINE = c565(0x574B45)
PLAYHEAD = c565(0x39FF14)
LOWS, MIDS, HIGHS = c565(0x2F6BFF), c565(0xE0A040), c565(0xF5F0ED)
TIP = c565(0xF5F0ED)
BAR_CAP = c565(0x39FF14)
MEMORY = c565(0xF5F0ED)
LOOP_EDGE, LOOP_SHADE = c565(0xFF7700), c565(0x301C00)
PLAYED_SHADE = c565(0x38251E)
CUES = [c565(v) for v in (0x00FF66, 0x00E5FF, 0xFF0033, 0xFFD600,
                          0xA259FF, 0xFF2EC4, 0x2F6BFF, 0xB6FF00)]
PHASE_BACK, PHASE_MIDDLE = c565(0x202020), c565(0x404040)
PHASE_TICKS = [c565(0xFF0033), c565(0x0066FF)]
PHASE_PLAYHEAD = c565(0xF5F0ED)
METER_OFF, METER_GREEN = c565(0x2A1B14), c565(0x39FF14)
METER_AMBER, METER_RED = c565(0xE6193C), c565(0xFF0033)
PANEL = c565(0x000000)


class Frame:
    """An RGB picture of the screen."""

    def __init__(self, pixels):
        self.pixels = bytearray(pixels)

    @classmethod
    def read_ppm(cls, path):
        data = Path(path).read_bytes()
        fields, at = [], 0
        while len(fields) < 4:
            while data[at:at + 1].isspace():
                at += 1
            end = at
            while not data[end:end + 1].isspace():
                end += 1
            fields.append(data[at:end])
            at = end
        if fields[0] != b"P6" or (int(fields[1]), int(fields[2])) != (W, H):
            raise ValueError(f"{path}: not a {W}x{H} P6 picture")
        return cls(data[at + 1:at + 1 + W * H * 3])

    def set(self, x, y, rgb):
        at = (y * W + x) * 3
        self.pixels[at:at + 3] = bytes(rgb)

    def get(self, x, y):
        at = (y * W + x) * 3
        return tuple(self.pixels[at:at + 3])

    def save(self, path, fmt):
        path = Path(path)
        if fmt == "ppm":
            path.write_bytes(f"P6\n{W} {H}\n255\n".encode() + bytes(self.pixels))
            return
        from PIL import Image

        image = Image.frombytes("RGB", (W, H), bytes(self.pixels))
        if fmt == "webp":
            image.save(path, "WEBP", quality=90, method=6)
        else:
            image.save(path)


class Deck:
    """A demo deck: its track's made-up waveform and beat grid, its marks and playhead."""

    def __init__(self, seed, bpm, pitch, duration_ms, position_ms, cues, memory, looped, lit):
        self.bpm, self.pitch = bpm, pitch
        self.duration_ms, self.position_ms = duration_ms, position_ms
        self.cues, self.memory, self.looped, self.lit = cues, memory, looped, lit
        beat = 60_000 / bpm
        self.beats = [(int(i * beat), i % 4) for i in range(int(duration_ms / beat) + 1)]
        rnd = random.Random(seed)
        # A dance track: a kick on every beat, an off-beat hat, a wandering body, and a
        # four-bar break every 32 bars; each column takes its strongest band's colour.
        self.detail = []
        body = 0.45
        for c in range(duration_ms * RATE // 1000):
            t = c * 1000 / RATE
            ph = (t % beat) / beat
            breaking = 16 <= (int(t / beat) // 4) % 32 < 20
            body += (0.42 - body) * 0.02 + (rnd.random() - 0.5) * 0.06
            body = min(0.62, max(0.22, body))
            grain = body * (0.75 + 0.5 * rnd.random())
            kick = 0 if breaking else max(0.0, 1 - ph * 6) ** 1.2
            hat = max(0.0, 1 - abs(ph - 0.5) * 12)
            if kick > 0.35:
                peak, ink = 0.55 + 0.45 * kick, LOWS
            elif hat > 0.4 and rnd.random() < 0.7:
                peak, ink = grain * (1 + 0.6 * hat), HIGHS
            else:
                pick = rnd.random()
                ink = MIDS if pick < 0.5 else LOWS if pick < 0.8 else HIGHS
                peak = grain * (1.15 if breaking and ink == MIDS else 1)
            peak = min(1.0, peak)
            if t > duration_ms - 8000 or t < 3000:
                peak *= min(t, duration_ms - t) / 8000
            self.detail.append((peak, ink))

    @property
    def window_ms(self):
        return max(500, min(30_000, int(60_000 / self.bpm * ZOOM_BEATS)))


def demo_decks():
    """The decks of render_screens.rs's demo."""
    four_beats = int(60_000 / 128 * 4)
    return [
        Deck(1, 128.0, 0.0, 379_000, 83_000, {0: 72_400, 1: 81_000, 3: 85_500},
             [(32_000, None), (64_000, 64_000 + four_beats), (85_000, None)],
             (81_563, 81_563 + four_beats), 8),
        Deck(2, 127.49, -0.4, 346_000, 185_000, {2: 186_000, 4: 150_000},
             [(32_000, None), (64_000, 64_000 + four_beats), (85_000, None)], None, 6),
    ]


def loudness(peak):
    return int((peak * 65535 * 31 + 32767) // 65535)


def lane(frame, deck, area):
    """slint_ui.rs's draw_columns and its flags, bar triangles and playhead."""
    x0, y0 = area
    win = deck.window_ms
    top = area == LANES[0]
    left = deck.position_ms * LANE_W // win - PX

    def pix_ms(at):
        return at * win // LANE_W

    def sample(at):
        if at < 0:
            return None
        first = pix_ms(at) * RATE // 1000
        if first >= len(deck.detail):
            return None
        last = min(max((pix_ms(at + 1) * RATE + 999) // 1000, first + 1), len(deck.detail))
        peak, ink = max(deck.detail[first:last], key=lambda d: d[0])
        return loudness(peak), ink

    def holds(at, ms):
        return at >= 0 and pix_ms(at) <= ms < pix_ms(at + 1)

    def grid(at):
        if at < 0:
            return BACKGROUND
        start, end = pix_ms(at), pix_ms(at + 1)
        for t, phase in deck.beats:
            if start <= t < end:
                return BAR_LINE if phase == 0 else BEAT_LINE
        if deck.looped and deck.looped[0] <= start < deck.looped[1]:
            return LOOP_SHADE
        return BACKGROUND

    def cue(at):
        return next((pad for pad in range(8) if pad in deck.cues and holds(at, deck.cues[pad])), None)

    def memory_at(at, ends):
        return any(holds(at, s) or (ends and e is not None and holds(at, e)) for s, e in deck.memory)

    def mark(at):
        pad = cue(at)
        if pad is not None:
            return CUES[pad]
        if deck.looped and (holds(at, deck.looped[0]) or holds(at, deck.looped[1])):
            return LOOP_EDGE
        return MEMORY if memory_at(at, True) else None

    middle = LANE_H // 2
    for x in range(LANE_W):
        at = left + x
        if PX - 1 <= x <= PX + 1:
            for y in range(LANE_H):
                frame.set(x0 + x, y0 + y, PLAYHEAD)
            continue
        back, half, ink, tip = grid(at), 0, BACKGROUND, 255
        marked = mark(at)
        if marked is not None:
            back = marked
        else:
            best = sample(at)
            if best:
                for near in (sample(at - 1), sample(at + 1)):
                    if near and near[0] > best[0]:
                        best = near
                half = 1 + best[0] * (LANE_H - 8) // 62
                ink = best[1]
                if best[0] >= TIP_LOUDNESS and half >= 3:
                    tip = half - 1
        for distance in range(middle + 1):
            color = back if (half == 0 or distance > half) else (TIP if distance >= tip else ink)
            for y in (middle - distance, middle + distance):
                if y < LANE_H:
                    frame.set(x0 + x, y0 + y, color)

    def triangle(centre, reach_max, height, at_top, color):
        for row in range(height):
            reach = reach_max * (height - row) // height
            y = row if at_top else LANE_H - 1 - row
            for x in range(max(centre - reach, 0), min(centre + reach, LANE_W - 1) + 1):
                if not PX - 1 <= x <= PX + 1:
                    frame.set(x0 + x, y0 + y, color)

    # Bar triangles at the edge by the phase strip; memory cues at the other edge.
    for c in range(-6, LANE_W + 6):
        if grid(left + c) == BAR_LINE:
            triangle(c, 6, 8, not top, BAR_CAP)
    for c in range(-5, LANE_W + 5):
        if memory_at(left + c, False):
            triangle(c, 5, 7, top, MEMORY)
    # A Hot Cue's flag: a square right of its line.
    for line in range(-7, LANE_W):
        pad = cue(left + line)
        if pad is None:
            continue
        for row in range(7):
            y = row if top else LANE_H - 1 - row
            for x in range(max(line, 0), min(line + 7, LANE_W)):
                if not PX - 1 <= x <= PX + 1:
                    frame.set(x0 + x, y0 + y, CUES[pad])


def meter(frame, area, lit):
    """slint_ui.rs's draw_meter: ten segments, lit from the bottom."""
    x0, y0, width, height = area
    for row in range(height):
        segment = 9 - row // 14
        if row % 14 >= 11:
            color = PANEL
        elif segment >= lit:
            color = METER_OFF
        elif segment >= 9:
            color = METER_RED
        elif segment >= 7:
            color = METER_AMBER
        else:
            color = METER_GREEN
        for x in range(width):
            frame.set(x0 + x, y0 + row, color)


def phase(frame, decks, master):
    """slint_ui.rs's draw_phase: four of the master's beats, each deck's in its half."""
    x0, y0, width, height = PHASE
    span = 4 * 60_000 / (decks[master].bpm * (1 + decks[master].pitch / 100))
    halves = []
    for i, deck in enumerate(decks):
        half = [PHASE_BACK] * width
        window = span * (1 + deck.pitch / 100)
        for t, _ in deck.beats:
            column = round(PX + (t - deck.position_ms) * width / window)
            for c in (column, column + 1):
                if 0 <= c < width:
                    half[c] = PHASE_TICKS[i]
        halves.append(half)
    for row in range(height):
        if 2 <= row <= 10:
            line = halves[0]
        elif row in (11, 12):
            line = [PHASE_MIDDLE] * width
        elif 13 <= row <= 21:
            line = halves[1]
        else:
            line = [PHASE_BACK] * width
        for x in range(width):
            frame.set(x0 + x, y0 + row, PHASE_PLAYHEAD if PX - 1 <= x <= PX + 1 else line[x])


def mini(frame, deck, area):
    """slint_ui.rs's draw_mini: the whole track, shaded up to the playhead, with marks."""
    x0, y0, width, height = area
    middle = height // 2

    def column_of(ms):
        return min(ms, deck.duration_ms) * (width - 1) // deck.duration_ms

    playhead = column_of(deck.position_ms)
    marked = {column_of(s) for s, _ in deck.memory}
    lines, flags = {}, {}
    for pad, ms in deck.cues.items():
        c = column_of(ms)
        lines[c] = CUES[pad]
        for f in range(c, min(c + 6, width)):
            flags[f] = CUES[pad]
    step = len(deck.detail) / width
    heights, colors = [], []
    for c in range(width):
        part = deck.detail[int(c * step):max(int((c + 1) * step), int(c * step) + 1)]
        # The preview holds each stretch's level and its commonest colour.
        level = sorted(d[0] for d in part)[len(part) * 3 // 4]
        inks = [d[1] for d in part]
        heights.append(int(level * 65535) * (height // 2 - 1) // 65535)
        colors.append(PLAYED_SHADE if c < playhead else max(set(inks), key=inks.count))
    for row in range(height):
        distance = abs(row - middle)
        edge = row < 5 or row >= height - 5
        for c in range(width):
            if c == playhead:
                color = PLAYHEAD
            elif c in flags and row < 7:
                color = flags[c]
            elif c in lines:
                color = lines[c]
            elif edge and c in marked:
                color = MEMORY
            elif heights[c] and distance <= heights[c]:
                color = colors[c]
            else:
                color = BACKGROUND
            frame.set(x0 + c, y0 + row, color)


def compose(frame, page, decks):
    """Draws Rust's parts of `page` into `frame`."""
    if page == "overview":
        for deck, area in zip(decks, LANES):
            lane(frame, deck, area)
        for deck, area in zip(decks, METERS):
            meter(frame, area, deck.lit)
        phase(frame, decks, 0)
        for deck, area in zip(decks, MINIS):
            mini(frame, deck, area)
    else:
        # The other pages cover the lanes and meters; Rust draws only the overviews.
        for deck, area in zip(decks, MINIS_COVERED):
            mini(frame, deck, area)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("pages", type=Path, help="render_screens.rs's output folder")
    parser.add_argument("output", type=Path)
    parser.add_argument("--webp", action="store_true", help="the manual's WebP files")
    parser.add_argument("--ppm", action="store_true", help="PPM, without Pillow")
    args = parser.parse_args(argv)
    fmt = "webp" if args.webp else "ppm" if args.ppm else "png"
    args.output.mkdir(parents=True, exist_ok=True)
    decks = demo_decks()
    for page, name in PAGES.items():
        frame = Frame.read_ppm(args.pages / f"{page}.ppm")
        compose(frame, page, decks)
        path = args.output / f"{name}.{fmt}"
        frame.save(path, fmt)
        print(path)


if __name__ == "__main__":
    main()
