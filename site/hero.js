// The deck in the picture plays: its waveforms, beat strip, meters and clocks are drawn on a canvas
// laid over the screen in the render. Silent; the decks further down are the ones to play.
{
  const deck = document.querySelector('.deck'), cv = deck.querySelector('canvas'), btn = deck.querySelector('button');
  const g = cv.getContext('2d');
  // Where the 1024x600 screen's corners lie in deck.webp (928x636): TL, TR, BR, BL.
  const IMG = 928, Q = [[150, 166.5], [653.75, 67.3], [819.05, 298.15], [302.5, 433.2]];
  // The screen's colours as the render lights them.
  const BG = '#070402', PANEL = '#0f0d0d', LOW = '#457cb8', MID = '#c69a33', HIGH = '#d2cfcb', GREEN = '#27b982', RED = '#cc5527', BLUE = '#3a6fc0', OFF = '#151a1d';
  const X = 130, W = 812, MIDX = 536, BEAT = 51, BEATS = 64, LEN = BEAT * BEATS, H = 200, BPM = 128;
  const LANES = [{ y: 8, phase: 0, at: 83, all: 379, col: RED }, { y: 232, phase: -7, at: 185, all: 346, col: BLUE }];

  /* The CSS matrix that lays the canvas over the four corners. */
  function place() {
    const k = deck.clientWidth / IMG;
    // About the pixels it covers on the page, or the thin columns flicker as they move.
    const r = Math.min(1, Math.max(0.3, k * 0.62 * (devicePixelRatio || 1)));
    cv.width = Math.round(1024 * r); cv.height = Math.round(600 * r); g.setTransform(cv.width / 1024, 0, 0, cv.height / 600, 0, 0);
    const [a, b, c, d] = Q.map(p => p.map(v => v * k));
    const sx = a[0] - b[0] + c[0] - d[0], sy = a[1] - b[1] + c[1] - d[1];
    const x1 = b[0] - c[0], x2 = d[0] - c[0], y1 = b[1] - c[1], y2 = d[1] - c[1], den = x1 * y2 - x2 * y1;
    const p = (sx * y2 - x2 * sy) / den, q = (x1 * sy - sx * y1) / den, w = cv.width, h = cv.height;
    cv.style.transform = `matrix3d(${[(b[0] - a[0] + p * b[0]) / w, (b[1] - a[1] + p * b[1]) / w, 0, p / w, (d[0] - a[0] + q * d[0]) / h, (d[1] - a[1] + q * d[1]) / h, 0, q / h, 0, 0, 1, 0, a[0], a[1], 0, 1].join()})`;
    // The render shows deck 1 in a loop; here it plays on, so its LOOP light is out.
    g.fillStyle = PANEL; g.fillRect(415, 444, 64, 26); g.strokeStyle = '#33393c'; g.strokeRect(418.5, 446.5, 57, 21);
label('LOOP', 428, 462, 12, 38, '#6d6f70');
    draw();
  }

  /* Sixteen bars of a track, drawn once; each frame copies a piece. */
  function bake(d, i) {
    let seed = 11 + i * 23;
    const rnd = () => (seed = seed * 16807 % 2147483647) / 2147483647;
    const c = document.createElement('canvas'), k = c.getContext('2d'), m = H / 2;
    c.width = LEN; c.height = H; k.fillStyle = BG; k.fillRect(0, 0, LEN, H);
    d.level = [];
    let run = 0, col, tall = 0;
    for (let x = 0; x < LEN; x += 2) {
      const b = x / BEAT, f = b % 1, kick = f < 0.17;
      const swell = 0.4 + 0.13 * Math.sin(b * Math.PI / 4 + i * 2) + 0.06 * Math.sin(b * 2.1);
      if (--run < 0) { // a run of columns where one band leads
        const r = rnd();
        col = r < 0.45 ? MID : r < 0.75 ? HIGH : LOW; run = rnd() * 7 | 0;
        tall = col === HIGH && f > 0.3 && rnd() > 0.4 ? 0.28 : rnd() * 0.07;
      }
      const h = kick ? 0.97 - f * 1.4 : swell + tall * (run < 3 ? 1 : 0.4);
      k.fillStyle = kick ? LOW : col; k.fillRect(x, m - h * m, 2, h * H);
      if (kick) { k.fillStyle = HIGH; k.fillRect(x, m - h * m, 2, 2); k.fillRect(x, m + h * m - 2, 2, 2); }
      d.level.push(h);
    }
    k.fillStyle = GREEN;
    for (let x = 0; x < LEN; x += BEAT * 4) { // the bars
      const y = i ? 0 : H, s = i ? 7 : -7;
      for (const o of [x, x + LEN]) { k.beginPath(); k.moveTo(o - 7, y); k.lineTo(o + 7, y); k.lineTo(o, y + s); k.fill(); }
    }
    [[8, BLUE], [24, '#c9a02c'], [40, GREEN], [56, RED]].forEach(([b, col]) => { // Hot Cues
      k.fillStyle = col; k.fillRect(b * BEAT, 0, 1.5, H); k.fillRect(b * BEAT, i ? H - 7 : 0, 8, 7);
    });
    d.img = c;
  }

  const clock = s => `${String(s / 60 | 0).padStart(2, '0')}:${String(s % 60 | 0).padStart(2, '0')}`;
  let t = 0, last = 0, raf = 0, seen = false, on = !matchMedia('(prefers-reduced-motion:reduce)').matches;

  function label(s, x, y, size, width, col) { // squeezed to the width by hand: fillText's own limit can change the font
    g.save(); g.font = `700 ${size}px "DejaVu Sans",Verdana,sans-serif`; g.fillStyle = col;
    g.translate(x, y); g.scale(width / g.measureText(s).width, 1); g.fillText(s, 0, 0); g.restore();
  }
  function text(s, x, y, size, width, col) {
    g.fillStyle = PANEL; g.fillRect(x - 2, y - size, width + 4, size + 5); label(s, x, y, size, width, col);
  }
  function draw() {
    const px = t * BPM / 60 * BEAT;
    g.fillStyle = PANEL; g.fillRect(X, 208, W, 24); g.fillStyle = '#23282c'; g.fillRect(X, 219, W, 2);
    LANES.forEach((d, i) => {
      const from = ((px + d.phase + X - MIDX) % LEN + LEN) % LEN;
      for (let x = -from; x < W; x += LEN) {
        const s = Math.max(0, -x), n = Math.min(LEN - s, W - Math.max(0, x));
        if (n > 0) g.drawImage(d.img, s, 0, n, H, X + Math.max(0, x), d.y, n, H);
      }
      g.fillStyle = d.col; // the beat strip: a tick for every bar
      for (let x = BEAT * 4 - from % (BEAT * 4); x < W; x += BEAT * 4) g.fillRect(X + x - 1, i ? 221 : 210, 2, 9);
      // the meter: rises at once, falls slowly
      const now = d.level[((px + d.phase) % LEN + LEN) % LEN / 2 | 0];
      d.lv = Math.max(now, (d.lv || 0) * 0.94);
      for (let s = 0; s < 10; s++) {
        g.fillStyle = s < d.lv * 10 ? s > 8 ? RED : s > 7 ? '#c9a02c' : GREEN : OFF;
        g.fillRect(119, d.y + 156 - s * 14, 8, 11);
      }
      const at = (d.at + t) % d.all, x = i ? 545 : 59;
      text(clock(at), x, 495, 15, 50, '#d8d4d0');
      text('-' + clock(d.all - at), x + 64, 499, 22, 88, i ? RED : '#a9a6a6');
    });
    g.fillStyle = GREEN; g.fillRect(MIDX - 2, 8, 4, H); g.fillRect(MIDX - 2, 232, 4, H);
    g.fillStyle = HIGH; g.fillRect(MIDX - 2, 208, 4, 24);
  }
  function frame(now) {
    t += Math.min(0.1, (now - last) / 1000); last = now; draw();
    raf = on && seen ? requestAnimationFrame(frame) : 0;
  }
  function wake() {
    btn.setAttribute('aria-label', on ? 'Pause the moving waveforms' : 'Play the moving waveforms');
    btn.classList.toggle('off', !on);
    if (on && seen && !raf) { last = performance.now(); raf = requestAnimationFrame(frame); }
  }

  LANES.forEach(bake);
  place();
  new ResizeObserver(place).observe(deck);
  new IntersectionObserver(([e]) => { seen = e.isIntersecting; wake(); }).observe(cv);
  btn.onclick = () => { on = !on; wake(); };
  const shown = () => { cv.hidden = btn.hidden = false; };
  const img = deck.querySelector('img');
  img.complete ? shown() : img.addEventListener('load', shown);
}
