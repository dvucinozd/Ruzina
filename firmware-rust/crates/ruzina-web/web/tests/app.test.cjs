const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
class Element {
  constructor() {
    this.children=[]; this.listeners={}; this.value=''; this.dataset={}; this.style={};
    this.classList={add(){},remove(){},toggle(){}}; this.elements=new Map();
  }
  querySelector(s) { if(!this.elements.has(s)) this.elements.set(s,new Element()); return this.elements.get(s); }
  querySelectorAll() { return []; }
  append(...children) {for(const c of children) if(c.fragment) this.children.push(...c.children); else this.children.push(c);}
  replaceChildren(...children) {this.children=[]; this.append(...children);}
  addEventListener(type,cb) {this.listeners[type]=cb;}
  click() {this.listeners.click?.();}
}
function harness() {
  const document=new Element(); document.createElement=()=>new Element();
  document.createDocumentFragment=()=>Object.assign(new Element(),{fragment:true});
  const waves=[1,2].map(deck=>{const wave=document.querySelector(`.wave[data-deck="${deck}"]`); wave.dataset.deck=String(deck); return wave;});
  const sticks=[1,2].map(n=>{const b=document.querySelector(`[data-stick="${n}"]`); b.dataset.stick=String(n); return b;});
  document.querySelectorAll=s=>s==='.wave'?waves:s==='[data-stick]'?sticks:[];
  const calls=[]; const timers=[]; let now=0; const uploads=[];
  class XMLHttpRequest {
    constructor() { this.headers={}; this.upload={}; uploads.push(this); }
    open(method,url) { this.method=method; this.url=url; }
    setRequestHeader(name,value) { this.headers[name]=value; }
    send(body) { this.body=body; }
  }
  const context=vm.createContext({document, URLSearchParams, Uint32Array, XMLHttpRequest,
    crypto:{getRandomValues:a=>a}, Date:{now:()=>now},
    setTimeout:(fn,delay)=>{timers.push({fn,delay});return timers.length;},
    clearTimeout:id=>{if(id&&timers[id-1]) timers[id-1].cleared=true;},
    fetch:(url,init)=>new Promise((resolve,reject)=>calls.push({url,init,resolve,reject}))});
  vm.runInContext(fs.readFileSync(path.join(__dirname,'../app.js'),'utf8')+
    '\nglobalThis.testApi={control,pollStatus,renderDeck,dragging,renderSettings,settingParams,passwordProblem,changePassword,firmwareProblem,installFirmware,knobText,setView};',context);
  const status=(revision,boot=1)=>({stamp:{boot,sequence:calls.length,library_revision:revision},
    deck1:{state_text:'IDLE',pitch_percent:0},deck2:{state_text:'IDLE',pitch_percent:0},mixer:{}});
  const reply=(call,body)=>call.resolve({ok:true,json:async()=>body,text:async()=>''});
  const flush=async()=>{for(let i=0;i<12;i++) await Promise.resolve();};
  return {document,calls,context,reply,flush,status,setNow:n=>{now=n},uploads,timers,sticks};
}
const track=(title='Old')=>({track_key:42,title,artist:'Artist',bpm:120,duration_ms:1000});
test('old row cannot load with a new generation',async()=>{
  const h=harness(); h.reply(h.calls[0],h.status(10)); await h.flush();
  h.reply(h.calls[1],{generation:10,tracks:[track()],next:null}); await h.flush();
  const old=h.document.querySelector('#tracks').children[0].children[2];
  h.context.testApi.pollStatus(); h.reply(h.calls[2],h.status(11)); await h.flush();
  const before=h.calls.length; old.click(); assert.equal(h.calls.length,before);
});
test('late old success or failure cannot replace a newer snapshot',async()=>{
  for(const reject of [false,true]) {
    const h=harness(); h.reply(h.calls[0],h.status(20)); await h.flush(); const old=h.calls[1];
    h.context.testApi.pollStatus(); h.reply(h.calls[2],h.status(21)); await h.flush();
    h.reply(h.calls[3],{generation:21,tracks:[track('New')],next:null}); await h.flush();
    if(reject) old.reject(Error('old')); else h.reply(old,{generation:20,tracks:[track()],next:null});
    await h.flush();
    assert.equal(h.document.querySelector('#tracks').children[0].children[0].children[0].textContent,'New');
    assert.equal(h.document.querySelector('#library-info').textContent,'1 tracks');
  }
});
test('failed current snapshot retries without a revision change',async()=>{
  const h=harness(); h.reply(h.calls[0],h.status(1)); await h.flush();
  h.calls[1].reject(Error('offline')); await h.flush(); h.setNow(1001);
  h.context.testApi.pollStatus(); h.reply(h.calls[2],h.status(1)); await h.flush();
  assert.match(h.calls[3].url,/api\/library/);
});
test('reboot with same revision and media removal invalidate pending responses',async()=>{
  const h=harness(); h.reply(h.calls[0],h.status(5)); await h.flush();
  const old=h.calls[1]; h.context.testApi.pollStatus(); h.reply(h.calls[2],h.status(5,2)); await h.flush();
  assert.match(h.calls[3].url,/api\/library/);
  h.context.testApi.pollStatus(); h.reply(h.calls[4],h.status(null,2)); await h.flush();
  h.reply(old,{generation:5,tracks:[track()],next:null});
  h.reply(h.calls[3],{generation:5,tracks:[track()],next:null}); await h.flush();
  assert.equal(h.document.querySelector('#tracks').children.length,0);
});
test('mismatched page and repeated next offset never publish partial rows',async()=>{
  for(const page of [{generation:2,tracks:[track()],next:null},{generation:1,tracks:[track()],next:0}]){
    const h=harness(); h.reply(h.calls[0],h.status(1)); await h.flush();
    h.reply(h.calls[1],page); await h.flush();
    assert.equal(h.document.querySelector('#tracks').children.length,0);
    assert.equal(h.calls.length,2);
  }
});
test('USB 2 lists and loads with its own revision, and a stick switch drops the other list',async()=>{
  const h=harness(); const s=h.status(7); s.stamp.library_revisions=[7,3];
  h.reply(h.calls[0],s); await h.flush();
  assert.match(h.calls[1].url,/source=1&offset=0/);
  h.reply(h.calls[1],{generation:7,tracks:[track('One')],next:null}); await h.flush();
  const usb1=h.document.querySelector('#tracks').children[0].children[2];
  h.sticks[1].click(); await h.flush();
  assert.match(h.calls[2].url,/api\/library\?source=2&offset=0/);
  let before=h.calls.length; usb1.click(); assert.equal(h.calls.length,before);
  h.reply(h.calls[2],{generation:3,tracks:[track('Two')],next:null}); await h.flush();
  assert.equal(h.document.querySelector('#tracks').children[0].children[0].children[0].textContent,'Two');
  h.document.querySelector('#tracks').children[0].children[3].click();
  const load=h.calls[h.calls.length-1].url;
  assert.match(load,/api\/load\?/); assert.match(load,/generation=3/); assert.match(load,/deck=2/); assert.match(load,/source=2/);
  h.context.testApi.pollStatus(); const gone=h.status(7); gone.stamp.library_revisions=[7,null];
  const poll=h.calls[h.calls.length-1]; assert.match(poll.url,/api\/status/); h.reply(poll,gone); await h.flush();
  assert.equal(h.document.querySelector('#library-info').textContent,'No media on USB 2');
  assert.equal(h.document.querySelector('#tracks').children.length,0);
});

