// M165 gate — combined-mode pause arbitration (chain item 9).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP (`context.newCDPSession(page)`, M148)
// + raw-WS BiDi connections. Local HTTP fixture in-script
// (M146 pattern): `/plain` (echoes `location.search`),
// `/other` (decoy), `/basic` (Basic 401), `/img.png` (1px PNG),
// `/plain-img` (img + in-page fetch of /img.png, for the
// response phase), `/blank` (reset marker).
//
// Checks (10): (1) request, CDP armed only — BiDi must NOT
// pre-empt the CDP answer (R2); (2) request, BiDi armed only
// (pin); (3) response, BiDi armed only — CDP must NOT
// pre-empt the BiDi answer (R1); (4) auth, CDP armed only
// (M146 §8 verbatim); (5) auth, BiDi armed only (mirror);
// (6) both armed, request — first decision wins, the loser
// gets an honest "already resolved" error, not `{}` (D3);
// (7) within-BiDi race — an unarmed connection must NOT
// pre-empt the armed one (R4); (8) neither armed (fail-open
// pin); (9) both armed, neither matches — the deadlock guard
// (D2); (10) detach mid-pause — fail-open drain + a second
// navigation proving the dead session's matcher was
// unregistered (D4).
//
// Deviations from the plan's literal text (semantics kept):
// (a) CDP `Fetch.enable` patterns are OBJECTS
// `{urlPattern, requestStage: "Request"}` — Veyra rejects
// plain-string patterns ("patterns need a urlPattern"); the
// M146 gate uses the same object form. (b) Check 9's BiDi
// intercept cannot be a URL pattern (Veyra's `addIntercept`
// rejects `urlPatterns`), so it is scoped to a DIFFERENT
// browsing context (a second tab) instead. (c) Check 10's
// second half arms a `responseStarted`-only intercept on the
// fresh connection: with no intercept at all nothing consults
// the registry, so a leaked matcher would be unobservable;
// the response-only intercept forces a request-phase consult
// (a leaked `beforeRequestSent` matcher would hang it).
// (d) Check 6's answers are sequenced CDP-first (the BiDi
// side waits for the CDP answer to land before answering),
// so the winner is deterministic, not a scheduling coin toss.
// (e) Check 3's observable is the <img>'s `naturalWidth`
// (0 when the 418 override applied, 1 on a real 200), NOT
// the in-page fetch's status: a probe
// (`~/workspace/m165-logs/diag-check3.log`) shows a
// fetch()-initiated response NEVER pauses — its
// `responseStarted` arrives with `isBlocked: false` while
// loader subresources pause normally. That is engine
// behaviour (fetch response-phase interception is a known
// open follow-up, "JS fetch() interception both phases"),
// out of M165's scope (§6 forbids touching the hook); the
// img observable reads the overridden response directly and
// still fails on M164 (CDP auto-continues, real 200 stands,
// naturalWidth 1).
//
// Summary JSON on stdout, per-check lines on stderr, exit
// 0/1, all checks run even if an earlier one fails (every
// evaluate total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-combined-pause-arbitration-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const BASIC_AUTH = 'Basic dXNlcjpwYXNz'; // user:pass

