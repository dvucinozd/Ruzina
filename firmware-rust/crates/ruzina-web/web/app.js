'use strict';
// RUZINA Web Remote: polls /api/status, sends taps, pads, loops and faders (decks
// and mixer) to /api/control, draws each deck's overview from /api/wave and loads
// from the paged /api/library of the stick shown (USB 1 or USB 2; ruzina-web).
// Every mutation carries
// X-DDJ-Control; faders carry this page's client token and a sequence, so a
// late request can never move a fader backwards.

const CLIENT = crypto.getRandomValues(new Uint32Array(1))[0] >>> 0;
let sequence = 0;
let applied = null;          // last applied status stamp
let desiredIdentity = null;
let stick = 1;               // the library shown: USB 1 or USB 2
let lastStamp = null;        // the latest status stamp, for a switch between sticks
let loadedSnapshot = null;
let libraryRequestToken = 0;
let libraryInFlight = false;
let retryAt = 0;
let retryAttempt = 0;
let tracks = [];
let latency = null;          // smoothed status round trip, ms
const dragging = new Set();  // sliders the user is moving now
const painters = new Map();  // a knob's input -> redraws its dial
// Per deck: the last status, when it came, and the overview it shows.
const decks = { 1: {}, 2: {} };

const $ = (selector, root = document) => root.querySelector(selector);
const deckCard = (deck) => $(`.deck[data-deck="${deck}"]`);
const waveOf = (deck) => $(`.wave[data-deck="${deck}"]`);
const padsOf = (deck) => $(`.cues[data-deck="${deck}"]`);
// A deck's channel strip in the mixer: its PFL, meter, volume, EQ and filter.
const channel = (deck) => $(`.channel[data-deck="${deck}"]`);

// What the deck last answered. It goes after a while, or at a tap; `hold` keeps it, for a
// step that takes longer.
let messageTimer = null;
function message(text, hold = false) {
  $('#message').textContent = text || '';
  clearTimeout(messageTimer);
  messageTimer = text && !hold ? setTimeout(() => message(''), 8000) : null;
}

async function mutate(url) {
  try {
    const response = await fetch(url, { method: 'POST', headers: { 'X-DDJ-Control': '1' } });
    const text = await response.text();
    if (!response.ok) message(text || `Request failed (${response.status})`);
    return response.ok;
  } catch (error) {
    message('Deck unreachable');
    return false;
  }
}

// The boot the page last showed: the deck refuses a Hot Cue, seek or load meant for the
// track or listing it had before a restart.
function stampBoot(params, boot = applied?.boot) {
  if (boot !== undefined) params.set('boot', boot);
}

function control(deck, action, value) {
  const params = new URLSearchParams({ action });
  if (deck) params.set('deck', deck);
  if (value !== undefined) params.set('value', value);
  if (action === 'hot_cue') {
    const generation = waveOf(deck).dataset.generation;
    if (generation) params.set('generation', generation);
    stampBoot(params);
  }
  return mutate(`/api/control?${params}`);
}

// Latest value per control, at most one request in flight per ~90 ms.
const pending = new Map();
function sendContinuous(key, deck, action, value) {
  const entry = pending.get(key) || { timer: null, value };
  entry.value = value;
  if (!entry.timer) {
    entry.timer = setTimeout(() => {
      entry.timer = null;
      sequence = (sequence + 1) >>> 0;
      const params = new URLSearchParams({ action, value: entry.value, client: CLIENT, seq: sequence });
      if (deck) params.set('deck', deck);
      mutate(`/api/control?${params}`);
    }, 90);
  }
  pending.set(key, entry);
}

function supersedes(stamp, previous) {
  if (!previous || stamp.boot !== previous.boot) return true;
  return stamp.sequence !== previous.sequence &&
    ((stamp.sequence - previous.sequence) >>> 0) < 0x80000000;
}

