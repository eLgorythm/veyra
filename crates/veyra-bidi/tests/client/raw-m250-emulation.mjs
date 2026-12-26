// Gate M250: emulation BiDi 1b, raw WS.
// 1 geolocation coordinates, 2 geo error/permission/reset,
// 3 geo isolation + watch, 4 media matchMedia+computed,
// 5 media unsupported all-or-nothing, 6 network offline,
// 7 WS disconnect + scripting isolation, 8 old surface +
// session cleanup.
import { spawn } from 'node:child_process';
import http from 'node:http';
import { WebSocketServer } from 'ws';

const BIN = process.env.VEYRA_BIN || '/home/hatch/workspace/veyra/target/debug/veyra';
const results = [];
const record = (n, ok, d = '') => { results.push(ok); console.error(`[m250] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  if (req.url === '/script') {
    res.end('<!doctype html><title>S</title><body><script>window.__ran=(window.__ran||0)+1</script><p>s</p></body>');
    return;
  }
  res.end(`<!doctype html><title>M250</title><style>
    body { color: rgb(10, 20, 30); }
    @media (prefers-color-scheme: dark) { body { color: rgb(200, 210, 220); } }
    @media (prefers-reduced-motion: reduce) { body { background-color: rgb(1, 2, 3); } }
  </style><body><p>hi</p></body>`);
});
const wss = new WebSocketServer({ server: fixture });
wss.on('connection', ws => ws.on('message', m => ws.send(m)));
await new Promise(r => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const wsOrigin = `ws://127.0.0.1:${fixture.address().port}`;

const server = spawn(BIN, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverErr = ''; server.stderr.on('data', c => serverErr += c);
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url: ' + serverErr)), 10000);
  server.stdout.on('data', chunk => { const m = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } });
});
try {
  const ws = new WebSocket(wsUrl);
  let nextId = 1; const pending = new Map();
  ws.onmessage = msg => { const v = JSON.parse(msg.data); if (v.type === 'event') return; const e = pending.get(v.id); if (e) { pending.delete(v.id); e(v); } };
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; setTimeout(() => reject(new Error('ws timeout')), 10000); });
  const send = (method, params) => new Promise(resolve => { const id = nextId++; pending.set(id, resolve); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (ctx, expression) => (await send('script.evaluate', { expression, target: { context: ctx }, awaitPromise: true })).result?.result?.value;
  const geoCall = ctx => ev(ctx, `new Promise(res => {
    let sync = true;
    navigator.geolocation.getCurrentPosition(
      p => res(['ok', sync, p.coords.latitude, p.coords.longitude, p.coords.accuracy,
        p.coords.altitude, p instanceof GeolocationPosition,
        p.coords instanceof GeolocationCoordinates,
        navigator.geolocation instanceof Geolocation,
        typeof p.timestamp].join('|')),
      e => res(['err', sync, e.code, e instanceof GeolocationPositionError,
        GeolocationPositionError.PERMISSION_DENIED].join('|')));
    sync = false;
    setTimeout(() => res('TIMEOUT'), 4000);
  })`);

  await send('session.new', { capabilities: {} });
  const ctx = (await send('browsingContext.create', { type: 'tab' })).result.context;
  const ctx2 = (await send('browsingContext.create', { type: 'tab' })).result.context;
  await send('browsingContext.navigate', { context: ctx, url: origin + '/page' });
  await send('browsingContext.navigate', { context: ctx2, url: origin + '/page' });
  await sleep(400);

  // 1 geolocation coordinates delivered, spec shape
  try {
    const set = await send('emulation.setGeolocationOverride', {
      coordinates: { latitude: -7.4, longitude: 109.2 }, contexts: [ctx],
    });
    const got = await geoCall(ctx);
    const perm = await ev(ctx, `navigator.permissions.query({name:'geolocation'}).then(s => s.state)`);
    record('1 geolocation coordinates + shape + accuracy default',
      set.type === 'success' &&
      got === 'ok|false|-7.4|109.2|1||true|true|true|number' && perm === 'granted',
      JSON.stringify({ set, got, perm }));
  } catch (e) { record('1 geolocation coordinates + shape + accuracy default', false, e.message); }

  // 2 error override, denied interplay, no-override honest, reset, shapes
  try {
    await send('emulation.setGeolocationOverride', { error: { type: 'positionUnavailable' }, contexts: [ctx] });
    const errOverride = await geoCall(ctx);
    await send('emulation.setGeolocationOverride', { coordinates: { latitude: 1, longitude: 2, accuracy: 5, altitude: 10 }, contexts: [ctx] });
    await send('permissions.setPermission', { descriptor: { name: 'geolocation' }, state: 'denied', origin });
    const denied = await geoCall(ctx);
    await send('permissions.setPermission', { descriptor: { name: 'geolocation' }, state: 'prompt', origin });
    const afterPrompt = await geoCall(ctx);
    await send('emulation.setGeolocationOverride', { coordinates: null, contexts: [ctx] });
    const noOverride = await geoCall(ctx);
    const permAfter = await ev(ctx, `navigator.permissions.query({name:'geolocation'}).then(s => s.state)`);
    const both = await send('emulation.setGeolocationOverride', { coordinates: { latitude: 0, longitude: 0 }, error: { type: 'positionUnavailable' }, contexts: [ctx] });
    const badRange = await send('emulation.setGeolocationOverride', { coordinates: { latitude: 91, longitude: 0 }, contexts: [ctx] });
    const badError = await send('emulation.setGeolocationOverride', { error: { type: 'timeout' }, contexts: [ctx] });
    record('2 geo error/denied/no-provider/reset + invalid shapes',
      errOverride === 'err|false|2|true|1' && denied === 'err|false|1|true|1' &&
      afterPrompt.startsWith('ok|false|1|2|5|10|') &&
      noOverride === 'err|false|2|true|1' && permAfter === 'prompt' &&
      both.error === 'invalid argument' && badRange.error === 'invalid argument' &&
      badError.error === 'invalid argument',
      JSON.stringify({ errOverride, denied, afterPrompt, noOverride, permAfter, both, badRange, badError }));
  } catch (e) { record('2 geo error/denied/no-provider/reset + invalid shapes', false, e.message); }

  // 3 geo isolation + watch/clearWatch
  try {
    await send('emulation.setGeolocationOverride', { coordinates: { latitude: 3, longitude: 4 }, contexts: [ctx] });
    const other = await geoCall(ctx2);
    const watch = await ev(ctx, `new Promise(res => {
      const id = navigator.geolocation.watchPosition(
        p => { navigator.geolocation.clearWatch(id); res(['watch', typeof id, p.coords.latitude].join('|')); },
        e => res('err:' + e.code));
      setTimeout(() => res('TIMEOUT'), 4000);
    })`);
    await send('emulation.setGeolocationOverride', { coordinates: null, contexts: [ctx] });
    record('3 geo per-tab isolation + watch/clearWatch',
      other === 'err|false|2|true|1' && watch === 'watch|number|3',
      JSON.stringify({ other, watch }));
  } catch (e) { record('3 geo per-tab isolation + watch/clearWatch', false, e.message); }

  // 4 media features flip matchMedia + computed, isolation, reset
  try {
    const probe = `[
      matchMedia('(prefers-color-scheme: dark)').matches,
      matchMedia('(prefers-reduced-motion: reduce)').matches,
      getComputedStyle(document.body).color,
      getComputedStyle(document.body).backgroundColor,
    ].join('|')`;
    const before = await ev(ctx, probe);
    await send('emulation.setMediaFeaturesOverride', {
      features: { 'prefers-color-scheme': 'dark', 'prefers-reduced-motion': 'reduce' },
      contexts: [ctx],
    });
    const during = await ev(ctx, probe);
    // matchMedia isolation is per-tab; computed style is
    // backed by the single active-document snapshot
    // (pre-existing architecture), so cross-tab computed
    // isolation is a recorded remainder, not asserted here.
    const other = await ev(ctx2, `[
      matchMedia('(prefers-color-scheme: dark)').matches,
      matchMedia('(prefers-reduced-motion: reduce)').matches,
    ].join('|')`);
    await send('emulation.setMediaFeaturesOverride', { features: null, contexts: [ctx] });
    const after = await ev(ctx, probe);
    record('4 media matchMedia + computed flip, isolation, reset',
      before.startsWith('false|false|#0a141e') &&
      during === 'true|true|#c8d2dc|#010203' &&
      other === 'false|false' && after === before,
      JSON.stringify({ before, during, other, after }));
  } catch (e) { record('4 media matchMedia + computed flip, isolation, reset', false, e.message); }

  // 5 media unsupported all-or-nothing + invalid name/value
  try {
    const unsupported = await send('emulation.setMediaFeaturesOverride', {
      features: { 'prefers-color-scheme': 'dark', 'forced-colors': 'active' },
      contexts: [ctx],
    });
    const notApplied = await ev(ctx, `matchMedia('(prefers-color-scheme: dark)').matches`);
    const badName = await send('emulation.setMediaFeaturesOverride', { features: { 'nope-feature': 'x' }, contexts: [ctx] });
    const badValue = await send('emulation.setMediaFeaturesOverride', { features: { 'prefers-color-scheme': 'sepia' }, contexts: [ctx] });
    const nullFeature = await send('emulation.setMediaFeaturesOverride', {
      features: { 'prefers-color-scheme': 'dark', 'forced-colors': null }, contexts: [ctx],
    });
    const applied = await ev(ctx, `matchMedia('(prefers-color-scheme: dark)').matches`);
    await send('emulation.setMediaFeaturesOverride', { features: null, contexts: [ctx] });
    record('5 media unsupported all-or-nothing + invalid',
      unsupported.error === 'unsupported operation' && notApplied === false &&
      badName.error === 'invalid argument' && badValue.error === 'invalid argument' &&
      nullFeature.type === 'success' && applied === true,
      JSON.stringify({ unsupported, notApplied, badName, badValue, nullFeature, applied }));
  } catch (e) { record('5 media unsupported all-or-nothing + invalid', false, e.message); }

  // 6 network offline per tab
  try {
    await send('emulation.setNetworkConditions', { networkConditions: { type: 'offline' }, contexts: [ctx] });
    const onLine = await ev(ctx, 'navigator.onLine');
    const fetchRes = await ev(ctx, `fetch('/page').then(() => 'ok').catch(e => 'err:' + e.name)`);
    const otherOnLine = await ev(ctx2, 'navigator.onLine');
    const otherFetch = await ev(ctx2, `fetch('/page').then(r => 'ok:' + r.status).catch(e => 'err')`);
    await send('emulation.setNetworkConditions', { networkConditions: null, contexts: [ctx] });
    const restored = await ev(ctx, 'navigator.onLine');
    const badShape = await send('emulation.setNetworkConditions', { networkConditions: { type: 'slow-3g' }, contexts: [ctx] });
    record('6 network offline per-tab + fetch fails + reset',
      onLine === false && String(fetchRes).startsWith('err') &&
      otherOnLine === true && otherFetch === 'ok:200' &&
      restored === true && badShape.error === 'invalid argument',
      JSON.stringify({ onLine, fetchRes, otherOnLine, otherFetch, restored, badShape }));
  } catch (e) { record('6 network offline per-tab + fetch fails + reset', false, e.message); }

  // 7 WS disconnect on offline + scripting isolation
  try {
    const armed = await ev(ctx, `new Promise(res => {
      window.__wsEvents = [];
      const sock = new WebSocket('${wsOrigin}/echo');
      window.__sock = sock;
      sock.onopen = () => res('open:' + sock.readyState);
      sock.onerror = () => window.__wsEvents.push('error');
      sock.onclose = e => window.__wsEvents.push('close:' + e.code + ':' + e.wasClean);
      setTimeout(() => res('TIMEOUT'), 5000);
    })`);
    await send('emulation.setNetworkConditions', { networkConditions: { type: 'offline' }, contexts: [ctx] });
    await sleep(600);
    const wsAfter = await ev(ctx, `window.__wsEvents.join(',') + '|' + window.__sock.readyState`);
    await send('emulation.setNetworkConditions', { networkConditions: null, contexts: [ctx] });

    const noScope = await send('emulation.setScriptingEnabled', { enabled: false });
    const badTrue = await send('emulation.setScriptingEnabled', { enabled: true, contexts: [ctx] });
    await send('emulation.setScriptingEnabled', { enabled: false, contexts: [ctx] });
    await send('browsingContext.navigate', { context: ctx, url: origin + '/script' });
    await send('browsingContext.navigate', { context: ctx2, url: origin + '/script' });
    await sleep(500);
    const ranDisabled = await ev(ctx, 'typeof window.__ran');
    const ranOther = await ev(ctx2, 'window.__ran');
    const evaluateWorks = await ev(ctx, '1 + 1');
    await send('emulation.setScriptingEnabled', { enabled: null, contexts: [ctx] });
    await send('browsingContext.navigate', { context: ctx, url: origin + '/script' });
    await sleep(500);
    const ranAfterReset = await ev(ctx, 'window.__ran');
    record('7 WS disconnect 1006 + scripting isolation',
      armed === 'open:1' && wsAfter === 'error,close:1006:false|3' &&
      noScope.error === 'invalid argument' && badTrue.error === 'invalid argument' &&
      ranDisabled === 'undefined' && ranOther === 1 && evaluateWorks === 2 &&
      ranAfterReset === 1,
      JSON.stringify({ armed, wsAfter, noScope, badTrue, ranDisabled, ranOther, evaluateWorks, ranAfterReset }));
  } catch (e) { record('7 WS disconnect 1006 + scripting isolation', false, e.message); }

  // 8 old surface + session cleanup of new overrides
  try {
    await send('browsingContext.navigate', { context: ctx, url: origin + '/page' });
    await sleep(400);
    await send('emulation.setGeolocationOverride', { coordinates: { latitude: 9, longitude: 9 }, contexts: [ctx] });
    await send('emulation.setMediaFeaturesOverride', { features: { 'prefers-color-scheme': 'dark' }, contexts: [ctx] });
    const during = await geoCall(ctx);
    await send('session.end', {});
    await send('session.new', { capabilities: {} });
    const afterGeo = await geoCall(ctx);
    const afterMedia = await ev(ctx, `matchMedia('(prefers-color-scheme: dark)').matches`);
    const vp = await send('browsingContext.setViewport', { context: ctx, viewport: { width: 900, height: 600 } });
    record('8 old surface intact + session cleanup',
      during.startsWith('ok|false|9|9|') &&
      afterGeo === 'err|false|2|true|1' && afterMedia === false &&
      vp.type === 'success',
      JSON.stringify({ during, afterGeo, afterMedia, vp }));
  } catch (e) { record('8 old surface intact + session cleanup', false, e.message); }

  ws.close();
} finally {
  server.kill();
  wss.close();
  fixture.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m250] ${passed}/8 passed`);
process.exit(passed === 8 ? 0 : 1);
