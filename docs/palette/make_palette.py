"""The board screen's palette as one image: every colour the deck screen uses, grouped,
with the elements it is on. Colours come from `rust-core/ui/overview.slint` (Slint) and the
RGB565 constants in `rust-core/src/slint_ui.rs` (what Rust draws itself: waveforms, lines,
cues, meters, the phase strip). The panel shows RGB565, so each swatch is shown as written
and as the panel shows it.

    python docs/palette/make_palette.py   ->  docs/palette/ruzina-screen-palette.png
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FONTS = Path('C:/Windows/Fonts')
TITLE = ImageFont.truetype(str(FONTS / 'segoeuib.ttf'), 34)
HEAD = ImageFont.truetype(str(FONTS / 'segoeuib.ttf'), 22)
TEXT = ImageFont.truetype(str(FONTS / 'segoeui.ttf'), 17)
MONO = ImageFont.truetype(str(FONTS / 'consolab.ttf'), 18)
SMALL = ImageFont.truetype(str(FONTS / 'consola.ttf'), 14)

BACK = '#0b0d11'
LINE = '#384154'
INK = '#f6f8fa'
MUTED = '#a0a8b8'

# (group, [(hex, name, where)]) — "Midnight Club Precision", 2026-12-31.
GROUPS = [
    ('Pozadine i površine', [
        ('#0b0d11', 'Canvas', 'pozadina ekrana i svih stranica; razmaci u meterima'),
        ('#14171f', 'Panel', 'rail, kartice deckova, FX stupac, popis u Library, kartice na Settings, Hot Cues i Beat FX; phase strip'),
        ('#1e232e', 'Raised', 'gumbi, aktivna ikona na railu, odabrani red u Library, postavljeni pad; beat linije, odsvirani dio mini waveforma, ugašen segment metera'),
        ('#080a0d', 'Well', 'ispod waveforma, prazan pad, kanal izbora na Settings, staza DEPTH'),
        ('#262c3a', 'Rub', 'rubovi kartica i neupaljenih gumba, crte između redova'),
        ('#384154', 'Istaknuti rub', 'rubovi postavljenih padova, pritisnut gumb; bar linije'),
        ('#2e3545', 'Sredina phase stripa', 'crta između polovica'),
    ]),
    ('Tekst', [
        ('#f6f8fa', 'Glavni tekst', 'naslovi, vrijeme, BPM, vrijednosti; memory cue linije, bijeli vrhovi, playhead phase stripa'),
        ('#b8c0ce', 'Preostalo vrijeme', 'veliko preostalo vrijeme na kartici decka'),
        ('#c8d0de', 'Vrijeme pada', 'vrijeme postavljenog Hot Cuea'),
        ('#a0a8b8', 'Sekundarni tekst', 'izvođač, vrijeme, oznake na Settings, neupaljeni izbori'),
        ('#848c9c', 'Prigušeni tekst', 'redni brojevi, natpisi na FX stupcu, ugašeni MT i Q, EMPTY'),
        ('#4e5666', 'Nedostupno', 'prazan pad, gumb koji ne radi, stick kojeg nema'),
        ('#9aa3b5', 'Ikone raila', 'ikone stranica koje nisu otvorene'),
    ]),
    ('Pigmenti (rub od 2 px) i njihove tamne podloge', [
        ('#f26430', 'Coral', 'Deck 1, rail, LOOP, DELETE, uključeni efekt, odabrani izbor na Settings, preostalo vrijeme u zadnjih 30 s; vrh metera; Hot Cue A i E'),
        ('#2a1714', 'Coral podloga', ''),
        ('#4c8dff', 'Cobalt', 'Deck 2, SYNC, key +7; Hot Cue B i F'),
        ('#142136', 'Cobalt podloga', ''),
        ('#34d399', 'Mint', 'PLAY, MT, FX ON, key koji pristaje, odabrani red i stick; playhead, bar trokut, meter do 0 dB; Hot Cue C i G'),
        ('#112822', 'Mint podloga', ''),
        ('#f0b429', 'Amber', 'CUE, pitch, Q, sortiranje, key +2, upozorenja na Settings; meter iznad 0 dB; Hot Cue D i H'),
        ('#2a2212', 'Amber podloga', ''),
        ('#1f7a5a', 'PAUSE rub', 'rub gumba PLAY dok deck stoji'),
        ('#5c1020', 'Trepćuće ugašeno', 'preostalo vrijeme u zadnjih 30 s dok trepće'),
        ('#6e3420', 'FX ugašeno', 'natpis FX dok trepće'),
    ]),
    ('Waveform (rekordbox 3-band)', [
        ('#4c8dff', 'Niski', 'bjelina 0–2'),
        ('#e5a93b', 'Srednji', 'bjelina 3–4'),
        ('#f6f8fa', 'Visoki', 'bjelina 5–7'),
        ('#2a1510', 'Sjena loopa', 'raspon loopa iza waveforma'),
    ]),
]

# Colours close enough to confuse, for later passes.
NEAR = [
    ('#e5a93b', '#f0b429', None, 'dvije jantarne: srednji pojas waveforma; CUE, pitch i Q'),
    ('#2a1714', '#2a1510', None, 'dvije coral podloge: gumbi; sjena loopa'),
]


def rgb(hex_text):
    value = int(hex_text[1:], 16)
    return value >> 16 & 255, value >> 8 & 255, value & 255


def panel(hex_text):
    """The colour as the RGB565 panel shows it."""
    r, g, b = rgb(hex_text)
    r5, g6, b5 = r >> 3, g >> 2, b >> 3
    return '#%02x%02x%02x' % (r5 << 3 | r5 >> 2, g6 << 2 | g6 >> 4, b5 << 3 | b5 >> 2)


def wrap(draw, text, font, width):
    lines, line = [], ''
    for word in text.split():
        test = f'{line} {word}'.strip()
        if draw.textlength(test, font=font) <= width:
            line = test
        else:
            lines.append(line)
            line = word
    if line:
        lines.append(line)
    return lines


def main():
    width, pad = 1500, 40
    swatch_w, swatch_h = 150, 56
    text_x = pad + swatch_w + 250
    text_w = width - text_x - pad
    probe = ImageDraw.Draw(Image.new('RGB', (10, 10)))
    rows = []
    y = 130
    for group, colours in GROUPS:
        rows.append(('head', group, y))
        y += 46
        for hex_text, name, where in colours:
            lines = wrap(probe, where, TEXT, text_w) if where else []
            height = max(swatch_h, 26 + 24 * len(lines)) + 12
            rows.append(('row', (hex_text, name, lines), y))
            y += height
        y += 18
    rows.append(('head', 'Bliske boje (za pregled ekran po ekran)', y))
    y += 46
    for near in NEAR:
        rows.append(('near', near, y))
        y += 58
    total = y + pad
    image = Image.new('RGB', (width, total), BACK)
    draw = ImageDraw.Draw(image)
    draw.text((pad, 34), 'RUZINA — paleta ekrana na ploči', font=TITLE, fill=INK)
    draw.text((pad, 82), 'Boje iz overview.slint i iz Rust crtanja (slint_ui.rs). Desno od uzorka: kako je zapisano → kako je panel prikaže (RGB565).',
              font=TEXT, fill=MUTED)
    for kind, data, top in rows:
        if kind == 'head':
            draw.text((pad, top + 6), data.upper(), font=HEAD, fill='#f26430')
            draw.line((pad, top + 38, width - pad, top + 38), fill=LINE, width=1)
        elif kind == 'row':
            hex_text, name, lines = data
            draw.rounded_rectangle((pad, top, pad + swatch_w, top + swatch_h), radius=6, fill=hex_text, outline=LINE)
            draw.text((pad + swatch_w + 16, top + 4), hex_text, font=MONO, fill=INK)
            shown = panel(hex_text)
            draw.text((pad + swatch_w + 16, top + 30), f'→ {shown}', font=SMALL, fill=MUTED if shown != hex_text else '#4e5666')
            draw.text((text_x, top + 2), name, font=HEAD.font_variant(size=19), fill=INK)
            for index, line in enumerate(lines):
                draw.text((text_x, top + 28 + 24 * index), line, font=TEXT, fill=MUTED)
        else:
            *colours, note = data
            x = pad
            for hex_text in colours:
                if hex_text is None:
                    continue
                draw.rounded_rectangle((x, top, x + 90, top + 44), radius=6, fill=hex_text, outline=LINE)
                draw.text((x, top + 46), hex_text, font=SMALL, fill=MUTED)
                x += 104
            draw.text((pad + 3 * 104 + 20, top + 10), note, font=TEXT, fill=INK)
    out = Path(__file__).with_name('ruzina-screen-palette.png')
    image.save(out)
    print(out, image.size)


if __name__ == '__main__':
    main()