test('pitch reflects raw fader, preserves drag and never emits control on render',()=>{
  const h=harness(); const card=h.document.querySelector('.deck[data-deck="1"]');
  const slider=card.querySelector('[data-continuous="pitch"]');
  for(const raw of [0,8192,16383]){
    h.context.testApi.renderDeck(1,{state_text:'IDLE',pitch_percent:6,pitch_raw:raw},{});
    assert.equal(slider.value,raw);
  }
  h.context.testApi.dragging.add(slider);
  h.context.testApi.renderDeck(1,{state_text:'READY',pitch_percent:-5,pitch_raw:100},{});
  assert.equal(slider.value,16383);
  h.context.testApi.dragging.delete(slider);
  h.context.testApi.renderDeck(1,{state_text:'READY',pitch_percent:-5,pitch_raw:100},{});
  assert.equal(slider.value,100); assert.equal(h.calls.length,1);
});
test('a Hot Cue carries the shown deck generation, including zero',async()=>{
  const h=harness(); const status=h.status(3); status.stamp.load_generations=[0,9];
  h.reply(h.calls[0],status); await h.flush();
  for(const [deck,generation] of [[1,'0'],[2,'9']]){
    h.context.testApi.control(deck,'hot_cue',4);
    const params=new URLSearchParams(h.calls.at(-1).url.split('?')[1]);
    assert.equal(params.get('generation'),generation);
    assert.equal(params.get('value'),'4');
  }
});
test('a seek carries the load generation of the track it was meant for',async()=>{
  const h=harness(); const status=h.status(3); status.stamp.load_generations=[4,9];
  status.deck2={state_text:'READY',pitch_percent:0,duration_ms:1000,position_ms:0};
  h.reply(h.calls[0],status); await h.flush();
  const bar=h.document.querySelector('.wave[data-deck="2"]').querySelector('[data-field="bar"]');
  bar.getBoundingClientRect=()=>({left:0,width:100});
  const before=h.calls.length; bar.listeners.click({clientX:25});
  const seek=new URL(h.calls[before].url,'http://deck').searchParams;
  assert.equal(seek.get('action'),'seek'); assert.equal(seek.get('deck'),'2');
  assert.equal(seek.get('value'),'250'); assert.equal(seek.get('generation'),'9');
});
test('a Hot Cue, a seek and a load carry the boot the page showed',async()=>{
  const h=harness(); const status=h.status(3,6); status.stamp.load_generations=[1,1];
  status.deck1={state_text:'READY',pitch_percent:0,duration_ms:1000,position_ms:0};
  h.reply(h.calls[0],status); await h.flush();
  h.reply(h.calls[1],{generation:3,tracks:[track()],next:null}); await h.flush();
  const last=()=>new URL(h.calls.at(-1).url,'http://deck').searchParams;
  h.context.testApi.control(1,'hot_cue',4); assert.equal(last().get('boot'),'6');
  const bar=h.document.querySelector('.wave[data-deck="1"]').querySelector('[data-field="bar"]');
  bar.getBoundingClientRect=()=>({left:0,width:100});
  bar.listeners.click({clientX:25});
  assert.equal(last().get('action'),'seek'); assert.equal(last().get('boot'),'6');
  h.document.querySelector('#tracks').children[0].children[2].click();
  assert.match(h.calls.at(-1).url,/api\/load\?/); assert.equal(last().get('boot'),'6');
  h.context.testApi.control(1,'play_pause'); assert.equal(last().get('boot'),null);
});
test('the page names the deck it drives',async()=>{
  const h=harness(); h.reply(h.calls[0],{...h.status(10),name:'Ruzina-AB2D'}); await h.flush();
  assert.equal(h.document.querySelector('#deck-name').textContent,'Ruzina-AB2D');
  assert.equal(h.document.title,'Ruzina-AB2D · RUZINA');
});
test('a deck shows its tempo to the hundredth and the master clock follows the sync master',async()=>{
  const h=harness(); const status=h.status(null);
  status.deck2={state_text:'PLAYING',playing:true,pitch_percent:-1.59,tempo_x100:12600,sync_master:true};
  h.reply(h.calls[0],status); await h.flush();
  const card=h.document.querySelector('.deck[data-deck="2"]');
  assert.equal(card.querySelector('[data-field="bpm"]').textContent,'126');
  assert.equal(card.querySelector('[data-field="bpm-fraction"]').textContent,'.00');
  assert.equal(card.querySelector('[data-field="tempo"]').textContent,'-1.59%');
  assert.equal(h.document.querySelector('#mclk').textContent,'126.00');
});
test('the overview is fetched once per track and a stale answer is dropped',async()=>{
  const h=harness();
  const fresh=()=>({...h.status(null),deck1:{state_text:'READY',pitch_percent:0,duration_ms:1000,track_key:7}});
  h.reply(h.calls[0],fresh()); await h.flush();
  assert.equal(h.calls[1].url,'/api/wave?deck=1');
  h.reply(h.calls[1],{track_key:6,peaks:'00ff'}); await h.flush();
  // A stale answer waits a second before the page asks again.
  h.context.testApi.pollStatus(); h.reply(h.calls[2],fresh()); await h.flush();
  assert.equal(h.calls.length,3);
  h.setNow(1001); h.context.testApi.pollStatus(); h.reply(h.calls[3],fresh()); await h.flush();
  assert.equal(h.calls[4].url,'/api/wave?deck=1');
  h.reply(h.calls[4],{track_key:7,peaks:'00ff'}); await h.flush();
  h.context.testApi.pollStatus(); h.reply(h.calls[5],fresh()); await h.flush();
  assert.equal(h.calls.length,6);
});
test('the same track key on another load fetches its own overview',async()=>{
  const h=harness();
  // Row 1 of the first stick, then row 1 of the next: the key repeats, the load does not.
  const loaded=(generation,key=1)=>{const s=h.status(null);
    s.stamp.load_generations=[generation,0];
    s.deck1={state_text:'READY',pitch_percent:0,duration_ms:1000,track_key:key}; return s;};
  h.reply(h.calls[0],loaded(1)); await h.flush();
  assert.equal(h.calls[1].url,'/api/wave?deck=1');
  h.reply(h.calls[1],{track_key:1,peaks:'00ff'}); await h.flush();
  h.context.testApi.pollStatus(); h.reply(h.calls[2],loaded(1)); await h.flush();
  assert.equal(h.calls.length,3,'the same load asks once');
  // The deck empties (stick out), then loads row 1 of the new stick.
  h.context.testApi.pollStatus(); h.reply(h.calls[3],loaded(2,0)); await h.flush();
  assert.equal(h.calls.length,4);
  h.context.testApi.pollStatus(); h.reply(h.calls[4],loaded(3)); await h.flush();
  assert.equal(h.calls[5].url,'/api/wave?deck=1');
});
const deckSettings=()=>({load_lock:false,jog:['vinyl','cdj'],brightness:{percent:25,min:10,max:50,step:5},
  trim_db:3,screensaver_min:2,main:'controller',main_failed:false,info:{network:'Ruzina-AB2D',firmware:'v1',built:'Nov 25 2026 12:00:00',controller:'',sticks:[{tracks:25,media:'ready'},{tracks:0,media:'removed'}],uptime_s:3725,slot:'ota_1',reset:'POWER DIP (brownout) after 277 s, no. 2'},
  profiles:[{name:'Pioneer DDJ-FLX4',id:'2B73:0045',tested:true,active:true},{name:'Numark DJ2GO2 Touch',id:'15E4:0050',tested:false,active:false}]});
