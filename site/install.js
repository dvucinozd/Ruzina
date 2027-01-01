// The browser installer: checks the board, saves its flash, then writes the release.
import { ESPLoader, Transport } from './vendor/esptool-js-0.7.1.js';
import { md5, hex } from './md5.js';

const $ = id => document.getElementById(id);
const FLASH = 0x1000000, CHUNK = 0x40000; // the board's 16 MiB, read 256 KiB at a time
let release, loader, transport, lost, busy = false, saved = false, writing = false, installed = false, log = '';

const terminal = {
  clean() {}, write(t) { log += t; },
  writeLine(t) { log += t + '\n'; $('log').textContent = log.slice(-20000); },
};
const say = (id, text, kind = '') => { $(id).textContent = text; $(id).className = 'msg ' + kind; };
class Refusal extends Error {} // a reason written for the person at the page

function progress(id, done, total, started) {
  const p = $(id); p.hidden = false; p.max = total; p.value = done;
  const spent = (performance.now() - started) / 1000, left = spent / done * (total - done);
  const time = spent > 3 && done > 0 ? `, about ${left > 90 ? Math.round(left / 60) + ' min' : Math.ceil(left) + ' s'} left` : '';
  return `${Math.floor(done / total * 100)}%${time}`;
}

function explain(e) {
  if (e instanceof Refusal) return e.message;
  if (writing) return 'The installation did not finish, so the board may not start. It can be installed again: use the BOOT button as shown above, connect and repeat this step.';
  if (e.name === 'NotFoundError') return 'No board was chosen. If the list was empty, use the BOOT button as shown above, then try again.';
  if (e.name === 'InvalidStateError' || e.name === 'NetworkError') return 'The browser could not open the board. Close any other program or tab that uses it, plug the cable in again and retry.';
  return `The board stopped answering (${e.message || e}). Use the BOOT button as shown above, then connect again.`;
}

/* One job at a time, ended at once if the cable comes out. */
async function job(id, work) {
  if (busy) return;
  busy = true; update();
  let lock;
  try {
    lock = await navigator.wakeLock?.request('screen').catch(() => null);
    await (lost ? Promise.race([work(), lost]) : work());
  } catch (e) {
    terminal.writeLine('Error: ' + (e.stack || e));
    say(id, explain(e), 'bad');
    await close();
  } finally {
    lock?.release().catch(() => {});
    busy = writing = false; removeEventListener('beforeunload', stay); update();
  }
}
async function close() {
  const t = transport; loader = transport = lost = undefined;
  try { await Promise.race([t?.disconnect(), new Promise(r => setTimeout(r, 1500))]); } catch { /* it is gone */ }
}

function update() {
  $('connect').disabled = busy || !release || !navigator.serial;
  $('connect').textContent = loader ? 'Connect again' : 'Connect the board';
  $('backup').disabled = busy || !loader;
  $('go').disabled = busy || !loader || !$('isboard').checked || !(saved || $('hasbackup').checked);
  $('isboard').disabled = $('hasbackup').disabled = busy;
  const ready = saved || $('hasbackup').checked, at = installed ? 0 : !loader ? 1 : !ready ? 2 : 3; // the step to look at
  [1, 2, 3].forEach(n => {
    $('s' + n).classList.toggle('now', n === at);
    $('s' + n).classList.toggle('done', installed || (n === 1 && !!loader) || (n === 2 && saved));
  });
}

/* Reads flash and compares it with the MD5 the board sends after the data. */
async function read(address, size, onBytes = () => {}) {
  for (let attempt = 1; ; attempt++) {
    const data = await loader.readFlash(address, size, (_, n) => onBytes(n));
    const digest = await loader.transport.read(10000);
    if (data.length === size && digest.length === 16 && hex(digest) === md5(data)) return data;
    terminal.writeLine(`Read at 0x${address.toString(16)} did not match, try ${attempt}`);
    if (attempt === 3) throw new Refusal('The flash could not be read without errors. Try another cable or USB port, then connect again. Nothing was changed.');
  }
}

