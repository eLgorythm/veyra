// Gate M249: emulation BiDi 1a, raw WS.
// 1 precedence 3 layers + null reset, 2 scoping/errors,
// 3 timezone isolation, 4 locale + Accept-Language,
// 5 UA navigator/header/worker, 6 touch/orientation/screen,
// 7 four unsupported + 1b unknown, 8 old surface + cleanup.
import { spawn } from 'node:child_process';
import http from 'node:http';

const BIN = process.env.VEYRA_BIN || '/home/hatch/workspace/veyra/target/debug/veyra';
const results = [];
const record = (n, ok, d = '') => { results.push(ok); console.error(`[m249] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));

let lastHeaders = {};
const fixture = http.createServer((req, res) => {
  lastHeaders = req.headers;
  if (req.url === '/w.js') {
    res.writeHead(200, {'content-type':'text/javascript','cache-control':'no-store'});
    res.end("onmessage=()=>postMessage(navigator.userAgent+'|'+navigator.language)");
    return;
  }
  res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'});
  res.end('<!doctype html><title>M249</title><body><p>hi</p></body>');
});
await new Promise(r => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;

const server = spawn(BIN, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverErr = ''; server.stderr.on('data', c => serverErr += c);
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url: ' + serverErr)), 10000);
  server.stdout.on('data', chunk => { const m = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } });
});
try {
  const ws = new WebSocket(wsUrl);
  let nextId = 1; const pending = new Map(); const events = [];
  ws.onmessage = msg => { const v = JSON.parse(msg.data); if (v.type === 'event') { events.push(v); return; } const e = pending.get(v.id); if (e) { pending.delete(v.id); e(v); } };
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; setTimeout(() => reject(new Error('ws timeout')), 10000); });
  const send = (method, params) => new Promise(resolve => { const id = nextId++; pending.set(id, resolve); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (ctx, expression) => (await send('script.evaluate', { expression, target: { context: ctx }, awaitPromise: true })).result?.result?.value;

  await send('session.new', { capabilities: {} });
  await send('session.subscribe', { events: ['browsingContext'] });
  const ctx = (await send('browsingContext.create', { type: 'tab' })).result.context;
  const ctx2 = (await send('browsingContext.create', { type: 'tab' })).result.context;
  await send('browsingContext.navigate', { context: ctx, url: origin + '/page' });
  await send('browsingContext.navigate', { context: ctx2, url: origin + '/page' });
  await sleep(400);
  const defaultUA = await ev(ctx, 'navigator.userAgent');

  // 1 precedence: global < userContext < context, null reset falls back
  try {
    const uc = (await send('browser.createUserContext', {})).result.userContext;
    const ctxU = (await send('browsingContext.create', { type: 'tab', userContext: uc })).result.context;
    await send('browsingContext.navigate', { context: ctxU, url: origin + '/page' });
    await sleep(300);
    await send('emulation.setUserAgentOverride', { userAgent: 'UA-GLOBAL' });
    const g1 = await ev(ctx, 'navigator.userAgent');
    const g2 = await ev(ctxU, 'navigator.userAgent');
    await send('emulation.setUserAgentOverride', { userAgent: 'UA-USERCTX', userContexts: [uc] });
    const u1 = await ev(ctxU, 'navigator.userAgent');
    const u2 = await ev(ctx, 'navigator.userAgent');
    await send('emulation.setUserAgentOverride', { userAgent: 'UA-CONTEXT', contexts: [ctxU] });
    const c1 = await ev(ctxU, 'navigator.userAgent');
    await send('emulation.setUserAgentOverride', { userAgent: null, contexts: [ctxU] });
    const r1 = await ev(ctxU, 'navigator.userAgent');
    await send('emulation.setUserAgentOverride', { userAgent: null, userContexts: [uc] });
    const r2 = await ev(ctxU, 'navigator.userAgent');
    await send('emulation.setUserAgentOverride', { userAgent: null });
    const r3 = await ev(ctx, 'navigator.userAgent');
    record('1 precedence 3 layers + null reset',
      g1 === 'UA-GLOBAL' && g2 === 'UA-GLOBAL' && u1 === 'UA-USERCTX' && u2 === 'UA-GLOBAL' &&
      c1 === 'UA-CONTEXT' && r1 === 'UA-USERCTX' && r2 === 'UA-GLOBAL' && r3 === defaultUA,
      JSON.stringify({ g1, g2, u1, u2, c1, r1, r2, r3, defaultUA }));
    globalThis.__uc = uc; globalThis.__ctxU = ctxU;
  } catch (e) { record('1 precedence 3 layers + null reset', false, e.message); }

  // 2 scoping + errors
  try {
    const noScope = await send('emulation.setTimezoneOverride', { timezone: 'Asia/Jakarta' });
    const noScopeLoc = await send('emulation.setLocaleOverride', { locale: 'id-ID' });
    const badCtx = await send('emulation.setTimezoneOverride', { timezone: 'Asia/Jakarta', contexts: ['999999'] });
    const badUc = await send('emulation.setTimezoneOverride', { timezone: 'Asia/Jakarta', userContexts: ['nope'] });
    const both = await send('emulation.setTouchOverride', { maxTouchPoints: 2, contexts: [ctx], userContexts: ['default'] });
    const empty = await send('emulation.setTouchOverride', { maxTouchPoints: 2, contexts: [] });
    const badTouch = await send('emulation.setTouchOverride', { maxTouchPoints: 0, contexts: [ctx] });
    const badLocale = await send('emulation.setLocaleOverride', { locale: '!!', contexts: [ctx] });
    record('2 scoping required + spec errors',
      noScope.error === 'invalid argument' && noScopeLoc.error === 'invalid argument' &&
      badCtx.error === 'no such frame' && badUc.error === 'no such user context' &&
      both.error === 'invalid argument' && empty.error === 'invalid argument' &&
      badTouch.error === 'invalid argument' && badLocale.error === 'invalid argument',
      JSON.stringify({ noScope, badCtx, badUc, both, empty, badTouch, badLocale }));
  } catch (e) { record('2 scoping required + spec errors', false, e.message); }

  // 3 timezone isolation
  try {
    const before2 = await ev(ctx2, 'new Date(2026,0,15,12).getTimezoneOffset()');
    await send('emulation.setTimezoneOverride', { timezone: 'Asia/Jakarta', contexts: [ctx] });
    const off1 = await ev(ctx, 'new Date(2026,0,15,12).getTimezoneOffset()');
    const off2 = await ev(ctx2, 'new Date(2026,0,15,12).getTimezoneOffset()');
    const offsetForm = await send('emulation.setTimezoneOverride', { timezone: '+07:00', contexts: [ctx] });
    const unknownZone = await send('emulation.setTimezoneOverride', { timezone: 'Mars/Olympus', contexts: [ctx] });
    await send('emulation.setTimezoneOverride', { timezone: null, contexts: [ctx] });
    const afterReset = await ev(ctx, 'new Date(2026,0,15,12).getTimezoneOffset()');
    record('3 timezone Date + cross-tab isolation',
      off1 === -420 && off2 === before2 && offsetForm.error === 'invalid argument' &&
      unknownZone.error === 'invalid argument' && afterReset === before2,
      JSON.stringify({ before2, off1, off2, offsetForm, unknownZone, afterReset }));
  } catch (e) { record('3 timezone Date + cross-tab isolation', false, e.message); }

  // 4 locale + Accept-Language
  try {
    await send('emulation.setLocaleOverride', { locale: 'id-ID', contexts: [ctx] });
    const lang = await ev(ctx, 'navigator.language + "|" + navigator.languages.join(",")');
    const lang2 = await ev(ctx2, 'navigator.language');
    await send('browsingContext.navigate', { context: ctx, url: origin + '/echo-locale' });
    await sleep(400);
    const al = lastHeaders['accept-language'] ?? null;
    await send('emulation.setLocaleOverride', { locale: null, contexts: [ctx] });
    record('4 locale navigator + Accept-Language header',
      lang === 'id-ID|id-ID,id' && lang2 !== 'id-ID' && al === 'id-ID,id;q=0.9',
      JSON.stringify({ lang, lang2, al }));
  } catch (e) { record('4 locale navigator + Accept-Language header', false, e.message); }

  // 5 UA navigator + header + worker
  try {
    await send('emulation.setUserAgentOverride', { userAgent: 'GateUA/9.9', contexts: [ctx] });
    await send('emulation.setLocaleOverride', { locale: 'fr-FR', contexts: [ctx] });
    const nav = await ev(ctx, 'navigator.userAgent');
    await send('browsingContext.navigate', { context: ctx, url: origin + '/echo-ua' });
    await sleep(400);
    const wireUA = lastHeaders['user-agent'] ?? null;
    const worker = await ev(ctx, `new Promise(res => { const w = new Worker('/w.js'); w.onmessage = e => res(e.data); w.onerror = e => res('ERR:'+e.message); w.postMessage(1); setTimeout(() => res('TIMEOUT'), 5000); })`);
    await send('emulation.setUserAgentOverride', { userAgent: null, contexts: [ctx] });
    await send('emulation.setLocaleOverride', { locale: null, contexts: [ctx] });
    record('5 UA navigator + header + worker',
      nav === 'GateUA/9.9' && wireUA === 'GateUA/9.9' && worker === 'GateUA/9.9|fr-FR',
      JSON.stringify({ nav, wireUA, worker }));
  } catch (e) { record('5 UA navigator + header + worker', false, e.message); }

  // 6 touch / orientation / screenSettings
  try {
    await ev(ctx, 'window.__ori = []; screen.orientation.addEventListener("change", () => window.__ori.push(screen.orientation.type)); "armed"');
    await send('emulation.setTouchOverride', { maxTouchPoints: 5, contexts: [ctx] });
    await send('emulation.setScreenOrientationOverride', { screenOrientation: { natural: 'portrait', type: 'portrait-secondary' }, contexts: [ctx] });
    await send('emulation.setScreenSettingsOverride', { screenArea: { width: 1111, height: 777 }, contexts: [ctx] });
    const vals = await ev(ctx, '[navigator.maxTouchPoints, screen.orientation.type, screen.width, screen.height, screen.availWidth, screen.availHeight, window.__ori.join(",")].join("|")');
    const other = await ev(ctx2, 'navigator.maxTouchPoints');
    await send('emulation.setTouchOverride', { maxTouchPoints: null, contexts: [ctx] });
    await send('emulation.setScreenOrientationOverride', { screenOrientation: null, contexts: [ctx] });
    await send('emulation.setScreenSettingsOverride', { screenArea: null, contexts: [ctx] });
    const reset = await ev(ctx, '[navigator.maxTouchPoints, screen.width === innerWidth].join("|")');
    record('6 touch/orientation/screenSettings + change event',
      vals === '5|portrait-secondary|1111|777|1111|777|portrait-secondary' &&
      other === 0 && reset === '0|true',
      JSON.stringify({ vals, other, reset }));
  } catch (e) { record('6 touch/orientation/screenSettings + change event', false, e.message); }

  // 7 unsupported explicit + 1b known since M250 (pin
  // updated in M250: geolocation/mediaFeatures were
  // 'unknown method' until emulation 1b landed)
  try {
    const sb = await send('emulation.setScrollbarTypeOverride', { scrollbarType: 'overlay' });
    const tl = await send('emulation.setTextLayoutModeOverride', { textLayoutMode: 'mobile' });
    const fc = await send('emulation.setForcedColorsModeThemeOverride', { theme: 'dark' });
    const vm = await send('emulation.setViewportMetaOverride', { viewportMeta: true });
    const badShape = await send('emulation.setScrollbarTypeOverride', { scrollbarType: 'weird' });
    const geo = await send('emulation.setGeolocationOverride', { coordinates: { latitude: 0, longitude: 0 }, contexts: [ctx] });
    const media = await send('emulation.setMediaFeaturesOverride', { features: {}, contexts: [ctx] });
    record('7 four unsupported explicit, 1b known (M250)',
      [sb, tl, fc, vm].every(r => r.error === 'unsupported operation') &&
      badShape.error === 'invalid argument' &&
      geo.type === 'success' && media.type === 'success',
      JSON.stringify({ sb, tl, fc, vm, badShape, geo, media }));
  } catch (e) { record('7 four unsupported explicit, 1b known (M250)', false, e.message); }

  // 8 old surface + session cleanup
  try {
    const vp = await send('browsingContext.setViewport', { context: ctx, viewport: { width: 900, height: 600 } });
    await send('emulation.setUserAgentOverride', { userAgent: 'UA-SESSION', contexts: [ctx] });
    const during = await ev(ctx, 'navigator.userAgent');
    await send('session.end', {});
    await send('session.new', { capabilities: {} });
    const after = await ev(ctx, 'navigator.userAgent');
    record('8 old surface intact + session cleanup',
      vp.type === 'success' && during === 'UA-SESSION' && after === defaultUA,
      JSON.stringify({ vp, during, after, defaultUA }));
  } catch (e) { record('8 old surface intact + session cleanup', false, e.message); }

  ws.close();
} finally {
  server.kill();
  fixture.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m249] ${passed}/8 passed`);
process.exit(passed === 8 ? 0 : 1);