test('the setup page shows the deck\'s settings and information',()=>{
  const h=harness(); h.context.testApi.renderSettings(deckSettings());
  assert.equal(h.document.querySelector('#brightness').textContent,'25 %');
  assert.equal(h.document.querySelector('#info-controller').textContent,'none');
  assert.equal(h.document.querySelector('#info-usb-1').textContent,'25 TRACKS');
  assert.equal(h.document.querySelector('#info-usb-2').textContent,'NO STICK');
  assert.equal(h.document.querySelector('#info-uptime').textContent,'1 h 2 min');
  assert.equal(h.document.querySelector('#info-reset').textContent,'POWER DIP (brownout) after 277 s, no. 2');
  assert.equal(h.document.querySelector('#main-dac').textContent,'EXT DAC');
  h.context.testApi.renderSettings({...deckSettings(),main:'dac',main_failed:true});
  assert.equal(h.document.querySelector('#main-dac').textContent,'DAC FAILED');
  h.context.testApi.renderSettings({...deckSettings(),main:'dac',main_dac_suits:false});
  assert.equal(h.document.querySelector('#main-dac').textContent,'UNAVAILABLE');
  assert.equal(h.document.querySelector('#main-dac').disabled,true);
  h.context.testApi.renderSettings({...deckSettings(),main:'dac',main_dac_suits:true});
  assert.equal(h.document.querySelector('#main-dac').disabled,false);
});
test('each stick reports its own import or read failure',()=>{
  const h=harness();
  for(const [media,label] of [['reading','READING…'],['unsupported','CHECK VOLUME'],['catalog_error','CATALOG ERROR'],['read_error','STICK FAILED']]){
    const settings=deckSettings();
    settings.info.sticks[1].media=media;
    h.context.testApi.renderSettings(settings);
    assert.equal(h.document.querySelector('#info-usb-1').textContent,'25 TRACKS');
    assert.equal(h.document.querySelector('#info-usb-2').textContent,label);
  }
});
test('a setting change names one setting, and the brightness steps within its range',()=>{
  const h=harness(); const api=h.context.testApi;
  assert.equal(api.settingParams('brightness','1'),null);
  api.renderSettings(deckSettings());
  assert.equal(String(api.settingParams('brightness','1')),'name=brightness&value=30');
  assert.equal(String(api.settingParams('brightness','-1')),'name=brightness&value=20');
  api.renderSettings({...deckSettings(),brightness:{percent:50,min:10,max:50,step:5}});
  assert.equal(api.settingParams('brightness','1'),null);
  assert.equal(String(api.settingParams('jog','cdj','2')),'name=jog&value=cdj&deck=2');
  assert.equal(String(api.settingParams('main','dac')),'name=main&value=dac');
  assert.equal(String(api.settingParams('load_lock','1')),'name=load_lock&value=1');
});
test('a new network password is checked, then sent in the body only',async()=>{
  const h=harness(); const api=h.context.testApi;
  assert.equal(api.passwordProblem('short'),'Password must be 8 to 63 characters');
  assert.equal(api.passwordProblem('lozinka čaša'),'Use letters, digits, spaces and common symbols only');
  assert.equal(api.passwordProblem('say "hi" now'),'Quotes and backslashes cannot be used');
  assert.equal(api.passwordProblem('club night 42'),null);
  assert.equal(api.passwordProblem('ab'.repeat(32)),null);
  const before=h.calls.length;
  assert.equal(await api.changePassword('short'),false);
  assert.equal(h.calls.length,before);
  const sent=api.changePassword('club night 42');
  const call=h.calls[h.calls.length-1];
  assert.equal(call.url,'/api/network');
  call.resolve({ok:true,text:async()=>'Saved.'});
  assert.equal(await sent,true);
});
test('the setup page names the deck\'s network',()=>{
  const h=harness(); h.context.testApi.renderSettings(deckSettings());
  assert.equal(h.document.querySelector('#info-network').textContent,'Ruzina-AB2D');
});
test('the setup page lists the controller profiles, the attached one marked',()=>{
  const h=harness(); h.context.testApi.renderSettings(deckSettings());
  const rows=h.document.querySelector('#profiles').children;
  assert.equal(rows.length,2);
  assert.equal(rows[0].className,'active');
  assert.equal(rows[0].children.map(c=>c.textContent).join('|'),'Pioneer DDJ-FLX4|2B73:0045|ACTIVE|TESTED');
  assert.equal(rows[1].children.map(c=>c.textContent).join('|'),'Numark DJ2GO2 Touch|15E4:0050');
});
test('the setup page shows the slot the firmware runs from',()=>{
  const h=harness(); h.context.testApi.renderSettings(deckSettings());
  assert.equal(h.document.querySelector('#info-slot').textContent,'ota_1');
});
// A bundle file whose signed header names `version`.
const bundleFile=(version,size=3431308)=>({name:`${version}.ddjota`,size,
  slice:(start,end)=>({arrayBuffer:async()=>{
    const header=new Uint8Array(188); for(let i=0;i<version.length;i++) header[52+i]=version.charCodeAt(i);
    return header.slice(start,end).buffer;}})});
