// A simulated ESP32-P4 for testing install.html without a board: it speaks the ROM and stub
// serial protocol that esptool-js uses. Load it in the page's console on localhost:
//   const { fake } = await import('./tests/fake-p4.js'); const board = fake({}); // then press the buttons
import { md5 } from '../md5.js';
const u32 = (d, i) => (d[i] | d[i + 1] << 8 | d[i + 2] << 16 | d[i + 3] << 24) >>> 0;
const le = v => [v & 255, v >>> 8 & 255, v >>> 16 & 255, v >>> 24 & 255];

export function fake({ revision = 103, chipId = 18, flashId = 0x184068, app = 'factory_demo', badReads = 0, unplugAfterBlocks = Infinity }) {
  const flash = new Uint8Array(0x1000000), log = { writes: [], mem: [], blocks: 0 };
  let x = 1; for (let i = 0; i < flash.length; i += 4) { x = Math.imul(x, 1664525) + 1013904223 | 0; flash.set(le(x), i); }
  flash.set(le(0xabcd5432), 0x10020); flash.fill(0, 0x10030, 0x10070); flash.set(new TextEncoder().encode(app), 0x10050);
  const original = flash.slice(), minor = revision % 100, major = Math.floor(revision / 100);
  const regs = new Map([[0x5012d04c, minor | (major & 3) << 4 | (major >> 2) << 23], [0x4ff3fec8, 6], [0x4ffbfec8, 6], [0x5008d058, flashId]]);
  let out, frame = null, esc = false, stub = false, reading = null, defl = null, listeners = [], open = false;

  const send = bytes => {
    const o = [0xc0]; for (const b of bytes) b === 0xc0 ? o.push(0xdb, 0xdc) : b === 0xdb ? o.push(0xdb, 0xdd) : o.push(b);
    o.push(0xc0); if (open) out.enqueue(new Uint8Array(o));
  };
  const reply = (op, val = 0, data = [], status = [0, 0]) => send([1, op, data.length + status.length, 0, ...le(val), ...data, ...status]);
  const digest = (a, n) => md5(flash.slice(a, a + n)).match(/../g).map(h => parseInt(h, 16));
  const push = () => {
    const r = reading; if (!r) return;
    while (r.sent < r.size && r.sent - r.acked < 0x10000) { const n = Math.min(0x1000, r.size - r.sent); send(flash.slice(r.addr + r.sent, r.addr + r.sent + n)); r.sent += n; }
    if (r.acked >= r.size) { const d = digest(r.addr, r.size); if (badReads-- > 0) d[0] ^= 1; reading = null; send(d); }
  };
  async function packet(p) {
    if (reading) { reading.acked = u32(p, 0); return push(); }
    const op = p[1], d = p.slice(8);
    if (op === 0x08) { for (let i = 0; i < 8; i++) reply(op, stub ? 0 : 0x20120707); }
    else if (op === 0x14) reply(op, 0, [...le(0), 0, 0, 0, 0, 0, 0, 0, 0, ...le(chipId), ...le(0)]);
    else if (op === 0x0a) reply(op, u32(d, 0) === 0x5008d000 ? 0 : regs.get(u32(d, 0)) ?? 0);
    else if (op === 0x09) { if (u32(d, 0) !== 0x5008d058) regs.set(u32(d, 0), u32(d, 4)); reply(op); }
    else if (op === 0x05) { log.mem.push(u32(d, 12)); reply(op); }
    else if (op === 0x07) reply(op);
    else if (op === 0x06) { reply(op); stub = true; send(new TextEncoder().encode('OHAI')); }
    else if (op === 0x10) { defl = { size: u32(d, 0), n: u32(d, 4), addr: u32(d, 12), parts: [], done: null }; reply(op); }
    else if (op === 0x11) {
      if (++log.blocks > unplugAfterBlocks) return unplug();
      const body = d.slice(16), sum = body.reduce((a, b) => a ^ b, 0xef);
      if (sum !== p[4]) return reply(op, 0, [], [1, 7]);
      defl.parts.push(body);
      if (defl.parts.length === defl.n) {
        const t = defl, plain = new Uint8Array(await new Response(new Blob(t.parts).stream().pipeThrough(new DecompressionStream('deflate'))).arrayBuffer());
        if (plain.length !== t.size) return reply(op, 0, [], [1, 1]);
        flash.fill(0xff, t.addr & ~0xfff, (t.addr + t.size + 0xfff) & ~0xfff); flash.set(plain, t.addr); log.writes.push([t.addr, t.size]);
      }
      reply(op);
    }
    else if (op === 0x12) reply(op);
    else if (op === 0x13) reply(op, 0, digest(u32(d, 0), u32(d, 4)));
    else if (op === 0xd2) { reply(op); reading = { addr: u32(d, 0), size: u32(d, 4), sent: 0, acked: 0 }; push(); }
    else reply(op, 0, [], [1, 5]);
  }
  const unplug = () => { open = false; try { out.error(new DOMException('The device has been lost.', 'NetworkError')); } catch { /* closed */ } listeners.splice(0).forEach(f => f()); };
  let queue = Promise.resolve();
  const port = {
    getInfo: () => ({ usbVendorId: 0x303a, usbProductId: 0x1001 }), setSignals: async () => {},
    addEventListener: (_, f) => listeners.push(f),
    async open() {
      open = true; frame = null;
      port.readable = new ReadableStream({ start(c) { out = c; } });
      port.writable = new WritableStream({ write(bytes) {
        for (const b of bytes) {
          if (b === 0xc0) { if (frame?.length) { const p = Uint8Array.from(frame); frame = null; queue = queue.then(() => packet(p)); } else frame = []; }
          else if (b === 0xdb) esc = true;
          else { (frame ??= []).push(esc ? (b === 0xdc ? 0xc0 : 0xdb) : b); esc = false; }
        }
      } });
    },
    async close() { open = false; stub = false; },
  };
  Object.defineProperty(navigator, 'serial', { configurable: true, value: { requestPort: async () => port } });
  return { flash, original, log, port, unplug };
}
