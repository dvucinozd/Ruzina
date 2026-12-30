// The playable decks: two tracks synthesised here, drawn the way the deck screen draws them.
{
  const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const SR = 32000, BEATS = 64, CPS = 120; // sample rate, loop length, waveform columns per second
  const LOW = '#2F6BFF', MID = '#E0A040', HIGH = '#F5F0ED', HEAD = '#39FF14';
  const CUES = ['#00FF66', '#00E5FF', '#FF0033', '#FFD600', '#A259FF', '#FF2EC4', '#2F6BFF', '#B6FF00'];
  const mod = (a, n) => ((a % n) + n) % n;
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));

  const decks = [
    { bpm: 124, col: '#E64C0C' },
    { bpm: 126, col: '#00E5FF' },
  ].map((d, i) => ({ ...d, i, len: BEATS * 60 / d.bpm, pos: 0, cue: 0, rate: 1, play: false, hold: false, sync: false, seq: 0, node: null, el: $(`#d${i + 1}`) }));

  /* ---------- the two tracks ---------- */
  const SAW = new Float32Array(2048);
  for (let h = 1; h < 9; h++) for (let i = 0; i < 2048; i++) SAW[i] += Math.sin(2 * Math.PI * h * i / 2048) / h * 0.5;
  const hz = n => 440 * 2 ** ((n - 69) / 12);

  function render(d) {
    const N = Math.round(d.len * SR), beat = 60 / d.bpm;
    const low = new Float32Array(N), mid = new Float32Array(N), high = new Float32Array(N);
    let seed = 7 + d.i;
    const noise = () => (seed = (seed * 16807) % 2147483647) / 1073741823.5 - 1;
    const add = (stem, at, dur, fn) => {
      const s = Math.round(at * beat * SR), n = Math.round(dur * SR);
      for (let i = 0; i < n; i++) stem[(s + i) % N] += fn(i / SR) * Math.min(1, (n - i) / 200);
    };
    const kick = b => add(low, b, 0.32, t => Math.sin(2 * Math.PI * (47 * t + 4.2 * (1 - Math.exp(-30 * t)))) * Math.exp(-8 * t) * 0.95);
    const hat = (b, g, k) => { let p = 0; add(high, b, 5 / k, t => { const n = noise(), o = n - p; p = n; return o * Math.exp(-k * t) * g; }); };
    const clap = b => add(high, b, 0.2, t => noise() * Math.exp(-22 * t) * 0.34);
    const saw = (stem, b, note, dur, g, k) => { const f = hz(note) * 2048; add(stem, b, dur, t => SAW[(f * t) & 2047] * Math.exp(-k * t) * g * Math.min(1, t * 400)); };

    for (let b = 0; b < BEATS; b++) {
      const bar = b >> 2, q = b & 3, part = bar >> 2; // four parts of four bars
      if (d.i === 0) { // First Light: chords, off-beat bass
        const root = [45, 41, 48, 43][bar & 3];
        if (part !== 2) kick(b);
        if (part !== 2 && (q & 1)) clap(b);
        if (part > 0) hat(b + 0.5, 0.34, 26);
        if (part !== 0) hat(b + 0.25, 0.1, 70), hat(b + 0.75, 0.14, 70);
        if (part !== 2) saw(low, b + 0.5, root - 12, 0.2, 0.55, 5);
        for (const at of [[0], [0.5], [], [0.75]][q]) for (const n of [0, 7, 12, 15 + (root === 45 ? 0 : 1)])
          saw(mid, b + at, root + 12 + n, part === 2 ? 0.7 : 0.34, 0.15, part === 2 ? 3 : 8);
      } else { // Night Signal: rolling bass, plucked line
        const root = [40, 40, 43, 38][bar & 3];
        if (part !== 1) kick(b);
        if (part === 3 || (part === 2 && (q & 1))) clap(b + (q & 1 ? 0 : 0.75));
        for (const s of [0.25, 0.5, 0.75]) {
          if (part !== 1) saw(low, b + s, root - 12, 0.11, 0.5, 9);
          hat(b + s, s === 0.5 ? 0.26 : 0.09, s === 0.5 ? 30 : 80);
        }
        if (part > 0) for (let s = 0; s < 4; s++) {
          const n = [0, 7, 12, 3, 10, 15, 7, 12][(b * 4 + s * 3) & 7];
          if ((b * 4 + s) % 3 !== 1) saw(mid, b + s / 4, root + 24 + n, 0.24, 0.3, part === 1 ? 7 : 13);
        }
      }
    }
    const cols = Math.floor(d.len * CPS), step = N / cols, peaks = [low, mid, high].map(s => {
      const p = new Float32Array(cols);
      for (let c = 0; c < cols; c++) { let m = 0; for (let i = c * step | 0, e = (c + 1) * step | 0; i < e; i += 2) m = Math.max(m, Math.abs(s[i])); p[c] = Math.min(1, m); }
      return p;
    });
    const buf = new Float32Array(N);
    for (let i = 0; i < N; i++) buf[i] = Math.tanh((low[i] + mid[i] + high[i]) * 0.85) * 0.8;
    Object.assign(d, { buf, peaks, cols });
  }

  /* ---------- sound ---------- */
  let ctx, bus, lp, delay, fb, wet, lfoGain, starting;
  const xf = $('#xf'), depth = $('#depth'), note = $('#pnote');
  let fx = '';
  const tell = (d, m) => d.node?.port.postMessage(m);

  function audio() { // called from a press, so the browser lets it start
    if (starting) { ctx?.resume?.(); return; }
    starting = true;
    const AC = window.AudioContext || window.webkitAudioContext;
    (async () => {
      ctx = new AC({ latencyHint: 'interactive' });
      ctx.resume();
      await ctx.audioWorklet.addModule('deck-worklet.js');
      const g = v => { const n = ctx.createGain(); n.gain.value = v; return n; };
      bus = g(1); wet = g(0); fb = g(0);
      lp = ctx.createBiquadFilter(); lp.type = 'lowpass'; lp.frequency.value = 18000; lp.Q.value = 3;
      delay = ctx.createDelay(2);
      const lfo = ctx.createOscillator(); lfo.frequency.value = 0.22; lfoGain = g(0); lfo.connect(lfoGain).connect(delay.delayTime); lfo.start();
      const lim = ctx.createDynamicsCompressor(); lim.threshold.value = -8; lim.ratio.value = 12;
      const main = g(0.8);
      bus.connect(lp).connect(lim); lp.connect(delay).connect(wet).connect(lim); delay.connect(fb).connect(delay);
      lim.connect(main).connect(ctx.destination);
      for (const d of decks) {
        d.gain = g(0);
        d.node = new AudioWorkletNode(ctx, 'deck', { numberOfInputs: 0, outputChannelCount: [1] });
        d.node.connect(d.gain).connect(bus);
        d.node.port.onmessage = ({ data }) => {
          if (data.seq !== d.seq || d.hold) return;
          let e = mod(data.pos / SR - d.pos + d.len / 2, d.len) - d.len / 2;
          d.pos = mod(d.pos + (Math.abs(e) > 0.05 ? e : e * 0.08), d.len);
        };
        tell(d, { buf: d.buf, sr: SR, pos: d.pos * SR, rate: d.rate, play: d.play, seq: d.seq });
      }
      mix(); setFx();
    })().catch(() => { note.textContent = 'This browser would not start the sound, so the decks run silently here.'; });
  }
  const to = (p, v) => p.setTargetAtTime(v, ctx.currentTime, 0.015);
  function mix() {
    if (!decks[1].gain) return;
    const x = xf.value / 100 * Math.PI / 2;
    to(decks[0].gain.gain, Math.cos(x)); to(decks[1].gain.gain, Math.sin(x));
  }
  function setFx() {
    $$('#fx button').forEach(b => b.setAttribute('aria-pressed', b.value === fx));
    $('#depthv').textContent = depth.value + '%';
    if (!wet) return;
    const v = depth.value / 100, half = 30 / (decks[0].bpm * decks[0].rate);
    to(lp.frequency, fx === 'filter' ? 18000 * (90 / 18000) ** v : 18000);
    to(lfoGain.gain, fx === 'flanger' ? 0.003 : 0);
    delay.delayTime.setTargetAtTime(fx === 'flanger' ? 0.0045 : half, ctx.currentTime, 0.02);
    to(fb.gain, fx === 'echo' ? 0.3 + v * 0.45 : fx === 'flanger' ? 0.6 : 0);
    to(wet.gain, !fx || fx === 'filter' ? 0 : v * 0.9);
  }

  /* ---------- transport ---------- */
  function seek(d, p) { d.pos = mod(p, d.len); d.seq++; tell(d, { pos: d.pos * SR, seq: d.seq }); wake(); }
  function setPlay(d, on) {
    audio(); d.play = on; tell(d, { play: on });
    const b = $('.play', d.el); b.setAttribute('aria-pressed', on); b.textContent = on ? 'Pause' : 'Play';
    status(); wake();
  }
  function setRate(d, r) {
    d.rate = r; tell(d, { rate: r });
    $('.tempo', d.el).value = (r - 1) * 100;
    const p = (r - 1) * 100;
    $('.pitch', d.el).textContent = (p < -0.005 ? '−' : '+') + Math.abs(p).toFixed(1) + '%';
    $('.bpm', d.el).textContent = (d.bpm * r).toFixed(2);
    const o = decks[1 - d.i];
    if (o.sync) setRate(o, d.bpm * r / o.bpm);
    setFx(); wake();
  }
  function setSync(d, on) {
    d.sync = on; $('.sync', d.el).setAttribute('aria-pressed', on);
    if (!on) return;
    const o = decks[1 - d.i];
    if (o.sync) setSync(o, false);
    setRate(d, o.bpm * o.rate / d.bpm);
    // Line up the bars, moving the shorter way.
    let e = mod(o.pos * o.bpm / 60 - d.pos * d.bpm / 60 + 2, 4) - 2;
    seek(d, d.pos + e * 60 / d.bpm);
  }
  function hotCue(d, n) {
    const beat = 60 / d.bpm, at = n * 8 * beat;
    seek(d, d.play ? at + mod(d.pos, beat) : at); // quantised while it plays
    if (!d.play) setPlay(d, true);
  }

  /* ---------- drawing ---------- */
  const lanes = $('#lanes'), g = lanes.getContext('2d');
  let W = 0, H = 0, laneH = 0, strip = 0, dpr = 1, raf = 0, last = 0, shown = true;

  function bake(d) { // the whole loop once, then each frame only copies it
    const c = d.img = document.createElement('canvas'), k = c.getContext('2d');
    c.width = d.cols * dpr; c.height = laneH * dpr; k.scale(dpr, dpr);
    const m = laneH / 2, bw = 60 / d.bpm * CPS;
    for (let b = 0; b < BEATS; b++) { k.fillStyle = b % 4 ? '#38251E' : '#574B45'; k.fillRect(b * bw, 0, 1, laneH); }
    [[LOW, 0.96], [MID, 0.9], [HIGH, 0.62]].forEach(([col, s], n) => {
      k.fillStyle = col;
      for (let x = 0; x < d.cols; x++) { const h = Math.max(1, d.peaks[n][x] * s * (m - 9)); k.fillRect(x, m - h, 1, h * 2); }
    });
    const y = d.i ? 0 : laneH, s = d.i ? 1 : -1;
    k.fillStyle = HEAD;
    for (let b = 0; b <= BEATS; b += 4) { k.beginPath(); k.moveTo(b * bw - 5, y); k.lineTo(b * bw + 5, y); k.lineTo(b * bw, y + 7 * s); k.fill(); }
    CUES.forEach((col, n) => { const x = n * 8 * bw; k.fillStyle = col; k.fillRect(x, 0, 1.5, laneH); k.fillRect(x, d.i ? laneH - 8 : 0, 9, 8); });

    const o = $('.over', d.el), q = o.getContext('2d'), w = o.clientWidth, h = o.clientHeight;
    o.width = w * dpr; o.height = h * dpr;
    d.ov = [0, 1].map(lit => {
      const e = document.createElement('canvas'), z = e.getContext('2d'); e.width = o.width; e.height = o.height; z.scale(dpr, dpr);
      for (let x = 0; x < w; x++) {
        const at = x / w * d.cols | 0, a = [0, 1, 2].map(n => { let v = 0; for (let j = 0; j < 12; j++) v = Math.max(v, d.peaks[n][(at + j) % d.cols]); return v; });
        [[LOW, 1], [MID, 0.85], [HIGH, 0.4]].forEach(([c2, s2], n) => { const y2 = a[n] * s2 * (h / 2 - 2); z.fillStyle = lit ? c2 : '#4A3228'; z.fillRect(x, h / 2 - y2, 1, y2 * 2); });
      }
      return e;
    });
    d.ox = q;
  }
  function size() {
    if (!decks[1].peaks) return;
    dpr = Math.min(2, devicePixelRatio || 1);
    W = lanes.clientWidth; H = lanes.clientHeight; strip = 22; laneH = Math.floor((H - strip) / 2);
    lanes.width = W * dpr; lanes.height = H * dpr;
    decks.forEach(bake); draw();
  }
  const fmt = s => `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, '0')}`;
  function draw() {
    if (!W) return;
    g.setTransform(dpr, 0, 0, dpr, 0, 0); g.fillStyle = '#000'; g.fillRect(0, 0, W, H);
    const cx = W / 2;
    decks.forEach((d, i) => {
      const y = i ? laneH + strip : 0, w = d.cols / d.rate; // a synced deck's beats line up on screen
      let x = cx - d.pos / d.len * w;
      while (x > 0) x -= w;
      for (; x < W; x += w) g.drawImage(d.img, x, y, w, laneH);
      const c = Math.floor(d.pos * CPS) % d.cols, lv = d.play || d.hold ? Math.max(d.peaks[0][c], d.peaks[1][c], d.peaks[2][c]) : 0;
      d.lv = Math.max(lv, (d.lv || 0) * 0.9);
      g.fillStyle = '#000'; g.fillRect(0, y, 16, laneH);
      const n = 12, sh = laneH / n;
      for (let s = 0; s < n; s++) { g.fillStyle = s / n < d.lv * 0.98 ? (s > 9 ? '#FF0033' : HEAD) : '#2A1B14'; g.fillRect(3, y + laneH - (s + 1) * sh + 1, 9, sh - 2); }
      const o = d.ox, ow = o.canvas.width, oh = o.canvas.height, px = d.pos / d.len * ow;
      o.clearRect(0, 0, ow, oh); o.drawImage(d.ov[1], 0, 0);
      if (px >= 1) { o.clearRect(0, 0, px, oh); o.drawImage(d.ov[0], 0, 0, px, oh, 0, 0, px, oh); }
      CUES.forEach((c2, k) => { o.fillStyle = c2; o.fillRect(k / 8 * ow, 0, 3 * dpr, 4 * dpr); });
      o.fillStyle = HEAD; o.fillRect(px - dpr, 0, 2 * dpr, oh);
      $('.time', d.el).textContent = fmt(d.pos);
    });
    g.fillStyle = '#202020'; g.fillRect(0, laneH, W, strip); g.fillStyle = '#404040'; g.fillRect(0, laneH + strip / 2, W, 1);
    decks.forEach((d, i) => {
      const bw = 60 / d.bpm * CPS / d.rate, n0 = Math.ceil((d.pos * d.bpm / 60) - cx / bw);
      g.fillStyle = i ? '#3D8BFF' : '#FF2F55';
      for (let n = n0, x; (x = cx + (n - d.pos * d.bpm / 60) * bw) < W; n++) g.fillRect(x - 1, laneH + (i ? strip / 2 + 2 : 2), mod(n, 4) ? 2 : 4, strip / 2 - 4);
    });
    g.fillStyle = HEAD; g.fillRect(cx - 1.5, 0, 3, laneH); g.fillRect(cx - 1.5, laneH + strip, 3, laneH);
    g.fillStyle = HIGH; g.fillRect(cx - 1.5, laneH, 3, strip);
  }
  function frame(t) {
    const dt = Math.min(0.1, (t - last) / 1000 || 0); last = t;
    for (const d of decks) if (d.play && !d.hold) d.pos = mod(d.pos + dt * d.rate, d.len);
    if (shown) draw();
    raf = decks.some(d => d.play || d.hold || d.lv > 0.02) ? requestAnimationFrame(frame) : 0;
  }
  function wake() { if (!raf && decks[1].img) { last = performance.now(); raf = requestAnimationFrame(frame); } }

  /* ---------- controls ---------- */
  const mini = $('#mini'), both = $('#both');
  function status() {
    const on = decks.some(d => d.play);
    both.textContent = on ? 'Stop both decks' : 'Start both in sync';
    mini.hidden = !on || shown;
  }
  const startBoth = () => {
    if (decks.some(d => d.play)) return decks.forEach(d => setPlay(d, false));
    decks.forEach(d => setPlay(d, true)); setSync(decks[1], true);
  };
  both.onclick = startBoth; $('#ministop').onclick = startBoth;

  for (const d of decks) {
    $('.pads', d.el).innerHTML = CUES.map((c, n) => `<button type="button" style="--c:${c}" aria-label="Deck ${d.i + 1}, Hot Cue ${'ABCDEFGH'[n]}">${'ABCDEFGH'[n]}</button>`).join('');
    $$('.pads button', d.el).forEach((b, n) => b.onclick = () => hotCue(d, n));
    $('.play', d.el).onclick = () => setPlay(d, !d.play);
    $('.cue', d.el).onclick = () => { if (d.play) { setPlay(d, false); seek(d, d.cue); } else { audio(); d.cue = d.pos; } };
    $('.sync', d.el).onclick = () => setSync(d, !d.sync);
    $('.tempo', d.el).oninput = e => { if (d.sync) setSync(d, false); setRate(d, 1 + e.target.value / 100); };
    $('.over', d.el).onclick = e => {
      const r = e.currentTarget.getBoundingClientRect();
      let p = (e.clientX - r.left) / r.width * d.len;
      if (d.play) { const bar = 240 / d.bpm; p = Math.floor(p / bar) * bar + mod(d.pos, bar); }
      seek(d, p);
    };
  }
  xf.oninput = mix;
  depth.oninput = setFx;
  $$('#fx button').forEach(b => b.onclick = () => { audio(); fx = fx === b.value ? '' : b.value; setFx(); });

  // Drag a waveform to scratch it, a finger or pointer on each lane.
  const held = new Map();
  lanes.addEventListener('pointerdown', e => {
    const d = decks[e.offsetY > H / 2 ? 1 : 0];
    if (!d.img || d.hold) return;
    audio(); lanes.setPointerCapture(e.pointerId);
    d.hold = true; d.seq++; held.set(e.pointerId, { d, x: e.clientX, p: d.pos });
    tell(d, { hold: true, pos: d.pos * SR, target: d.pos * SR, seq: d.seq }); wake();
  });
  lanes.addEventListener('pointermove', e => {
    const h = held.get(e.pointerId);
    if (!h) return;
    const p = h.p - (e.clientX - h.x) / CPS * h.d.rate;
    h.d.pos = mod(p, h.d.len); tell(h.d, { target: p * SR });
  });
  const drop = e => {
    const h = held.get(e.pointerId);
    if (!h) return;
    held.delete(e.pointerId); h.d.hold = false; h.d.seq++;
    tell(h.d, { hold: false, pos: h.d.pos * SR, seq: h.d.seq });
    if (h.d.sync) { h.d.sync = false; $('.sync', h.d.el).setAttribute('aria-pressed', false); }
  };
  for (const n of ['pointerup', 'pointercancel']) lanes.addEventListener(n, drop);

  setTimeout(() => {
    decks.forEach(render);
    decks[0].pos = 8 * 60 / 124 * 2; decks[1].pos = 8 * 60 / 126;
    size();
    const ro = new ResizeObserver(size); ro.observe(lanes);
    const io = new IntersectionObserver(([e]) => { shown = e.isIntersecting; status(); }); io.observe($('#player'));
    document.documentElement.classList.add('ready');
  }, 30);
}

/* ---------- the deck screen's pages ---------- */
{
  const tabs = [...document.querySelectorAll('#rail button')];
  const show = (t, focus) => {
    tabs.forEach(b => {
      const on = b === t; b.setAttribute('aria-selected', on); b.tabIndex = on ? 0 : -1;
      document.getElementById(b.getAttribute('aria-controls')).hidden = !on;
    });
    if (focus) t.focus();
  };
  tabs.forEach((b, i) => {
    b.onclick = () => show(b);
    b.onkeydown = e => {
      const s = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
      if (s) { e.preventDefault(); show(tabs[(i + s + tabs.length) % tabs.length], true); }
    };
  });
}