function clock(ms) {
  const seconds = Math.floor((ms || 0) / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
}

const percent = (value) => Math.round((Number(value) || 0) * 100 / 16383);

// Show a fader's reported value unless the user is moving it.
function showValue(slider, value) {
  if (slider && value !== undefined && !dragging.has(slider)) {
    slider.value = value;
    painters.get(slider)?.();
  }
}

// The playing tempo with two decimals: the status's hundredths, else its whole BPM.
function tempoX100(data) {
  if (Number.isFinite(data.tempo_x100) && data.tempo_x100 > 0) return data.tempo_x100;
  return (Number(data.bpm) || 0) * 100;
}

function renderDeck(deck, data, mixer) {
  const card = deckCard(deck);
  const wave = waveOf(deck);
  const pads = padsOf(deck);
  const strip = channel(deck);
  const field = (name, root = card) => $(`[data-field="${name}"]`, root);
  const loaded = data.state_text !== 'IDLE';
  decks[deck].data = data;
  decks[deck].at = Date.now();
  wave.dataset.duration = data.duration_ms;
  card.classList.toggle('playing', !!data.playing);
  const title = loaded ? (data.title || 'Untitled') : 'No track loaded';
  field('title').textContent = title;
  field('wtitle', wave).textContent = title;
  field('wartist', wave).textContent = loaded ? (data.artist || '') : '';
  const tempo = tempoX100(data);
  field('bpm').textContent = loaded && tempo ? String(Math.floor(tempo / 100)) : '—';
  field('bpm-fraction').textContent = loaded && tempo ? `.${String(tempo % 100).padStart(2, '0')}` : '';
  field('wbpm', wave).textContent = loaded && tempo ? (tempo / 100).toFixed(2) : '—';
  for (const state of [field('state'), field('wstate', wave)]) {
    state.textContent = { READY: 'PAUSED', IDLE: 'EMPTY' }[data.state_text] || data.state_text;
    state.dataset.state = data.state_text;
  }
  for (const lead of [field('master'), field('wmaster', wave)]) lead.classList.toggle('on', !!data.sync_master);
  const pitch = Number(data.pitch_percent) || 0;
  const signed = `${pitch >= 0 ? '+' : ''}${pitch.toFixed(2)}%`;
  field('wpitch', wave).textContent = signed;
  field('tempo').textContent = pitch === 0 ? 'CENTER (0%)' : signed;
  showValue($('[data-continuous="pitch"]', card), data.pitch_raw);
  $('[data-action="sync"]', card).classList.toggle('active', !!data.sync_enabled);
  // PLAY shows what a tap does next.
  const play = $('[data-action="play_pause"]', card);
  play.classList.toggle('active', !!data.playing);
  field('play').textContent = data.playing ? 'PAUSE' : 'PLAY';
  field('play-state').textContent = data.playing ? 'ACTIVE' : (loaded ? 'READY' : 'NO TRACK');
  field('cue-state').textContent = loaded ? 'READY' : 'NO TRACK';
  for (const button of card.querySelectorAll('[data-action]')) button.disabled = !loaded;
  // The status says which pads hold a cue, not where: SET is all a pad can show.
  let held = 0;
  for (const button of pads.querySelectorAll('[data-action]')) {
    const set = loaded && ((data.hot_cues || 0) >> (Number(button.dataset.value) - 1) & 1) === 1;
    if (set) held++;
    button.disabled = !loaded;
    button.classList.toggle('set', set);
    $('small', button).textContent = set ? 'SET' : '—';
  }
  field('cue-count', pads).textContent = `${held} SET`;
  $('[data-action="pfl"]', strip).classList.toggle('active', !!mixer[`pfl${deck}`]);
  const lit = Math.max(0, Math.min(10, Number(data.level) || 0));
  field('meter', strip).querySelectorAll('i').forEach((segment, index) => segment.classList.toggle('lit', index < lit));
  for (const action of ['volume', 'eq_low', 'eq_mid', 'eq_high', 'filter']) {
    const key = action === 'volume' || action === 'filter' ? `${action}${deck}` : action.replace('eq_', `eq${deck}_`);
    showValue($(`[data-continuous="${action}"]`, strip), mixer[key]);
  }
  drawWave(deck);
}

function renderMixer(mixer, status) {
  const section = $('.mixer');
  for (const action of ['master_volume', 'headphone_mix']) {
    showValue($(`[data-continuous="${action}"]`, section), mixer[action]);
  }
  showValue($('[data-continuous="crossfader"]'), mixer.crossfader);
  for (const id of ['#master-value', '#master-quick']) $(id).textContent = `${percent(mixer.master_volume)}%`;
  const master = percent(mixer.headphone_mix);
  $('#phones-value').textContent = `${100 - master}/${master}`;
  $('[data-action="smart_cfx"]', section).classList.toggle('active', !!mixer.smart_cfx);
  $('[data-action="smart_fader"]', section).classList.toggle('active', !!mixer.smart_fader);
  // The master clock: the sync master's tempo, else a playing deck's, else deck 1's.
  const pick = [status.deck1, status.deck2];
  const lead = pick.find((d) => d && d.sync_master) || pick.find((d) => d && d.playing) ||
    pick.find((d) => d && d.state_text && d.state_text !== 'IDLE');
  const tempo = lead ? tempoX100(lead) : 0;
  $('#mclk').textContent = tempo ? (tempo / 100).toFixed(2) : '—';
  const synced = pick.some((d) => d && d.sync_enabled);
  $('#sync-lock').classList.toggle('on', synced);
  $('span', $('#sync-lock')).textContent = synced ? 'SYNC LOCK' : 'SYNC OFF';
}

// Text that changes once a second or less: written only when it differs, so a frame of a
// playing deck's animation touches the page no more than it must.
function setText(element, text) {
  if (element.textContent !== text) element.textContent = text;
}

// The overview: the peaks in the deck's colour, bright up to the playhead.
function drawWave(deck) {
  const wave = waveOf(deck);
  const canvas = $('[data-field="bar"]', wave);
  const state = decks[deck];
  const data = state.data || {};
  const duration = Number(data.duration_ms) || 0;
  let position = Number(data.position_ms) || 0;
  // Between polls a playing deck moves on at its tempo, for at most a second.
  if (data.playing && state.at) {
    position += Math.min(1000, Date.now() - state.at) * (1 + (Number(data.pitch_percent) || 0) / 100);
  }
  if (duration) position = Math.min(position, duration);
  const fraction = duration ? position / duration : 0;
  setText($('[data-field="time"]', wave), clock(position));
  setText($('[data-field="length"]', wave), clock(duration));
  setText($('[data-field="remain"]', wave), `-${clock(Math.max(0, duration - position))}`);
  canvas.ariaValueNow = String(Math.round(fraction * 100));
  const context = canvas.getContext ? canvas.getContext('2d') : null;
  if (!context) return;
  const ratio = (typeof devicePixelRatio === 'number' && devicePixelRatio) || 1;
  const width = Math.max(1, Math.round(canvas.clientWidth * ratio));
  const height = Math.max(1, Math.round(canvas.clientHeight * ratio));
  if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
  // The deck's colour is fixed by the style sheet: read once, not on every frame, since
  // reading a computed style makes the browser bring its styles up to date first.
  if (!state.color) state.color = getComputedStyle(wave).getPropertyValue('--deck').trim() || '#f26430';
  const color = state.color;
  context.clearRect(0, 0, width, height);
  const middle = height / 2;
  const peaks = state.peaks && state.load && state.load === state.wantLoad ? state.peaks : null;
  const head = Math.round(fraction * width);
  if (peaks && peaks.length) {
    const bar = Math.max(1, Math.round(2 * ratio));
    for (let x = 0; x < width; x += bar + 1) {
      const from = Math.floor(x * peaks.length / width);
      const to = Math.max(from + 1, Math.floor((x + bar) * peaks.length / width));
      let peak = 0;
      for (let i = from; i < to && i < peaks.length; i++) peak = Math.max(peak, peaks[i]);
      const half = Math.max(1, peak / 255 * (middle - 2));
      context.globalAlpha = x < head ? 1 : 0.28;
      context.fillStyle = color;
      context.fillRect(x, middle - half, bar, half * 2);
    }
  } else {
    context.globalAlpha = 0.5;
    context.fillStyle = color;
    context.fillRect(0, middle - ratio / 2, head, ratio);
    context.globalAlpha = 0.2;
    context.fillRect(head, middle - ratio / 2, width - head, ratio);
  }
  context.globalAlpha = 1;
  if (duration) {
    context.fillStyle = '#f6f8fa';
    context.fillRect(Math.min(width - 2 * ratio, head), 0, 2 * ratio, height);
  }
}

function animate() {
  for (const deck of [1, 2]) if (decks[deck].data && decks[deck].data.playing) drawWave(deck);
  requestAnimationFrame(animate);
}

// The overview of the track a deck has: fetched once per load, again after a miss.
async function loadWave(deck, key, load) {
  const state = decks[deck];
  if (state.waveInFlight || Date.now() < (state.waveRetryAt || 0)) return;
  state.waveInFlight = true;
  try {
    const response = await fetch(`/api/wave?deck=${deck}`, { cache: 'no-store' });
    if (!response.ok) throw new Error(String(response.status));
    const body = await response.json();
    if (body.track_key !== key) throw new Error('Track changed');
    const hex = String(body.peaks || '');
    const peaks = new Uint8Array(hex.length >> 1);
    for (let i = 0; i < peaks.length; i++) peaks[i] = parseInt(hex.substr(i * 2, 2), 16);
    state.load = load;
    state.peaks = peaks;
    drawWave(deck);
  } catch (error) {
    state.waveRetryAt = Date.now() + 1000;
  } finally {
    state.waveInFlight = false;
  }
}

async function pollStatus() {
  const sent = Date.now();
  try {
    const response = await fetch('/api/status', { cache: 'no-store' });
    if (!response.ok) throw new Error(String(response.status));
    const status = await response.json();
    const trip = Date.now() - sent;
    latency = latency === null ? trip : latency * 0.8 + trip * 0.2;
    $('#latency').textContent = `${Math.round(latency)}ms`;
    $('.live').classList.add('ok');
    $('#live-text').textContent = 'LIVE';
    // The deck's name: which deck this page drives, when there are several.
    if (status.name && $('#deck-name').textContent !== status.name) {
      $('#deck-name').textContent = status.name;
      document.title = `${status.name} · RUZINA`;
    }
    if (supersedes(status.stamp, applied)) {
      applied = status.stamp;
      // A deck's load is its track key within this boot and load generation: the same
      // catalog row on another stick, or loaded again, is another load, so a deck never
      // shows the overview of the track it had before.
      for (const deck of [1, 2]) {
        const key = status[`deck${deck}`].track_key;
        const generation = (status.stamp.load_generations || [])[deck - 1];
        decks[deck].wantLoad = Number.isInteger(key) && key > 0
          ? `${status.stamp.boot}:${generation}:${key}` : null;
        if (decks[deck].wantLoad === null) { decks[deck].load = null; decks[deck].peaks = null; }
      }
      renderDeck(1, status.deck1, status.mixer);
      renderDeck(2, status.deck2, status.mixer);
      // Each deck's load generation goes with its seeks, so a seek meant for a track
      // the deck has since replaced is refused.
      for (const deck of [1, 2]) {
        const generation = (status.stamp.load_generations || [])[deck - 1];
        waveOf(deck).dataset.generation = generation === undefined ? '' : String(generation);
        const load = decks[deck].wantLoad;
        if (load !== null && load !== decks[deck].load) loadWave(deck, status[`deck${deck}`].track_key, load);
      }
      renderMixer(status.mixer, status);
      onDecks = [1, 2].map((deck) => {
        const { track_key: key, source } = status[`deck${deck}`];
        return key ? `${source || 1}:${key}` : null;
      });
      markLoaded();
      lastStamp = status.stamp;
      showLibrary(libraryIdentity(status.stamp));
    }
    if (desiredIdentity?.revision !== null && desiredIdentity && !loadedSnapshot &&
        !libraryInFlight && Date.now() >= retryAt) loadLibrary();
  } catch (error) {
    $('.live').classList.remove('ok');
    $('#live-text').textContent = 'OFFLINE';
  }
  setTimeout(pollStatus, 300);
}

// Each stick has its own listing and revision; USB 1's is also library_revision.
function libraryIdentity(stamp) {
  const revision = stick === 1 ? stamp.library_revision : (stamp.library_revisions || [])[1];
  return {boot: stamp.boot, stick, revision: revision ?? null};
}

// A new listing (another boot, revision or stick) drops the old rows and any request
// still on its way, so a row can never load from a listing that is no longer shown.
function showLibrary(identity) {
  if (sameIdentity(identity, desiredIdentity)) return;
  desiredIdentity = identity;
  libraryRequestToken++;
  libraryInFlight = false;
  loadedSnapshot = null;
  tracks = [];
  retryAttempt = 0;
  retryAt = 0;
  $('#library-info').textContent = identity.revision === null ? `No media on USB ${identity.stick}` : 'Loading library';
  renderLibrary();
}

function showStick(next) {
  stick = next;
  for (const button of document.querySelectorAll('[data-stick]')) {
    button.classList.toggle('on', Number(button.dataset.stick) === stick);
  }
  if (!lastStamp) return;
  showLibrary(libraryIdentity(lastStamp));
  if (desiredIdentity.revision !== null && !loadedSnapshot && !libraryInFlight) loadLibrary();
}

async function loadLibrary() {
  const identity = desiredIdentity;
  const token = ++libraryRequestToken;
  const current = () => token === libraryRequestToken && sameIdentity(identity, desiredIdentity);
  libraryInFlight = true;
  const collected = [];
  const seen = new Set();
  let offset = 0;
  try {
    while (offset !== null) {
      if (seen.has(offset)) throw new Error('Repeated library page');
      seen.add(offset);
      const response = await fetch(`/api/library?source=${identity.stick}&offset=${offset}`, { cache: 'no-store' });
      if (!current()) return;
      if (!response.ok) throw new Error(await response.text());
      const page = await response.json();
      if (!current()) return;
      if (page.generation !== identity.revision) throw new Error('Library changed');
      if (page.next !== null && (!Number.isInteger(page.next) || page.next <= offset)) throw new Error('Invalid library page');
      collected.push(...page.tracks);
      offset = page.next;
    }
  } catch (error) {
    if (!current()) return;
    $('#library-info').textContent = 'Library unavailable';
    retryAt = Date.now() + Math.min(5000, 1000 * 2 ** Math.min(retryAttempt++, 3));
    return;
  } finally {
    if (current()) libraryInFlight = false;
  }
  if (!current()) return;
  loadedSnapshot = {identity, tracks: collected};
  retryAttempt = 0;
  tracks = collected;
  $('#library-info').textContent = `${tracks.length} tracks`;
  renderLibrary();
}

function sameIdentity(a, b) {
  return !!a && !!b && a.boot === b.boot && a.stick === b.stick && a.revision === b.revision;
}

// The search field redraws the list once typing pauses for 150 ms, not on every key:
// each key starts the wait again.
let searchTimer = null;
function searchSoon() {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => { searchTimer = null; renderLibrary(); }, 150);
}

