// MD5 of a Uint8Array as lower-case hex: the checksum the chip's flasher computes.
const K = Array.from({ length: 64 }, (_, i) => Math.floor(Math.abs(Math.sin(i + 1)) * 2 ** 32) | 0);
const R = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
export function md5(data) {
  const padded = new Uint8Array(((data.length + 72) >> 6) << 6);
  padded.set(data); padded[data.length] = 0x80;
  const view = new DataView(padded.buffer);
  view.setUint32(padded.length - 8, (data.length * 8) >>> 0, true);
  view.setUint32(padded.length - 4, Math.floor(data.length / 2 ** 29), true);
  const s = [0x67452301, 0xefcdab89 | 0, 0x98badcfe | 0, 0x10325476], m = new Int32Array(16);
  for (let o = 0; o < padded.length; o += 64) {
    for (let i = 0; i < 16; i++) m[i] = view.getInt32(o + i * 4, true);
    let [a, b, c, d] = s;
    for (let i = 0; i < 64; i++) {
      const r = i >> 4;
      const f = r === 0 ? (b & c) | (~b & d) : r === 1 ? (d & b) | (~d & c) : r === 2 ? b ^ c ^ d : c ^ (b | ~d);
      const g = r === 0 ? i : r === 1 ? (5 * i + 1) & 15 : r === 2 ? (3 * i + 5) & 15 : (7 * i) & 15;
      const t = (a + f + K[i] + m[g]) | 0, n = R[r][i & 3];
      a = d; d = c; c = b; b = (b + ((t << n) | (t >>> (32 - n)))) | 0;
    }
    s[0] = (s[0] + a) | 0; s[1] = (s[1] + b) | 0; s[2] = (s[2] + c) | 0; s[3] = (s[3] + d) | 0;
  }
  const out = new DataView(new ArrayBuffer(16));
  s.forEach((v, i) => out.setInt32(i * 4, v, true));
  return hex(new Uint8Array(out.buffer));
}
export const hex = bytes => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');
