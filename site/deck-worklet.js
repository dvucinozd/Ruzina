// One deck: plays a looped mono buffer at any speed, both ways, so it can be scratched.
class Deck extends AudioWorkletProcessor {
  constructor() {
    super();
    Object.assign(this, { buf: null, sr: 32000, pos: 0, rate: 1, play: false, hold: false, target: 0, seq: 0, v: 0, n: 0 });
    this.port.onmessage = e => Object.assign(this, e.data);
  }
  process(_, [[out]]) {
    const b = this.buf;
    if (!b) return true;
    const L = b.length, k = this.sr / sampleRate;
    for (let i = 0; i < out.length; i++) {
      if (this.hold) {
        const want = Math.max(-8, Math.min(8, (this.target - this.pos) * 0.002));
        this.v += (want - this.v) * 0.05;
      } else this.v += ((this.play ? this.rate : 0) - this.v) * 0.002;
      this.pos += this.v * k;
      const p = ((this.pos % L) + L) % L, a = Math.floor(p), f = p - a;
      // Fade as the platter stops, so a held record is silent.
      out[i] = (b[a % L] * (1 - f) + b[(a + 1) % L] * f) * Math.min(1, Math.abs(this.v) * 8);
    }
    if (++this.n % 8 === 0) this.port.postMessage({ pos: this.pos, seq: this.seq });
    return true;
  }
}
registerProcessor('deck', Deck);