// The library rows' ON D1 and ON D2 marks: `source:track_key` of each deck's track. The
// rows are walked only when a deck or the list changed.
let onDecks = [null, null];
let markedDecks = '';
let rowMarks = [];
function markLoaded() {
  if (String(onDecks) === markedDecks) return;
  markedDecks = String(onDecks);
  for (const { key, mark } of rowMarks) {
    const [one, two] = onDecks.map((on) => on === key);
    setText(mark, one && two ? 'D1 + D2' : one ? 'ON D1' : two ? 'ON D2' : '');
    mark.className = one ? 'on on1' : 'on on2';
  }
}

function renderLibrary() {
  const snapshot = loadedSnapshot;
  const filter = $('#search').value.trim().toLowerCase();
  const list = $('#tracks');
  // Rows are built apart from the page and put in at once: one layout, not one a row.
  const rows = document.createDocumentFragment();
  rowMarks = [];
  for (const track of tracks) {
    if (filter && !`${track.title} ${track.artist}`.toLowerCase().includes(filter)) continue;
    const row = document.createElement('li');
    const name = document.createElement('div');
    name.className = 'name';
    const title = document.createElement('span');
    title.textContent = track.title;
    const who = document.createElement('span');
    who.className = 'who';
    who.textContent = track.artist;
    // The deck that has this track: inside the name, so the row stays name, figures, LOAD, LOAD.
    const mark = document.createElement('span');
    mark.className = 'on';
    rowMarks.push({ key: `${stick}:${track.track_key}`, mark });
    name.append(title, who, mark);
    const meta = document.createElement('span');
    meta.className = 'num';
    for (const text of [track.bpm, clock(track.duration_ms)]) {
      const figure = document.createElement('span');
      figure.textContent = text;
      meta.append(figure);
    }
    row.append(name, meta);
    for (const deck of [1, 2]) {
      const button = document.createElement('button');
      button.textContent = `LOAD ${deck}`;
      button.addEventListener('click', () => {
        if (!snapshot || snapshot !== loadedSnapshot || !sameIdentity(snapshot.identity, desiredIdentity)) return;
        const params = new URLSearchParams({
          track_key: track.track_key, generation: snapshot.identity.revision, deck, source: snapshot.identity.stick,
        });
        stampBoot(params, snapshot.identity.boot);
        mutate(`/api/load?${params}`).then((ok) => { if (ok) message(''); });
      });
      row.append(button);
    }
    rows.append(row);
  }
  list.replaceChildren(rows);
  markedDecks = null;
  markLoaded();
}