test('a firmware bundle is checked, then sent whole with the control marker',async()=>{
  const h=harness(); const api=h.context.testApi;
  const settings=deckSettings(); settings.info.firmware='s209'; api.renderSettings(settings);
  assert.equal(api.firmwareProblem(undefined),'Choose a .ddjota bundle');
  assert.equal(api.firmwareProblem({name:'s210.bin',size:4000000}),'A firmware bundle ends in .ddjota');
  assert.equal(api.firmwareProblem({name:'s210.ddjota',size:100}),'That file is not a firmware bundle');
  assert.equal(api.firmwareProblem({name:'s210.ddjota',size:188+6*1024*1024+1}),'That file is not a firmware bundle');
  assert.equal(await api.installFirmware({name:'notes.txt',size:5000}),false);
  assert.equal(h.uploads.length,0);
  h.context.confirm=()=>{throw Error('a newer build asks nothing');};
  const file=bundleFile('s210');
  assert.equal(await api.installFirmware(file),true);
  const [sent]=h.uploads;
  assert.equal(sent.method,'POST');
  assert.equal(sent.url,'/api/ota/p4');
  assert.equal(sent.headers['X-DDJ-Control'],'1');
  assert.equal(sent.headers['Content-Type'],'application/octet-stream');
  assert.equal(sent.body,file);
  sent.upload.onprogress({lengthComputable:true,loaded:1715654,total:3431308});
  assert.equal(h.document.querySelector('#firmware-progress').value,50);
  sent.status=409; sent.responseText='Conflict'; sent.onload();
  assert.equal(h.document.querySelector('#firmware-progress').hidden,true);
  // The same build, an older one, or one without a number: asked first, and sent with
  // `older=1` only once the owner says yes.
  for (const version of ['s209','s200p','test-sample']) {
    const asked=[]; h.context.confirm=text=>{asked.push(text); return false;};
    assert.equal(await api.installFirmware(bundleFile(version)),false);
    assert.equal(asked.length,1); assert.ok(asked[0].includes('s209'),asked[0]);
    assert.equal(h.uploads.length,1,'nothing sent');
  }
  h.context.confirm=()=>true;
  assert.equal(await api.installFirmware(bundleFile('s208')),true);
  assert.equal(h.uploads[1].url,'/api/ota/p4?older=1');
  h.uploads[1].status=412; h.uploads[1].onload();
  assert.equal(h.document.querySelector('#message').textContent,'Not newer than the firmware the deck runs');
});

