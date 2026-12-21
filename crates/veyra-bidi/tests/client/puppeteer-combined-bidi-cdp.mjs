// M122 Gate 1 — combined CDP+BiDi server: one process, one
// engine, two listeners. The M111 §2.3 cross-driver gate, at
// last: one `veyra both` process is driven from BOTH protocols
// and each side sees the other's tabs.
//
// Puppeteer BiDi + Playwright CDP + raw-WS clients (BiDi for
// getTree/evaluate/subscribe, CDP for Page.enable) against one
// `veyra both` process (ephemeral ports, URLs read from the
// printed output, never assumed).
//
// Run A (visibility + events + BiDi close):
//   (single-blank-list)  /json/list shows exactly ONE page
//                        target (about:blank) at startup.
//   (single-blank-tree)  browsingContext.getTree shows exactly
//                        ONE context (about:blank) at startup.
//   (version-ws-is-cdp)  /json/version webSocketDebuggerUrl is
//                        the CDP browser URL — the actor MUST
//                        carry the CDP URL, not the BiDi root.
//   (bidi-tab-in-list)   a tab created over BiDi appears in
//                        /json/list with the SAME tab id as its
//                        BiDi context id.
//   (cdp-attaches-bidi-tab) Playwright over CDP attaches to
//                        that tab: it appears among the default
//                        context's pages.
//   (cdp-reads-bidi-title) raw CDP Runtime.evaluate on the same
//                        tab reads the title the BiDi side set.
//                        NOTE: Playwright's own page.evaluate
//                        on a PRE-EXISTING tab (created before
//                        it connected) hangs — proven against a
//                        plain `veyra devtools` server too, so
//                        it is a PRE-EXISTING CDP gap
//                        (Playwright's frame/execution-context
//                        tracking never completes for a tab
//                        whose frame events it missed), NOT a
//                        combined-mode failure. The read goes
//                        over the CDP protocol (raw Runtime.
//                        evaluate, which works on pre-existing
//                        tabs — cf. the devtools integration
//                        tests) instead of through Playwright's
//                        frame tracker.
//   (event-bidi-to-cdp)  a navigation started over BiDi emits
//                        Page.loadEventFired (or
//                        Page.frameNavigated) to a raw CDP page
//                        session on the same tab.
//   (cdp-tab-in-tree)    a tab created over CDP appears in
//                        getTree.
//   (bidi-reads-cdp-title) raw BiDi script.evaluate on that
//                        context reads the title the CDP side set.
//   (bidi-close-stops-process) browser.close over BiDi stops
//                        the whole process: exit + both ports
//                        refuse connections.
// Run B (CDP close, fresh process):
//   (fresh-single-blank) one page target + one context at startup.
//   (cdp-close-stops-process) Browser.close over CDP stops the
//                        whole process: exit + both ports refuse.
//
// All assertions run even if an earlier one fails; the script
// exits 1 if any failed (summary JSON on stdout, per-assertion
// lines on stderr). The server is spawned here (debug
// `veyra both --cdp-port 0 --bidi-port 0`) and killed in
// `finally`. Usage: node puppeteer-combined-bidi-cdp.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import net from 'node:net';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Combined Fixture</title></head>' +
  '<body style="margin:0"><div id="t">COMBINED-FIXTURE</div></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixturePort = fixture.address().port;
const urlOne = `http://127.0.0.1:${fixturePort}/one`;
const urlTwo = `http://127.0.0.1:${fixturePort}/two`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[puppeteer-combined-bidi-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

async function portRefused(port) {
  return new Promise((resolve) => {
    const s = net.connect(port, '127.0.0.1');
    const timer = setTimeout(() => { s.destroy(); resolve(false); }, 2000);
    s.on('connect', () => { clearTimeout(timer); s.destroy(); resolve(false); });
    s.on('error', () => { clearTimeout(timer); resolve(true); });
  });
}

async function waitForExit(child, timeoutMs = 10_000) {
  if (child.exitCode !== null) return true;
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), timeoutMs);
    child.once('exit', () => { clearTimeout(timer); resolve(true); });
  });
}

async function bothPortsRefused(cdpPort, bidiPort) {
  return (await portRefused(cdpPort)) && (await portRefused(bidiPort));
}

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). Resolves with the
// child + the two ws URLs + the two ports.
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

async function jsonGet(port, path) {
  const res = await fetch(`http://127.0.0.1:${port}${path}`);
  return res.json();
}

// Minimal raw-WS client shared by both protocols: `call` sends
// one request and awaits its reply; every event (a message
// with no `id`, BiDi `type: 'event'` / CDP no-`id`) accumulates
// in `events`, and `waitForEvent` polls that array — events may
// arrive before the wait starts (the M107 drain lesson).
function rawClient(wsUrl, label) {
  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.onmessage = (msg) => {
    let value;
    try { value = JSON.parse(msg.data); } catch { return; }
    if (value.type === 'event' || value.id === undefined) {
      if (value.id === undefined && value.type !== 'event' && value.method === undefined) return;
      events.push(value);
      return;
    }
    const entry = pending.get(value.id);
    if (entry) { pending.delete(value.id); entry(value); }
  };
  const open = new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error(`${label} WebSocket connect failed`));
    setTimeout(() => reject(new Error(`${label} WebSocket open timeout 10s`)), 10_000);
  });
  const call = (method, params = {}) => {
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
  return { ws, open, call, events, waitForEvent };
}