// A knob's figure from its 14-bit value: an EQ from -12.0 to +12.0 around 0.0, the filter
// CTR in the middle, LPF to the left and HPF to the right, 1 to 100.
function knobText(action, value) {
  const off = (value - 8192) / (value < 8192 ? 8192 : 8191);
  if (action === 'filter') {
    const amount = Math.round(Math.abs(off) * 100);
    return amount ? `${off < 0 ? 'LPF' : 'HPF'} ${amount}` : 'CTR';
  }
  const shown = (off * 12).toFixed(1);
  return Number(shown) === 0 ? '0.0' : `${off > 0 ? '+' : ''}${shown}`;
}

// A knob: its hidden range input holds the value; a vertical drag on its cell turns it.
function bindKnob(input, send) {
  const dial = input.closest('.knob');
  const face = $('.dial', dial);
  const figure = $('output', dial);
  const paint = () => {
    const value = Number(input.value);
    const text = knobText(input.dataset.continuous, value);
    const turn = (value / 16383 - 0.5) * 270;
    // The ring lights from the centre to the pointer, and not at all at the centre.
    const arc = text === '0.0' || text === 'CTR' ? 0 : Math.abs(turn);
    face.style.setProperty('--turn', `${turn.toFixed(1)}deg`);
    face.style.setProperty('--from', `${Math.min(turn, 0).toFixed(1)}deg`);
    face.style.setProperty('--arc', `${arc.toFixed(1)}deg`);
    setText(figure, text);
  };
  painters.set(input, paint);
  paint();
  let start = null;
  dial.addEventListener('pointerdown', (event) => {
    start = { y: event.clientY, value: Number(input.value) };
    dragging.add(input);
    dial.setPointerCapture(event.pointerId);
    event.preventDefault();
  });
  dial.addEventListener('pointermove', (event) => {
    if (!start) return;
    const value = Math.round(Math.min(16383, Math.max(0, start.value + (start.y - event.clientY) * 16383 / 160)));
    if (value !== Number(input.value)) { input.value = value; paint(); send(); }
  });
  const end = () => { start = null; dragging.delete(input); };
  dial.addEventListener('pointerup', end);
  dial.addEventListener('pointercancel', end);
  dial.addEventListener('lostpointercapture', end);
  dial.addEventListener('dblclick', () => { input.value = input.defaultValue; paint(); send(); });
  input.addEventListener('input', paint);
}