test('the page sends its clock a second after loading, only when the deck has none or is off',async()=>{
  for (const [clock,sends] of [[null,true],[1000,false],[990,true]]) {
    const h=harness(); h.setNow(1000*1000);
    const timer=h.timers.find(t=>t.delay===1000);
    assert.ok(timer,'the clock waits a second');
    const before=h.calls.length;
    timer.fn(); await h.flush();
    const settings=h.calls[before];
    assert.equal(settings.url,'/api/settings');
    h.reply(settings,{info:{clock}}); await h.flush();
    const sent=h.calls.slice(before+1).filter(c=>c.url==='/api/clock');
    assert.equal(sent.length,sends?1:0,`clock ${clock}`);
    if (sends) {
      assert.equal(sent[0].init.method,'POST');
      assert.equal(sent[0].init.headers['X-DDJ-Control'],'1');
      assert.deepEqual(JSON.parse(sent[0].init.body),{unix:1000});
    }
  }
});
test('the search redraws the list once typing pauses, from the latest text',async()=>{
  const h=harness(); h.reply(h.calls[0],h.status(10)); await h.flush();
  h.reply(h.calls[1],{generation:10,tracks:[track('Alpha'),track('Beta'),track('Alps')],next:null}); await h.flush();
  const list=h.document.querySelector('#tracks'); const search=h.document.querySelector('#search');
  assert.equal(list.children.length,3);
  const before=h.timers.length;
  search.value='a'; search.listeners.input(); search.value='alp'; search.listeners.input();
  assert.equal(list.children.length,3,'nothing redrawn while typing');
  const waits=h.timers.slice(before).filter(t=>t.delay===150);
  assert.equal(waits.length,2,'each key starts the wait again');
  assert.deepEqual(waits.map(t=>!!t.cleared),[true,false],'the first key\'s wait is called off');
  waits[1].fn();
  assert.deepEqual(list.children.map(row=>row.children[0].children[0].textContent),['Alpha','Alps']);
  search.value='z'; search.listeners.input();
  assert.equal(h.timers.slice(before).filter(t=>t.delay===150).length,3,'a later key waits again');
});
test('a knob shows its figure: an EQ around 0.0, the filter around CTR',()=>{
  const {knobText}=harness().context.testApi;
  assert.deepEqual([0,8192,8200,16383].map(v=>knobText('eq_low',v)),['-12.0','0.0','0.0','+12.0']);
  assert.deepEqual([0,4096,8192,8220,16383].map(v=>knobText('filter',v)),['LPF 100','LPF 50','CTR','CTR','HPF 100']);
});
test('a row is marked with the deck that has its track, from the same stick only',async()=>{
  const h=harness(); const s=h.status(10); s.deck1={state_text:'READY',pitch_percent:0,track_key:42,source:1};
  s.deck2={state_text:'READY',pitch_percent:0,track_key:7,source:2};
  h.reply(h.calls[0],s); await h.flush();
  const library=h.calls.find(c=>/api\/library/.test(c.url));
  h.reply(library,{generation:10,tracks:[track('Mine'),{...track('Other'),track_key:7}],next:null}); await h.flush();
  const marks=()=>h.document.querySelector('#tracks').children.map(row=>row.children[0].children[2].textContent||'');
  assert.deepEqual(marks(),['ON D1','']);
  assert.equal(h.document.querySelector('#tracks').children[0].children.length,4,'name, figures, LOAD 1, LOAD 2');
  h.context.testApi.pollStatus(); const next=h.status(10); next.deck2={state_text:'READY',pitch_percent:0,track_key:42,source:1};
  h.reply(h.calls[h.calls.length-1],next); await h.flush();
  assert.deepEqual(marks(),['ON D2','']);
});
test('the button by the crossfader goes to the library and back',()=>{
  const h=harness(); const button=h.document.querySelector('#to-library'); const page=h.document.querySelector('.console');
  button.click(); assert.equal(page.dataset.view,'library'); assert.equal(button.textContent,'DUAL / MIX');
  button.click(); assert.equal(page.dataset.view,'dual'); assert.equal(button.textContent,'LIBRARY');
  h.context.testApi.setView('2'); assert.equal(page.dataset.padDeck,'2','the pads follow a deck\'s own view');
});
test('no layout hides CLEAR, which alone ends a loop',()=>{
  const css=fs.readFileSync(path.join(__dirname,'..','style.css'),'utf8');
  for (const [,rule,body] of css.matchAll(/([^{}]*)\{([^{}]*)\}/g))
    assert.ok(!(/\.clear\b/.test(rule)&&/display:\s*none/.test(body)),rule.trim());
});