const bidiOk = (reply, method) => {
  if (reply.type !== 'success') throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
  return reply.result;
};

let code = 0;
try {
  // ---------------- Run A ----------------
  const a = await startBoth();
  let bidi = null;
  let cdpBrowser = null;
  try {
    // (single-blank-list) exactly ONE page target at startup.
    const list0 = await jsonGet(a.cdpPort, '/json/list');
    const pages0 = (Array.isArray(list0) ? list0 : []).filter((e) => e.type === 'page');
    check('(single-blank-list) one page target at startup',
      pages0.length === 1 && pages0[0].url === 'about:blank',
      `pages: ${JSON.stringify(pages0.map((p) => p.url))}`);

    // (version-ws-is-cdp) /json/version carries the CDP URL.
    const version = await jsonGet(a.cdpPort, '/json/version');
    check('(version-ws-is-cdp) /json/version webSocketDebuggerUrl is the CDP URL',
      version.webSocketDebuggerUrl === a.cdpWs,
      `version ws: ${JSON.stringify(version.webSocketDebuggerUrl)} vs ${a.cdpWs}`);

    // Raw BiDi client for getTree / evaluate / subscribe.
    bidi = rawClient(a.bidiWs, 'BiDi');
    await bidi.open;
    bidiOk(await bidi.call('session.new', { capabilities: {} }), 'session.new');
    bidiOk(await bidi.call('session.subscribe', { events: ['browsingContext'] }), 'session.subscribe');
    const tree0 = bidiOk(await bidi.call('browsingContext.getTree', {}), 'getTree');
    const ctx0 = tree0.contexts ?? [];
    check('(single-blank-tree) one context at startup',
      ctx0.length === 1 && ctx0[0].url === 'about:blank',
      `contexts: ${JSON.stringify(ctx0.map((c) => c.url))}`);

    // BiDi side creates a tab, navigates, sets a title.
    const browser = await puppeteer.connect({ browserWSEndpoint: a.bidiWs, protocol: 'webDriverBiDi' });
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(urlOne, { timeout: 30_000 });
    await page.evaluate(() => { document.title = 'bidi-title'; });

    // (bidi-tab-in-list) same tab id in both protocols.
    const tree1 = bidiOk(await bidi.call('browsingContext.getTree', {}), 'getTree');
    const bidiCtx = (tree1.contexts ?? []).find((c) => c.url === urlOne);
    const list1 = await jsonGet(a.cdpPort, '/json/list');
    const listEntry = (Array.isArray(list1) ? list1 : []).find((e) => e.type === 'page' && e.url === urlOne);
    check('(bidi-tab-in-list) BiDi tab appears in /json/list with the same tab id',
      !!bidiCtx && !!listEntry && bidiCtx.context === listEntry.id,
      `bidi context: ${bidiCtx?.context}, list id: ${listEntry?.id}`);
    const pageWsUrl = listEntry?.webSocketDebuggerUrl;

    // (cdp-attaches-bidi-tab) Playwright over CDP lists the
    // BiDi tab among the default context's pages.
    cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${a.cdpPort}`, { timeout: 10_000 });
    const cdpContext = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
    const cdpPages = cdpContext.pages();
    const cdpPage = cdpPages.find((p) => p.url() === urlOne);
    check('(cdp-attaches-bidi-tab) Playwright over CDP attaches to the BiDi tab',
      !!cdpPage, `pages: ${JSON.stringify(cdpPages.map((p) => p.url()))}`);

    // (cdp-reads-bidi-title) + (event-bidi-to-cdp) share one
    // raw CDP page session on the same tab: Runtime.evaluate
    // reads the title, then Page.enable + a BiDi navigation
    // must produce a load event on this session.
    let titleViaCdp = null;
    let cdpEvent = null;
    if (pageWsUrl) {
      const cdpRaw = rawClient(pageWsUrl, 'CDP-page');
      await cdpRaw.open;
      const evalReply = await cdpRaw.call('Runtime.evaluate', {
        expression: 'document.title',
        returnByValue: true,
      });
      titleViaCdp = evalReply.result?.result?.value;
      const enable = await cdpRaw.call('Page.enable', {});
      if (!enable.error) {
        await page.goto(urlTwo, { timeout: 30_000 });
        cdpEvent = await cdpRaw.waitForEvent(
          (e) => e.method === 'Page.loadEventFired' || e.method === 'Page.frameNavigated',
          10_000,
        );
      }
      cdpRaw.ws.close();
    }
    check('(cdp-reads-bidi-title) raw CDP Runtime.evaluate reads the BiDi-set title',
      titleViaCdp === 'bidi-title', `title via CDP: ${JSON.stringify(titleViaCdp)}`);
    check('(event-bidi-to-cdp) BiDi navigation emits a load event to a CDP session',
      !!cdpEvent, `event: ${cdpEvent ? cdpEvent.method : 'none'}`);

    // CDP side creates a tab, navigates, sets a title.
    const cdpPage2 = await cdpContext.newPage();
    await cdpPage2.goto(urlOne, { timeout: 30_000 });
    await cdpPage2.evaluate(() => { document.title = 'cdp-title'; });

    // (cdp-tab-in-tree) + (bidi-reads-cdp-title): the CDP
    // tab is the only /one context now (the BiDi tab moved
    // to /two above), and its title reads back over BiDi.
    const tree2 = bidiOk(await bidi.call('browsingContext.getTree', {}), 'getTree');
    const cdpCtx = (tree2.contexts ?? []).find((c) => c.url === urlOne);
    let titleViaBidi = null;
    if (cdpCtx) {
      const r = bidiOk(
        await bidi.call('script.evaluate', {
          expression: 'document.title',
          target: { context: cdpCtx.context },
          awaitPromise: true,
        }),
        'script.evaluate',
      );
      titleViaBidi = r.result?.type === 'string' ? r.result.value : undefined;
    }
    check('(cdp-tab-in-tree) CDP tab appears in getTree',
      !!cdpCtx, `contexts: ${JSON.stringify((tree2.contexts ?? []).map((c) => c.url))}`);
    check('(bidi-reads-cdp-title) raw BiDi reads the CDP-set title',
      titleViaBidi === 'cdp-title', `title via BiDi: ${JSON.stringify(titleViaBidi)}`);

    // (event-cdp-to-bidi) navigate over CDP; the BiDi
    // subscriber (subscribed before the navigation) must see
    // navigationCommitted for that context.
    const navPromise = cdpPage2.goto(urlTwo, { timeout: 30_000 });
    const bidiEvent = await bidi.waitForEvent(
      (e) => e.method === 'browsingContext.navigationCommitted'
        && e.params?.context === cdpCtx?.context,
      10_000,
    );
    await navPromise;
    check('(event-cdp-to-bidi) CDP navigation emits navigationCommitted to a BiDi subscriber',
      !!bidiEvent, `event: ${bidiEvent ? JSON.stringify(bidiEvent.params) : 'none'}`);

    // (bidi-close-stops-process) browser.close over BiDi.
    try { await Promise.race([browser.close(), sleep(5000)]); } catch { /* the socket dies with the server */ }
    const exited = await waitForExit(a.server, 10_000);
    const refused = exited && (await bothPortsRefused(a.cdpPort, a.bidiPort));
    check('(bidi-close-stops-process) browser.close over BiDi stops the whole process',
      exited && refused, `exited: ${exited}, ports refused: ${refused}`);
    if (!exited) a.server.kill('SIGTERM');
  } finally {
    // No cdpBrowser.close() here: the server is dead (or
    // dying) and a close on the dead connection could hang;
    // the script exits via process.exit below regardless.
    try { if (bidi) bidi.ws.close(); } catch { /* already closed */ }
    if (a.server.exitCode === null) a.server.kill('SIGTERM');
    await waitForExit(a.server, 5000);
  }

  // ---------------- Run B ----------------
  const b = await startBoth();
  try {
    const listB = await jsonGet(b.cdpPort, '/json/list');
    const pagesB = (Array.isArray(listB) ? listB : []).filter((e) => e.type === 'page');
    const bidiB = rawClient(b.bidiWs, 'BiDi');
    await bidiB.open;
    bidiOk(await bidiB.call('session.new', { capabilities: {} }), 'session.new');
    const treeB = bidiOk(await bidiB.call('browsingContext.getTree', {}), 'getTree');
    const ctxB = treeB.contexts ?? [];
    check('(fresh-single-blank) fresh process: one page target + one context at startup',
      pagesB.length === 1 && pagesB[0].url === 'about:blank'
        && ctxB.length === 1 && ctxB[0].url === 'about:blank',
      `pages: ${pagesB.length}, contexts: ${ctxB.length}`);
    bidiB.ws.close();

    // (cdp-close-stops-process) Browser.close over CDP.
    const cdpB = rawClient(b.cdpWs, 'CDP-browser');
    await cdpB.open;
    const closeReply = await cdpB.call('Browser.close', {});
    const closeOk = !closeReply.error;
    cdpB.ws.close();
    const exitedB = await waitForExit(b.server, 10_000);
    const refusedB = exitedB && (await bothPortsRefused(b.cdpPort, b.bidiPort));
    check('(cdp-close-stops-process) Browser.close over CDP stops the whole process',
      closeOk && exitedB && refusedB,
      `close reply ok: ${closeOk}, exited: ${exitedB}, ports refused: ${refusedB}`);
    if (!exitedB) b.server.kill('SIGTERM');
  } finally {
    if (b.server.exitCode === null) b.server.kill('SIGTERM');
    await waitForExit(b.server, 5000);
  }
} catch (error) {
  console.error(`[puppeteer-combined-bidi-cdp] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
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