// The master and headphones faders show their value as a bar.
function bindFill(input) {
  const paint = () => input.style.setProperty('--fill', `${percent(input.value)}%`);
  painters.set(input, paint);
  paint();
  input.addEventListener('input', paint);
  input.addEventListener('dblclick', paint);
}

// SETUP: the deck's settings, read while the view is open and changed one at a time;
// each change answers with the settings as they then are.
let settings = null;
let settingsTimer = null;
function uptime(seconds) {
  const s = Number(seconds) || 0;
  const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60;
  return h ? `${h} h ${m} min` : `${m} min ${s % 60} s`;
}
function renderSettings(data) {
  settings = data;
  const mark = (selector, value) => {
    for (const button of document.querySelectorAll(`${selector} button`)) {
      button.classList.toggle('on', button.dataset.value === String(value));
    }
  };
  mark('[data-setting="load_lock"]', data.load_lock ? 1 : 0);
  mark('[data-setting="jog"][data-jog="1"]', data.jog[0]);
  mark('[data-setting="jog"][data-jog="2"]', data.jog[1]);
  mark('[data-setting="trim"]', data.trim_db);
  mark('[data-setting="cue"]', data.cue);
  mark('[data-setting="screensaver"]', data.screensaver_min);
  // The S2 MK3 and the Inpulse 500 need MAIN themselves: it plays on them whatever was chosen.
  const unsuited = data.main_dac_suits === false;
  mark('[data-setting="main"]', unsuited ? 'controller' : data.main);
  $('#main-dac').disabled = unsuited;
  // The PCM5102A chosen but its I2S driver would not start: MAIN is silent.
  $('#main-dac').textContent = unsuited ? 'UNAVAILABLE' : data.main_failed ? 'DAC FAILED' : 'EXT DAC';
  $('#brightness').textContent = `${data.brightness.percent} %`;
  const info = data.info || {};
  $('#info-network').textContent = info.network || '—';
  $('#info-firmware').textContent = info.firmware || '—';
  runningFirmware = info.firmware || '';
  $('#info-slot').textContent = info.slot || '—';
  $('#info-built').textContent = info.built || '—';
  $('#info-controller').textContent = info.controller || 'none';
  // Each stick: its tracks once read, READING… while a stick in is read, NO STICK otherwise.
  const sticks = info.sticks || [];
  for (const n of [1, 2]) {
    const stick = sticks[n - 1] || {};
    $(`#info-usb-${n}`).textContent = stick.media === 'ready'
      ? `${stick.tracks} ${stick.tracks === 1 ? 'TRACK' : 'TRACKS'}`
      : { reading: 'READING…', removed: 'NO STICK', unsupported: 'CHECK VOLUME',
          catalog_error: 'CATALOG ERROR', read_error: 'STICK FAILED' }[stick.media] || '—';
  }
  $('#info-uptime').textContent = uptime(info.uptime_s);
  $('#info-reset').textContent = info.reset || '—';
  $('#info-clock').textContent = typeof info.clock === 'number'
    ? new Date(info.clock * 1000).toLocaleString() : 'not set';
  renderProfiles(data.profiles || []);
}
// The controller profiles the deck carries: the attached controller's marked ACTIVE, and
// those tried on this deck's hardware TESTED.
function renderProfiles(profiles) {
  const list = $('#profiles');
  list.replaceChildren();
  for (const profile of profiles) {
    const row = document.createElement('li');
    row.className = profile.active ? 'active' : '';
    const name = document.createElement('b');
    name.textContent = profile.name;
    const id = document.createElement('code');
    id.textContent = profile.id;
    row.append(name, id);
    for (const [shown, text, on] of [[profile.active, 'ACTIVE', true], [profile.tested, 'TESTED', false]]) {
      if (!shown) continue;
      const tag = document.createElement('span');
      tag.className = on ? 'tag on' : 'tag';
      tag.textContent = text;
      row.append(tag);
    }
    list.append(row);
  }
}
// The query that changes one setting; null for a brightness already at its end.
function settingParams(name, value, jog) {
  const params = new URLSearchParams({ name });
  if (name === 'brightness') {
    if (!settings) return null;
    const b = settings.brightness;
    const next = Math.min(b.max, Math.max(b.min, b.percent + Number(value) * b.step));
    if (next === b.percent) return null;
    params.set('value', next);
  } else {
    params.set('value', value);
  }
  if (jog) params.set('deck', jog);
  return params;
}
// A new password for the deck's network: checked here as the deck checks it, sent in the
// body only, and never kept by the page.
function passwordProblem(password) {
  if (/^[0-9a-fA-F]{64}$/.test(password)) return null;
  if (password.length < 8 || password.length > 63) return 'Password must be 8 to 63 characters';
  if (!/^[\x20-\x7e]*$/.test(password)) return 'Use letters, digits, spaces and common symbols only';
  if (/["\\]/.test(password)) return 'Quotes and backslashes cannot be used';
  return null;
}
async function changePassword(password) {
  const problem = passwordProblem(password);
  if (problem) { message(problem); return false; }
  try {
    const response = await fetch('/api/network', {
      method: 'POST',
      headers: { 'X-DDJ-Control': '1', 'Content-Type': 'application/json' },
      body: JSON.stringify({ password }),
    });
    message(await response.text() || `Request failed (${response.status})`);
    return response.ok;
  } catch (error) {
    message('Deck unreachable');
    return false;
  }
}
// A firmware bundle: the signed header (188 bytes) and an image of at most a 6 MiB slot.
const BUNDLE_MIN = 188 + 24;
const BUNDLE_MAX = 188 + 6 * 1024 * 1024;
function firmwareProblem(file) {
  if (!file) return 'Choose a .ddjota bundle';
  if (!/\.ddjota$/i.test(file.name)) return 'A firmware bundle ends in .ddjota';
  if (file.size < BUNDLE_MIN || file.size > BUNDLE_MAX) return 'That file is not a firmware bundle';
  return null;
}
// The firmware the deck runs, as its settings last said.
let runningFirmware = '';
// A build's number: the digits after its version's leading `s` (s291, s254f).
function buildNumber(version) {
  const match = /^s(\d+)/.exec(version || '');
  return match ? Number(match[1]) : null;
}
// Whether `version` is a later build than `running`, as the deck judges it.
function newerBuild(version, running) {
  const next = buildNumber(version);
  const now = buildNumber(running);
  return next !== null && now !== null && next > now;
}
// The bundle's signed version: its header's bytes 52 to 84, up to the first zero.
async function bundleVersion(file) {
  const bytes = new Uint8Array(await file.slice(52, 84).arrayBuffer());
  const end = bytes.indexOf(0);
  return String.fromCharCode(...bytes.subarray(0, end < 0 ? bytes.length : end));
}
// What the deck's refusal means.
function firmwareRefusal(status, text) {
  return {
    400: 'Not a bundle signed for this deck',
    409: 'Stop both decks first',
    412: 'Not newer than the firmware the deck runs',
    413: 'That file is not a firmware bundle',
    500: 'The deck could not write the firmware; it keeps the one it runs',
    503: 'Another update is in progress',
  }[status] || text || `Update failed (${status})`;
}
// Sends the bundle whole as the request body, showing its progress. The deck answers
// once the firmware is in its slot and checked, then restarts into it. A build no newer
// than the one running goes only once the owner confirms it: the deck refuses it
// otherwise, and this asks before the upload rather than after.
async function installFirmware(file) {
  const problem = firmwareProblem(file);
  if (problem) { message(problem); return false; }
  const version = await bundleVersion(file);
  const older = !newerBuild(version, runningFirmware);
  if (older && !confirm(`${version || 'This bundle'} is not newer than ${runningFirmware || 'the firmware'} on the deck. Install it anyway?`)) {
    message('Not installed: the deck keeps its firmware');
    return false;
  }
  const progress = $('#firmware-progress');
  const request = new XMLHttpRequest();
  request.open('POST', older ? '/api/ota/p4?older=1' : '/api/ota/p4');
  request.setRequestHeader('X-DDJ-Control', '1');
  request.setRequestHeader('Content-Type', 'application/octet-stream');
  progress.hidden = false;
  progress.value = 0;
  message('Sending the firmware…', true);
  request.upload.onprogress = (event) => {
    if (event.lengthComputable) progress.value = Math.round(event.loaded / event.total * 100);
  };
  request.onload = () => {
    if (request.status === 200) {
      progress.value = 100;
      message('Installed: the deck restarts, and this page reconnects', true);
    } else {
      progress.hidden = true;
      message(firmwareRefusal(request.status, request.responseText));
    }
  };
  request.onerror = () => { progress.hidden = true; message('Upload interrupted: the deck keeps its firmware'); };
  request.send(file);
  return true;
}
async function loadSettings() {
  try {
    const response = await fetch('/api/settings', { cache: 'no-store' });
    if (response.ok) renderSettings(await response.json());
    else message('Settings unavailable');
  } catch (error) {
    message('Deck unreachable');
  }
}
async function changeSetting(params) {
  if (!params) return;
  try {
    const response = await fetch(`/api/settings?${params}`, { method: 'POST', headers: { 'X-DDJ-Control': '1' } });
    if (response.ok) { message(''); renderSettings(await response.json()); }
    else message(await response.text() || `Request failed (${response.status})`);
  } catch (error) {
    message('Deck unreachable');
  }
}

function setView(view) {
  $('.console').dataset.view = view;
  if (view === '1' || view === '2') showPads(view);
  // The button by the crossfader goes to the library and back.
  $('#to-library').textContent = view === 'library' ? 'DUAL / MIX' : 'LIBRARY';
  for (const tab of document.querySelectorAll('.tabs button')) tab.classList.toggle('on', tab.dataset.view === view);
  try { localStorage.setItem('ruzina-view', view); } catch (error) { /* private mode */ }
  if (settingsTimer) { clearInterval(settingsTimer); settingsTimer = null; }
  if (view === 'setup') {
    loadSettings();
    settingsTimer = setInterval(loadSettings, 2000);
    return;
  }
  for (const deck of [1, 2]) drawWave(deck);
}

// The deck whose Hot Cues an upright phone shows under both decks.
function showPads(deck) {
  $('.console').dataset.padDeck = deck;
}

function bindControls() {
  // Deck controls and channel strips carry their deck; the master section carries none.
  const deckOf = (element) => element.closest('[data-deck]')?.dataset.deck || null;
  for (const button of document.querySelectorAll('[data-action]')) {
    button.addEventListener('click', () => control(deckOf(button), button.dataset.action, button.dataset.value));
  }
  for (const slider of document.querySelectorAll('[data-continuous]')) {
    const deck = deckOf(slider);
    const action = slider.dataset.continuous;
    const send = () => sendContinuous(`${action}${deck || ''}`, deck, action, slider.value);
    slider.addEventListener('pointerdown', () => dragging.add(slider));
    // A touch the browser takes over (a scroll, a lost capture) ends the drag too, or the
    // slider would ignore the deck's value for good.
    for (const end of ['pointerup', 'pointercancel', 'lostpointercapture']) {
      slider.addEventListener(end, () => dragging.delete(slider));
    }
    slider.addEventListener('change', () => dragging.delete(slider));
    slider.addEventListener('input', send);
    slider.addEventListener('dblclick', () => { slider.value = slider.defaultValue; send(); });
    if (slider.closest('.knob')) bindKnob(slider, send);
    else if (slider.closest('.outs')) bindFill(slider);
  }
  for (const wave of document.querySelectorAll('.wave')) {
    const deck = wave.dataset.deck;
    const bar = $('[data-field="bar"]', wave);
    bar.addEventListener('click', (event) => {
      const duration = Number(wave.dataset.duration) || 0;
      const rect = bar.getBoundingClientRect();
      const fraction = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
      if (!duration) return;
      const params = new URLSearchParams({ action: 'seek', deck, value: Math.round(fraction * duration) });
      if (wave.dataset.generation) params.set('generation', wave.dataset.generation);
      stampBoot(params);
      mutate(`/api/control?${params}`);
    });
  }
  const toggle = $('.eq-toggle');
  toggle.addEventListener('click', () => {
    const folded = $('.mixer').classList.toggle('folded');
    toggle.textContent = folded ? 'EQ ▸' : 'EQ ▾';
    toggle.ariaExpanded = String(!folded);
  });
  for (const button of document.querySelectorAll('[data-pads]')) {
    button.addEventListener('click', () => showPads(button.dataset.pads));
  }
  $('#to-mixer').addEventListener('click', () => setView('mixer'));
  $('#message').addEventListener('click', () => message(''));
  for (const tab of document.querySelectorAll('.tabs button')) {
    tab.addEventListener('click', () => setView(tab.dataset.view));
  }
  for (const group of document.querySelectorAll('[data-setting]')) {
    for (const button of group.querySelectorAll('button')) {
      button.addEventListener('click', () =>
        changeSetting(settingParams(group.dataset.setting, button.dataset.value, group.dataset.jog)));
    }
  }
  for (const button of document.querySelectorAll('[data-brightness]')) {
    button.addEventListener('click', () => changeSetting(settingParams('brightness', button.dataset.brightness)));
  }
  $('#password-show').addEventListener('click', () => {
    const input = $('#password');
    input.type = input.type === 'password' ? 'text' : 'password';
    $('#password-show').textContent = input.type === 'password' ? 'SHOW' : 'HIDE';
  });
  $('#password-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const input = $('#password');
    if (await changePassword(input.value)) input.value = '';
  });
  $('#firmware-form').addEventListener('submit', (event) => {
    event.preventDefault();
    installFirmware($('#firmware-file').files?.[0]);
  });
  $('#to-library').addEventListener('click', () =>
    setView($('.console').dataset.view === 'library' ? 'dual' : 'library'));
  $('#search').addEventListener('input', searchSoon);
  for (const button of document.querySelectorAll('[data-stick]')) {
    button.addEventListener('click', () => showStick(Number(button.dataset.stick)));
  }
  if (typeof window !== 'undefined') {
    window.addEventListener('resize', () => { for (const deck of [1, 2]) drawWave(deck); });
  }
  let view = 'dual';
  try { view = localStorage.getItem('ruzina-view') || 'dual'; } catch (error) { /* private mode */ }
  if (['1', '2', 'mixer', 'library', 'setup'].includes(view)) setView(view);
}

// The deck's network has no internet, so its clock comes from this page: sent once when
// the deck's is unset or more than 5 s off this device's.
async function syncClock() {
  try {
    const response = await fetch('/api/settings', { cache: 'no-store' });
    if (!response.ok) return;
    const clock = (await response.json()).info?.clock;
    const now = Math.round(Date.now() / 1000);
    if (typeof clock === 'number' && Math.abs(clock - now) <= 5) return;
    await fetch('/api/clock', {
      method: 'POST',
      headers: { 'X-DDJ-Control': '1', 'Content-Type': 'application/json' },
      body: JSON.stringify({ unix: now }),
    });
  } catch (error) { /* the deck answers later; the next page load tries again */ }
}

bindControls();
pollStatus();
// A second after the page's first requests, which keep their order.
setTimeout(syncClock, 1000);
if (typeof requestAnimationFrame === 'function') requestAnimationFrame(animate);