const pngA = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const p = url.pathname;
  const noStore = { 'cache-control': 'no-store' };
  if (p === '/blank') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end('<!doctype html><title>Blank</title><body>BLANK</body>');
  } else if (p === '/plain') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end(`<!doctype html><title>Plain</title><body>PLAIN${url.search}</body>`);
  } else if (p === '/other') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end('<!doctype html><title>Other</title><body>OTHER</body>');
  } else if (p === '/basic') {
    if (req.headers.authorization === BASIC_AUTH) {
      res.writeHead(200, { 'content-type': 'text/html', ...noStore });
      res.end('<!doctype html><title>Secret</title><body>SECRET-MARKER</body>');
    } else {
      res.writeHead(401, {
        'content-type': 'text/html',
        'www-authenticate': 'Basic realm="Veyra"',
        ...noStore,
      });
      res.end('<!doctype html><title>Denied</title><body>UNAUTHORIZED-MARKER</body>');
    }
  } else if (p === '/img.png') {
    res.writeHead(200, { 'content-type': 'image/png', ...noStore });
    res.end(pngA);
  } else if (p === '/plain-img') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end(
      '<!doctype html><title>Img</title><body><img src="/img.png">' +
      // The fetch uses a DISTINCT query string: Veyra's cache
      // ignores `no-store` (M62 deviation (e)), so a fetch of
      // the identical URL would be served from the cache entry
      // the <img>'s 200 populated — never pausing, never 418.
      // (As the diag probe showed, the fetch's response does
      // not pause at all — see deviation (e) in the header —
      // so the fetch is only a liveness check here; the
      // asserted observable is the <img>'s naturalWidth.)
      '<script>fetch("/img.png?fetch=1").then((r) => { window.__imgStatus = r.status; })' +
      '.catch((e) => { window.__imgStatus = "ERR:" + e.message; });</script></body>',
    );
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[combined-pause-arbitration] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied.)
async function startBoth() {
  const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  const urls = await new Promise((resolve, reject) => {
    const found = {};
    const timer = setTimeout(
      () => reject(new Error(`server did not print both ws URLs in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      for (const line of chunk.toString().split('\n')) {
        const m = line.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
        if (!m) continue;
        const url = m[1];
        if (url.includes('/devtools/browser/')) found.cdp = url;
        else if (/\/session\//.test(url)) found.bidi = url;
        if (found.cdp && found.bidi) { clearTimeout(timer); resolve(found); }
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });
  const cdpPort = Number(new URL(urls.cdp).port);
  const bidiPort = Number(new URL(urls.bidi).port);
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort, bidiPort };
}

// Minimal raw-WS BiDi client (M64/M122 shape): `send` resolves
// with the reply; every event accumulates in `events`, and
// `waitForEvent` polls that array — events may arrive before
// the wait starts.
function rawBidi(wsUrl, label) {
  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.onmessage = (msg) => {
    let value;
    try { value = JSON.parse(msg.data); } catch { return; }
    if (value.type === 'event') { events.push(value); return; }
    const entry = pending.get(value.id);
    if (entry) { pending.delete(value.id); entry(value); }
  };
  const open = new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error(`${label} WebSocket connect failed`));
    setTimeout(() => reject(new Error(`${label} WebSocket open timeout 10s`)), 10_000);
  });
  const send = (method, params = {}) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`${label} ${method} timed out after 10s`)), 10_000);
      pending.set(id, (reply) => { clearTimeout(timer); resolve(reply); });
      ws.send(JSON.stringify({ id, method, params }));
    });
  };
  const waitForEvent = async (pred, timeoutMs = 10_000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const hit = events.find(pred);
      if (hit) return hit;
      await sleep(50);
    }
    return null;
  };
  const close = () => { try { ws.close(); } catch { /* already closed */ } };
  return { ws, open, send, events, waitForEvent, close };
}

const bidiOk = (reply, method) => {
  if (reply.type !== 'success') throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
  return reply.result;
};

// CDP session to a page via Playwright (M146/M148 shape):
// `send` resolves with the result or rejects with the
// protocol error; `on` registers event handlers; `close`
// detaches the session.
async function connectSession(ctx, page) {
  const session = await ctx.newCDPSession(page);
  return {
    send: (method, params = {}) => session.send(method, params),
    on: (method, fn) => session.on(method, fn),
    close: () => { session.detach().catch(() => {}); },
  };
}

const bodyText = (page) => page.evaluate(() => {
  try { return document.body.textContent; } catch (e) { return `EVAL-ERR:${e.message}`; }
});
const imgStatus = (page) => page.evaluate(() => {
  try { return window.__imgStatus; } catch (e) { return `EVAL-ERR:${e.message}`; }
});

let code = 0;
let server = null;
let bidiBrowser = null;
let cdpBrowser = null;
try {
  const both = await startBoth();
  server = both.server;

  // Puppeteer over BiDi owns the main tab; Playwright over
  // CDP attaches to that same tab.
  bidiBrowser = await puppeteer.connect({ browserWSEndpoint: both.bidiWs, protocol: 'webDriverBiDi' });
  const page = await bidiBrowser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(`${origin}/blank`, { timeout: 15_000 });

  cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${both.cdpPort}`, { timeout: 10_000 });
  const cdpCtx = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const cdpPage = cdpCtx.pages().find((p) => p.url().includes('/blank'));
  if (!cdpPage) throw new Error(`Playwright CDP did not list the BiDi tab; pages: ${JSON.stringify(cdpCtx.pages().map((p) => p.url()))}`);

  // The single Puppeteer interception handler (M60 pattern — a
  // handler registered by `page.on` stays registered, so one
  // handler dispatches on `bidiMode`). Only the request phase:
  // `setRequestInterception(true)` arms `beforeRequestSent`.
  let bidiMode = 'off';
  page.on('request', async (req) => {
    try {
      const url = req.url();
      if (bidiMode === 'override-bidi' && url.includes('/plain') && !url.includes('/plain-img')) {
        await req.continue({ url: `${origin}/plain?via=bidi` });
      } else if (bidiMode !== 'off') {
        await req.continue();
      }
    } catch { /* the pause may already be resolved by the other side */ }
  });
  const setBidiMode = async (mode) => {
    bidiMode = mode;
    if (mode === 'off') await page.setRequestInterception(false);
    else await page.setRequestInterception(true);
  };
  const resetPage = async () => {
    // Never throws: a stuck page (an unanswered pause from a
    // failed check) must not kill the remaining checks — the
    // per-check finally blocks already closed the raw/CDP
    // sessions, whose disconnect drains the pause.
    try {
      await setBidiMode('off');
      await page.goto(`${origin}/blank`, { timeout: 15_000 });
    } catch (e) {
      console.error(`[combined-pause-arbitration] resetPage failed (continuing): ${e.message}`);
    }
  };

  // ---------------- Check 1: request, CDP armed only (R2).
  let s = null;
  try {
    s = await connectSession(cdpCtx, cdpPage);
    let paused = 0;
    s.on('Fetch.requestPaused', (params) => {
      paused++;
      s.send('Fetch.continueRequest', {
        requestId: params.requestId,
        url: `${origin}/plain?via=cdp`,
      }).catch(() => {});
    });
    await s.send('Fetch.enable', {
      patterns: [{ urlPattern: `*://127.0.0.1:*/plain*`, requestStage: 'Request' }],
    });
    const resp = await page.goto(`${origin}/plain`, { timeout: 15_000 });
    const text = await bodyText(page);
    check('1 request CDP-armed-only override applies',
      paused === 1 && resp?.status() === 200 && text.includes('via=cdp'),
      `paused=${paused} status=${resp?.status()} body=${JSON.stringify(text)}`);
  } catch (e) {
    check('1 request CDP-armed-only override applies', false, e.message);
  } finally {
    if (s) { await s.send('Fetch.disable').catch(() => {}); s.close(); }
  }
  await resetPage();

  // ---------------- Check 2: request, BiDi armed only (pin).
  try {
    await setBidiMode('override-bidi');
    const resp = await page.goto(`${origin}/plain`, { timeout: 15_000 });
    const text = await bodyText(page);
    check('2 request BiDi-armed-only override applies',
      resp?.status() === 200 && text.includes('via=bidi'),
      `status=${resp?.status()} body=${JSON.stringify(text)}`);
  } catch (e) {
    check('2 request BiDi-armed-only override applies', false, e.message);
  }
  await resetPage();

  // ---------------- Check 3: response, BiDi armed only (R1).
  let r3 = null;
  try {
    const r = rawBidi(both.bidiWs, 'BiDi-raw-3');
    r3 = r;
    await r.open;
    bidiOk(await r.send('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await r.send('session.subscribe', { events: ['network'] }), 'session.subscribe');
    bidiOk(await r.send('network.addIntercept', { phases: ['responseStarted'] }), 'addIntercept');
    const answered = new Set();
    let imgAnswered = 0;
    const answerNew = async () => {
      for (const ev of r.events) {
        if (ev.method !== 'network.responseStarted' || ev.params?.isBlocked !== true) continue;
        const reqId = ev.params.request?.request;
        if (!reqId || answered.has(reqId)) continue;
        // The intercept matches EVERY response — the document
        // itself pauses too. Answer all of them: 418 for the
        // /img.png pauses under test, a plain continue for
        // anything else (an unanswered pause hangs the engine
        // thread, and the next navigation with it).
        answered.add(reqId);
        // Match by pathname: the fetch carries ?fetch=1, so
        // an endsWith('/img.png') test would miss it.
        let isImg = false;
        try { isImg = new URL(String(ev.params.request?.url ?? '')).pathname === '/img.png'; }
        catch { isImg = String(ev.params.request?.url ?? '').endsWith('/img.png'); }
        if (isImg) imgAnswered++;
        const reply = await r.send('network.continueResponse',
          isImg ? { request: reqId, statusCode: 418 } : { request: reqId });
        if (reply.type !== 'success') {
          console.error(`[combined-pause-arbitration] continueResponse failed for ${reqId}: ${JSON.stringify(reply)}`);
        }
      }
    };
    const navP = page.goto(`${origin}/plain-img`, { timeout: 15_000 });
    let navDone = false;
    navP.then(() => { navDone = true; }, () => { navDone = true; });
    // Answer every blocked responseStarted as it arrives (the
    // <img> subresource and the in-page fetch pause separately).
    // NEVER evaluate inside this loop: the engine thread is
    // blocked in the hook while a pause is unanswered, so an
    // evaluate would queue behind it. Exit once the nav
    // settled AND the <img>'s pause was answered (the fetch's
    // response never pauses — deviation (e) — so only one
    // /img.png pause exists), or 3s after the nav settled.
    let navDoneSince = null;
    const deadline = Date.now() + 12_000;
    while (Date.now() < deadline) {
      await answerNew();
      if (navDone) {
        if (imgAnswered >= 1) break;
        if (navDoneSince === null) navDoneSince = Date.now();
        else if (Date.now() - navDoneSince > 3000) break;
      }
      await sleep(100);
    }
    await navP;
    // The engine is free now: the <img>'s naturalWidth reads
    // the overridden response — 0 when the 418 applied (the
    // image fails to decode), 1 on a real 200. Poll for the
    // img to settle first (the load event already implies it,
    // but the 418 error path settles asynchronously).
    // `__imgStatus` is recorded only as a diagnostic: the
    // fetch's response never pauses (deviation (e)), so it
    // reads 200 even when the override worked.
    let imgWidth = -1;
    let fetchStatus = undefined;
    for (let i = 0; i < 50 && imgWidth !== 0; i++) {
      await answerNew();
      try {
        imgWidth = await Promise.race([
          page.evaluate(() => {
            try {
              const img = document.querySelector('img');
              return img && img.complete ? img.naturalWidth : -1;
            } catch (e) { return `EVAL-ERR:${e.message}`; }
          }),
          sleep(2000).then(() => -1),
        ]);
        fetchStatus = await Promise.race([
          imgStatus(page),
          sleep(2000).then(() => undefined),
        ]);
      } catch { /* ignore */ }
      if (imgWidth !== 0) await sleep(100);
    }
    check('3 response BiDi-armed-only status 418',
      imgWidth === 0,
      `imgWidth=${JSON.stringify(imgWidth)} __imgStatus=${JSON.stringify(fetchStatus)} answered=${answered.size} imgAnswered=${imgAnswered}`);
  } catch (e) {
    check('3 response BiDi-armed-only status 418', false, e.message);
  } finally {
    if (r3) r3.close();
  }
  await resetPage();

  // ---------------- Check 4: auth, CDP armed only (M146 §8).
  let s4 = null;
  try {
    const s = await connectSession(cdpCtx, cdpPage);
    s4 = s;
    let authCount = 0;
    s.on('Fetch.requestPaused', (params) => {
      s.send('Fetch.continueRequest', { requestId: params.requestId }).catch(() => {});
    });
    s.on('Fetch.authRequired', (params) => {
      authCount++;
      s.send('Fetch.continueWithAuth', {
        requestId: params.requestId,
        authChallengeResponse: { response: 'ProvideCredentials', username: 'user', password: 'pass' },
      }).catch(() => {});
    });
    await s.send('Fetch.enable', {
      handleAuthRequests: true,
      patterns: [{ urlPattern: '*', requestStage: 'Request' }],
    });
    const resp = await page.goto(`${origin}/basic`, { timeout: 15_000 });
    for (let i = 0; i < 50 && authCount === 0; i++) await sleep(100);
    const text = await bodyText(page);
    check('4 auth CDP-armed-only 200 + one authRequired',
      authCount === 1 && resp?.status() === 200 && text.includes('SECRET-MARKER'),
      `authCount=${authCount} status=${resp?.status()} body=${JSON.stringify(text)}`);
  } catch (e) {
    check('4 auth CDP-armed-only 200 + one authRequired', false, e.message);
  } finally {
    if (s4) { await s4.send('Fetch.disable').catch(() => {}); s4.close(); }
  }
  await resetPage();

  // ---------------- Check 5: auth, BiDi armed only (mirror).
  let r5 = null;
  try {
    const r = rawBidi(both.bidiWs, 'BiDi-raw-5');
    r5 = r;
    await r.open;
    bidiOk(await r.send('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await r.send('session.subscribe', { events: ['network'] }), 'session.subscribe');
    bidiOk(await r.send('network.addIntercept', { phases: ['authRequired'] }), 'addIntercept');
    const navP = page.goto(`${origin}/basic`, { timeout: 15_000 });
    const blocked = await r.waitForEvent(
      (e) => e.method === 'network.authRequired' && e.params?.isBlocked === true,
      10_000,
    );
    let authCount = 0;
    if (blocked) {
      authCount = r.events.filter(
        (e) => e.method === 'network.authRequired' && e.params?.isBlocked === true,
      ).length;
      const reply = await r.send('network.continueWithAuth', {
        request: blocked.params.request.request,
        action: 'provideCredentials',
        credentials: { type: 'password', username: 'user', password: 'pass' },
      });
      if (reply.type !== 'success') throw new Error(`continueWithAuth failed: ${JSON.stringify(reply)}`);
    }
    const resp = await navP;
    const text = await bodyText(page);
    check('5 auth BiDi-armed-only 200 + one authRequired',
      !!blocked && authCount === 1 && resp?.status() === 200 && text.includes('SECRET-MARKER'),
      `blocked=${!!blocked} authCount=${authCount} status=${resp?.status()} body=${JSON.stringify(text)}`);
  } catch (e) {
    check('5 auth BiDi-armed-only 200 + one authRequired', false, e.message);
  } finally {
    if (r5) r5.close();
  }
  await resetPage();

  // ---------------- Check 6: both armed, request (D3).
  let s6 = null;
  let r6 = null;
  try {
    const s = await connectSession(cdpCtx, cdpPage);
    s6 = s;
    let cdpAnswered = false;
    let cdpPaused = 0;
    s.on('Fetch.requestPaused', (params) => {
      cdpPaused++;
      s.send('Fetch.continueRequest', {
        requestId: params.requestId,
        url: `${origin}/plain?via=cdp`,
      }).then(() => { cdpAnswered = true; }).catch(() => {});
    });
    await s.send('Fetch.enable', {
      patterns: [{ urlPattern: `*://127.0.0.1:*/plain*`, requestStage: 'Request' }],
    });
    const r = rawBidi(both.bidiWs, 'BiDi-raw-6');
    r6 = r;
    await r.open;
    bidiOk(await r.send('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await r.send('session.subscribe', { events: ['network'] }), 'session.subscribe');
    bidiOk(await r.send('network.addIntercept', { phases: ['beforeRequestSent'] }), 'addIntercept');
    const navP = page.goto(`${origin}/plain`, { timeout: 15_000 });
    let navDone = false;
    navP.then(() => { navDone = true; }, () => { navDone = true; });
    // Answer EVERY blocked request: /plain gets the loser's
    // override (after the CDP answer lands — sequenced
    // CDP-first, so the winner is deterministic); anything
    // else (a favicon fetch) gets a plain continue — an
    // unanswered pause hangs the engine thread for the next
    // navigation.
    const answered = new Set();
    let loserReply = null;
    let blocked = null;
    const deadline = Date.now() + 12_000;
    while (Date.now() < deadline) {
      for (const ev of r.events) {
        if (ev.method !== 'network.beforeRequestSent' || ev.params?.isBlocked !== true) continue;
        const reqId = ev.params.request?.request;
        if (!reqId || answered.has(reqId)) continue;
        const url = String(ev.params.request?.url ?? '');
        if (url.includes('/plain') && !url.includes('/plain-img')) {
          blocked = ev;
          answered.add(reqId);
          const waitDeadline = Date.now() + 5000;
          while (!cdpAnswered && Date.now() < waitDeadline) await sleep(50);
          loserReply = await r.send('network.continueRequest', {
            request: reqId,
            url: `${origin}/plain?via=bidi`,
          });
        } else {
          answered.add(reqId);
          await r.send('network.continueRequest', { request: reqId });
        }
      }
      if (navDone && loserReply) break;
      await sleep(100);
    }
    const resp = await navP;
    const text = await bodyText(page);
    const loserHonest = loserReply?.type === 'error'
      && loserReply?.error === 'invalid argument'
      && String(loserReply?.message ?? '').includes('already resolved');
    check('6 both-armed request one override + honest loser error',
      !!blocked && cdpPaused === 1 && cdpAnswered && loserHonest
        && resp?.status() === 200 && text.includes('via=cdp') && !text.includes('via=bidi'),
      `blocked=${!!blocked} cdpPaused=${cdpPaused} cdpAnswered=${cdpAnswered} loser=${JSON.stringify(loserReply)} body=${JSON.stringify(text)}`);
  } catch (e) {
    check('6 both-armed request one override + honest loser error', false, e.message);
  } finally {
    if (s6) { await s6.send('Fetch.disable').catch(() => {}); s6.close(); }
    if (r6) r6.close();
  }
  await resetPage();

  // ---------------- Check 7: within-BiDi race (R4).
  let r7 = null;
  try {
    const r = rawBidi(both.bidiWs, 'BiDi-raw-7');
    r7 = r;
    await r.open;
    bidiOk(await r.send('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await r.send('session.subscribe', { events: ['network'] }), 'session.subscribe');
    // The raw connection has NO intercept — its auto-continue
    // must not pre-empt the armed Puppeteer session.
    await setBidiMode('override-bidi');
    const resp = await page.goto(`${origin}/plain`, { timeout: 15_000 });
    const text = await bodyText(page);
    const unarmedBlocked = r.events.filter(
      (e) => e.method === 'network.beforeRequestSent' && e.params?.isBlocked === true,
    ).length;
    check('7 within-BiDi race armed override applies',
      resp?.status() === 200 && text.includes('via=bidi') && unarmedBlocked === 0,
      `status=${resp?.status()} body=${JSON.stringify(text)} unarmedBlocked=${unarmedBlocked}`);
  } catch (e) {
    check('7 within-BiDi race armed override applies', false, e.message);
  } finally {
    if (r7) r7.close();
  }
  await resetPage();

  // ---------------- Check 8: neither armed (fail-open pin).
  try {
    const resp = await page.goto(`${origin}/plain`, { timeout: 15_000 });
    const text = await bodyText(page);
    check('8 neither armed loads normally',
      resp?.status() === 200 && text.includes('PLAIN') && !text.includes('via='),
      `status=${resp?.status()} body=${JSON.stringify(text)}`);
  } catch (e) {
    check('8 neither armed loads normally', false, e.message);
  }
  await resetPage();

  // ---------------- Check 9: both armed, neither matches
  // (deadlock guard, D2).
  let s9 = null;
  let r9 = null;
  try {
    const s = await connectSession(cdpCtx, cdpPage);
    s9 = s;
    s.on('Fetch.requestPaused', (params) => {
      s.send('Fetch.continueRequest', { requestId: params.requestId }).catch(() => {});
    });
    await s.send('Fetch.enable', {
      patterns: [{ urlPattern: `*://127.0.0.1:*/other*`, requestStage: 'Request' }],
    });
    const r = rawBidi(both.bidiWs, 'BiDi-raw-9');
    r9 = r;
    await r.open;
    bidiOk(await r.send('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await r.send('session.subscribe', { events: ['network'] }), 'session.subscribe');
    // The BiDi intercept is scoped to a DIFFERENT tab (a URL
    // pattern is not expressible in addIntercept): it must
    // not match the main tab's /plain pause.
    const created = bidiOk(await r.send('browsingContext.create', { type: 'tab' }), 'create tab');
    const ctx2 = created.context;
    bidiOk(
      await r.send('network.addIntercept', { phases: ['beforeRequestSent'], contexts: [ctx2] }),
      'addIntercept',
    );
    const resp = await page.goto(`${origin}/plain`, { timeout: 15_000 });
    const text = await bodyText(page);
    check('9 both-armed-neither-matches no hang',
      resp?.status() === 200 && text.includes('PLAIN'),
      `status=${resp?.status()} body=${JSON.stringify(text)}`);
  } catch (e) {
    check('9 both-armed-neither-matches no hang', false, e.message);
  } finally {
    if (s9) { await s9.send('Fetch.disable').catch(() => {}); s9.close(); }
    if (r9) r9.close();
  }
  await resetPage();

  // ---------------- Check 10: detach mid-pause (backstop pin).
  let r10 = null;
  let r10b = null;
  try {
    const r = rawBidi(both.bidiWs, 'BiDi-raw-10');
    r10 = r;
    await r.open;
    bidiOk(await r.send('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await r.send('session.subscribe', { events: ['network'] }), 'session.subscribe');
    bidiOk(await r.send('network.addIntercept', { phases: ['beforeRequestSent'] }), 'addIntercept');
    const navP = page.goto(`${origin}/plain`, { timeout: 15_000 });
    const blocked = await r.waitForEvent(
      (e) => e.method === 'network.beforeRequestSent' && e.params?.isBlocked === true
        && String(e.params.request?.url ?? '').includes('/plain'),
      10_000,
    );
    // Disconnect WITHOUT answering: the fail-open drain must
    // resolve the navigation.
    r.close();
    const resp = await navP;
    const text = await bodyText(page);
    const firstHalf = !!blocked && resp?.status() === 200 && text.includes('PLAIN');

    // Second half: a fresh connection arms a
    // `responseStarted`-only intercept, forcing a
    // request-phase consult of the registry — a leaked
    // `beforeRequestSent` matcher from the dead session
    // would hang this navigation.
    const r2 = rawBidi(both.bidiWs, 'BiDi-raw-10b');
    r10b = r2;
    await r2.open;
    bidiOk(await r2.send('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await r2.send('session.subscribe', { events: ['network'] }), 'session.subscribe');
    bidiOk(await r2.send('network.addIntercept', { phases: ['responseStarted'] }), 'addIntercept');
    const tree = bidiOk(await r2.send('browsingContext.getTree', {}), 'getTree');
    const mainCtx = (tree.contexts ?? []).find((c) => String(c.url ?? '').includes('/plain'));
    if (!mainCtx) throw new Error(`main tab not in getTree: ${JSON.stringify(tree.contexts ?? [])}`);
    const nav2P = r2.send('browsingContext.navigate', { context: mainCtx.context, url: `${origin}/plain` });
    // Answer the blocked responseStarted as it arrives.
    let respAnswered = false;
    const deadline = Date.now() + 12_000;
    while (Date.now() < deadline) {
      const ev = r2.events.find(
        (e) => e.method === 'network.responseStarted' && e.params?.isBlocked === true
          && !e.params?.__answered,
      );
      if (ev) {
        ev.params.__answered = true;
        const reply = await r2.send('network.continueResponse', { request: ev.params.request.request });
        if (reply.type === 'success') respAnswered = true;
      }
      const nav2 = await Promise.race([
        nav2P.then((v) => ({ done: true, v })),
        sleep(100).then(() => ({ done: false })),
      ]);
      if (nav2.done) break;
    }
    const nav2 = await nav2P;
    const text2 = await bodyText(page);
    check('10 detach mid-pause drains + second nav resolves',
      firstHalf && nav2.type === 'success' && respAnswered && text2.includes('PLAIN'),
      `firstHalf=${firstHalf} nav2=${JSON.stringify(nav2)} respAnswered=${respAnswered} body=${JSON.stringify(text2)}`);
  } catch (e) {
    check('10 detach mid-pause drains + second nav resolves', false, e.message);
  } finally {
    if (r10) r10.close();
    if (r10b) r10b.close();
  }
} catch (error) {
  console.error(`[combined-pause-arbitration] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  const raceClose = (p) => Promise.race([p.catch(() => {}), sleep(5000)]);
  if (cdpBrowser) await raceClose(cdpBrowser.close());
  if (bidiBrowser) await raceClose(bidiBrowser.disconnect());
  if (server && server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