async function connect() {
  await close(); installed = false;
  const port = await navigator.serial.requestPort({ filters: [{ usbVendorId: 0x303a, usbProductId: 0x1001 }] });
  say('m1', 'Connecting…');
  transport = new Transport(port);
  lost = new Promise((_, no) => port.addEventListener('disconnect', () => no(new Error('the cable came out')), { once: true }));
  lost.catch(() => {});
  const l = new ESPLoader({ transport, baudrate: 115200, romBaudrate: 115200, terminal });
  const need = release.chip, wrong = () => l.chip && l.chip.CHIP_NAME !== need.name;
  const other = () => new Refusal(`This is an ${l.chip.CHIP_NAME}, not an ${need.name}. Ruzina cannot run on it. Nothing was changed.`);
  try { await Promise.race([l.main(), lost]); } catch (e) { throw wrong() ? other() : e; }
  if (wrong()) throw other();
  if (l.secureDownloadMode) throw new Refusal('This chip is locked against reading and writing. Nothing was changed.');
  const dot = r => `${Math.floor(r / 100)}.${r % 100}`, rev = await l.chip.getChipRevision(l), dotted = dot(rev);
  if (rev !== need.revision) throw new Refusal(`This chip is revision ${dotted}. The release runs only on revision ${dot(need.revision)}. Nothing was changed.`);
  if (!l.IS_STUB) throw new Refusal('The flasher did not start on the board. Connect again. Nothing was changed.');
  const size = await l.detectFlashSize();
  if (size !== '16MB') throw new Refusal(`This board has ${size || 'an unknown amount'} of flash, not 16MB, so it is not the board this release is for. Nothing was changed.`);
  if (await l.chip.getSecureBootEnabled(l)) throw new Refusal('Secure boot is switched on in this chip, so it would not start Ruzina. Nothing was changed.');
  loader = l;

  // The application description sits 32 bytes into the first app slot, in both layouts.
  const app = await read(0x10000, 0x1000), text = (a, n) => new TextDecoder().decode(app.slice(a, a + n)).split('\0')[0];
  const known = new DataView(app.buffer).getUint32(0x20, true) === 0xabcd5432;
  const ours = known && text(0x50, 32).startsWith('ruzina');
  say('m1', `${need.name} revision ${dotted} with 16 MB of flash: the right chip. ` +
    (ours ? 'Ruzina is already on it. Your settings and cues stay.' : 'It has other firmware on it, which the installation replaces.'), 'good');
}

async function backup() {
  const started = performance.now(), all = new Uint8Array(FLASH);
  for (let at = 0; at < FLASH; at += CHUNK)
    all.set(await read(at, CHUNK, n => say('m2', 'Reading the flash: ' + progress('p2', at + n, FLASH, started))), at);
  const a = document.createElement('a'), d = new Date(), two = n => String(n).padStart(2, '0');
  a.href = URL.createObjectURL(new Blob([all], { type: 'application/octet-stream' }));
  a.download = `jc1060-backup-${d.getFullYear()}${two(d.getMonth() + 1)}${two(d.getDate())}-${two(d.getHours())}${two(d.getMinutes())}.bin`;
  a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 60000);
  saved = true;
  say('m2', `Every part matched its checksum. Check that ${a.download} is in your downloads and is 16,777,216 bytes. Keep it to yourself: it can hold a Wi-Fi password.`, 'good');
}

async function install() {
  // Everything is downloaded and checked before the board is touched.
  say('m3', 'Downloading the release…');
  const files = await Promise.all(release.files.map(async f => {
    const r = await fetch(`firmware/${release.version}/${f.path}`).catch(() => null);
    const data = r?.ok ? new Uint8Array(await r.arrayBuffer()) : new Uint8Array(0);
    const sum = data.length ? hex(new Uint8Array(await crypto.subtle.digest('SHA-256', data))) : '';
    if (sum !== f.sha256) throw new Refusal(`The download of ${f.path} is incomplete or damaged. Connect and try again. Nothing was changed.`);
    return { data, address: f.address };
  }));
  const total = files.reduce((n, f) => n + f.data.length, 0), before = files.map((_, i) => files.slice(0, i).reduce((n, f) => n + f.data.length, 0));
  const started = performance.now();
  writing = true; addEventListener('beforeunload', stay);
  await loader.writeFlash({
    fileArray: files, flashMode: 'keep', flashFreq: 'keep', flashSize: 'keep', eraseAll: false, compress: true,
    calculateMD5Hash: md5, // compared with the board's own sum after each file
    reportProgress: (i, sent, of) => { if (writing) say('m3', 'Installing, leave the cable in: ' + progress('p3', before[i] + sent / of * files[i].data.length, total, started)); },
  });
  writing = false;
  $('p3').value = $('p3').max;
  await close(); installed = true;
  say('m3', `Ruzina ${release.version} is installed, and every file matched its checksum on the board.`, 'good');
  $('next').hidden = false; $('next').focus();
}
const stay = e => e.preventDefault();
// Browsers slow a hidden tab's timers down, and the flasher with them.
document.addEventListener('visibilitychange', () => { if (document.hidden && busy) terminal.writeLine('The tab was hidden: this slows the work down.'); });

$('connect').onclick = () => job('m1', connect);
$('backup').onclick = () => job('m2', backup);
$('go').onclick = () => job('m3', install);
$('isboard').onchange = $('hasbackup').onchange = update;
$('copylog').onclick = async () => {
  try { await navigator.clipboard.writeText(log); $('copylog').textContent = 'Copied'; } catch { $('copylog').textContent = 'Select the text to copy it'; }
};

if (!navigator.serial) {
  $('nope').hidden = false;
  if (!isSecureContext) $('nope').textContent = 'Open this page at https://ruzina.top/install.html: installing needs a secure connection.';
}
try {
  const r = await fetch('firmware/manifest.json', { cache: 'no-cache' });
  if (!r.ok) throw new Error(r.status);
  release = await r.json();
  $('version').textContent = `${release.version}, ${new Date(release.date + 'T12:00').toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric' })}`;
  $('source').href = `https://github.com/dvucinozd/Ruzina/tree/${release.commit}`;
} catch {
  say('m1', 'The firmware files are not on this copy of the site. Use https://ruzina.top/install.html.', 'bad');
}
update();
