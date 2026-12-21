// Gate 1 (M89, diagnostic): TodoMVC non-mount diagnosis — React 19.2.5.
// Puppeteer over BiDi. The same H1–H5 tests as
// `diag-todomvc-cdp.mjs`, driven over BiDi.
//
// Runs H1–H5 in order and prints ONE JSON verdict line per
// hypothesis ({ hypothesis, verdict: "proven"|"eliminated"|
// "inconclusive"|"not-run", evidence }). Exit 0 when the run
// completes — the verdict is data, not a gate failure.
//
// Listeners (pageerror + console) are attached BEFORE any goto.
// H1 goes to the live example (todomvc.com is an allowed probe
// target, M71 precedent); H2/H3/H5 use a local 127.0.0.1 fixture
// server; H4 (only if H1–H3 are eliminated) serves the real
// app.bundle.js — fetched ONCE from the live site — from the
// fixture server.
//
// Usage: node diag-todomvc-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const LIVE_URL = 'https://todomvc.com/examples/react/dist';
const POLL_MS = 2000;
const POLL_ROUNDS = 30; // 60 s

const h2Html =
  '<!doctype html><html><head><title>H2 timer throw</title></head>' +
  '<body><div id="t">ok</div><script>' +
  "setTimeout(function () { document.getElementById('t').textContent = 'fired'; throw new Error('timer-boom'); }, 0);" +
  '</script></body></html>';

const h3Html =
  '<!doctype html><html><head><title>H3 external defer</title>' +
  '<script defer src="/marker.js"></script></head>' +
  '<body><div id="t"></div>' +
  "<script>document.getElementById('t').textContent += 'inline,';</script>" +
  '</body></html>';

const h5Html =
  '<!doctype html><html><head><title>H5 history surface</title></head>' +
  '<body><div id="t"></div><script>' +
  'var out = [];\n' +
  'try {\n' +
  "  out.push('href=' + window.location.href);\n" +
  "  window.addEventListener('popstate', function (e) { window.__pop = e.state; });\n" +
  "  history.pushState({ n: 1 }, '', '#/all');\n" +
  "  out.push('pushed');\n" +
  "  history.replaceState({ n: 2 }, '', '#/active');\n" +
  "  out.push('replaced');\n" +
  "  document.getElementById('t').textContent = out.join('|');\n" +
  '} catch (e) {\n' +
  "  document.getElementById('t').textContent = 'THREW:' + e.name + ':' + e.message;\n" +
  '}\n' +
  '</script></body></html>';

const h4Html =
  '<!doctype html><html><head><title>H4 local bundle</title>' +
  '<script defer src="/app.bundle.js"></script></head>' +
  '<body><section class="todoapp" id="root"></section>' +
  '<footer class="info"><p>local bundle fixture</p></footer>' +
  '</body></html>';

let bundleBytes = null; // fetched once, only if H4 runs
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/h2') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h2Html);
    return;
  }
  if (url.pathname === '/h3') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h3Html);
    return;
  }
  if (url.pathname === '/marker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("document.getElementById('t').textContent += 'defer';");
    return;
  }
  if (url.pathname === '/h5') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h5Html);
    return;
  }
  if (url.pathname === '/h4') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h4Html);
    return;
  }
  if (url.pathname === '/app.bundle.js' && bundleBytes) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(bundleBytes);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}`;

const verdicts = [];
const verdict = (hypothesis, v, evidence) => {
  const line = { hypothesis, verdict: v, evidence };
  verdicts.push(line);
  console.log(JSON.stringify(line));
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk
        .toString()
        .match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    // Driver-visible errors, collected from BEFORE any goto.
    const pageErrors = [];
    const consoleErrors = [];
    page.on('pageerror', (e) => {
      if (pageErrors.length < 5) pageErrors.push(String(e?.message ?? e));
    });
    page.on('console', (m) => {
      if (m.type() === 'error' && consoleErrors.length < 5) {
        consoleErrors.push(m.text());
      }
    });

    // --- H1: live example, properly waited for ---------------------
    const h1 = { gotoMs: null, completeMs: null, firstNonEmptyMs: null, polls: [] };
    let h1Mounted = false;
    let h1Error = null;
    try {
      const t0 = Date.now();
      // Puppeteer's goto waits for `document.readyState ===
      // "complete"` (M80); Veyra's DCL precedes scripts, so the
      // readyState wait — not domcontentloaded — is the point.
      await page.goto(LIVE_URL, { timeout: 60_000 });
      h1.gotoMs = Date.now() - t0;
      h1.completeMs = Date.now() - t0;
      for (let i = 0; i < POLL_ROUNDS; i++) {
        const state = await page.evaluate(() => {
          const root = document.querySelector('.todoapp');
          const h1s = document.getElementsByTagName('h1').length;
          return [root ? root.children.length : -1, h1s, document.title];
        });
        h1.polls.push({ atMs: Date.now() - t0, children: state[0], h1: state[1] });
        if (state[0] > 0 && state[1] > 0) {
          h1Mounted = true;
          if (h1.firstNonEmptyMs === null) h1.firstNonEmptyMs = Date.now() - t0;
          break;
        }
        await sleep(POLL_MS);
      }
    } catch (e) {
      h1Error = String(e?.message ?? e);
    }
    const h1Evidence = {
      ...h1,
      mounted: h1Mounted,
      pageErrors: pageErrors.slice(),
      consoleErrors: consoleErrors.slice(),
      error: h1Error,
    };
    if (h1Error) {
      verdict('H1', 'inconclusive', h1Evidence);
    } else if (h1Mounted) {
      verdict('H1', 'proven', h1Evidence);
    } else {
      verdict('H1', 'eliminated', h1Evidence);
    }

    // Snapshot the live-run errors for H2-live, then reset.
    const liveErrors = {
      pageErrors: pageErrors.slice(),
      consoleErrors: consoleErrors.slice(),
    };
    pageErrors.length = 0;
    consoleErrors.length = 0;

    // --- H2: local timer throw — does a pageerror arrive? ---------
    // The timer writes 'fired' BEFORE throwing, so the verdict
    // can distinguish "fired and threw silently" (surfacing gap)
    // from "never fired" (timer-pump gap — a different finding).
    let h2Arrived = null;
    let h2Marker = null;
    let h2Retries = 0;
    try {
      try {
        await page.goto(`${fixtureUrl}/h2`, { timeout: 30_000 });
      } catch (e) {
        // One retry: the first CDP run hit a transient SendRequest
        // I/O error on a local navigate (recorded in the eval).
        h2Retries = 1;
        await page.goto(`${fixtureUrl}/h2`, { timeout: 30_000 });
      }
      await sleep(10_000);
      h2Marker = await page.evaluate(
        () => document.getElementById('t').textContent,
      );
      h2Arrived = {
        pageErrors: pageErrors.slice(),
        consoleErrors: consoleErrors.slice(),
      };
    } catch (e) {
      h2Arrived = { error: String(e?.message ?? e) };
    }
    // The surfacing gap is PROVEN when the timer fired and threw
    // but no driver-visible error arrived (the engine records it
    // — see the engine-level H2 test in tests/todomvc.rs).
    if (h2Arrived?.error) {
      verdict('H2', 'inconclusive', { local: h2Arrived, live: liveErrors, marker: h2Marker, retries: h2Retries });
    } else if (h2Marker !== 'fired') {
      verdict('H2', 'inconclusive', {
        local: h2Arrived,
        live: liveErrors,
        marker: h2Marker,
        note: 'timer callback never fired in 10s — timer-pump gap, not a surfacing gap',
        retries: h2Retries,
      });
    } else if (h2Arrived.pageErrors.length === 0 && h2Arrived.consoleErrors.length === 0) {
      verdict('H2', 'proven', { local: h2Arrived, live: liveErrors, marker: h2Marker, retries: h2Retries });
    } else {
      verdict('H2', 'eliminated', { local: h2Arrived, live: liveErrors, marker: h2Marker, retries: h2Retries });
    }

    // --- H3: local external defer marker + order -------------------
    let h3Text = null;
    let h3Error = null;
    let h3Retries = 0;
    try {
      try {
        await page.goto(`${fixtureUrl}/h3`, { timeout: 30_000 });
      } catch (e) {
        // One retry: the first runs hit a transient SendRequest
        // I/O error on this step on BOTH drivers (see eval §5).
        h3Retries = 1;
        await page.goto(`${fixtureUrl}/h3`, { timeout: 30_000 });
      }
      for (let i = 0; i < 30; i++) {
        h3Text = await page.evaluate(
          () => document.getElementById('t').textContent,
        );
        if (h3Text === 'inline,defer') break;
        await sleep(1000);
      }
    } catch (e) {
      h3Error = String(e?.message ?? e);
    }
    if (h3Error) {
      verdict('H3', 'inconclusive', { text: h3Text, error: h3Error, retries: h3Retries });
    } else if (h3Text === 'inline,defer') {
      verdict('H3', 'eliminated', { text: h3Text, retries: h3Retries });
    } else {
      verdict('H3', 'proven', { text: h3Text, retries: h3Retries });
    }

    // --- H5: history surface HashRouter needs at mount -------------
    let h5Text = null;
    let h5Error = null;
    try {
      await page.goto(`${fixtureUrl}/h5`, { timeout: 30_000 });
      for (let i = 0; i < 10; i++) {
        h5Text = await page.evaluate(
          () => document.getElementById('t').textContent,
        );
        if (h5Text) break;
        await sleep(500);
      }
    } catch (e) {
      h5Error = String(e?.message ?? e);
    }
    if (h5Error || !h5Text) {
      verdict('H5', 'inconclusive', { text: h5Text, error: h5Error });
    } else if (h5Text.startsWith('THREW:')) {
      verdict('H5', 'proven', { text: h5Text });
    } else {
      verdict('H5', 'eliminated', { text: h5Text });
    }

    // --- H4: only if H1 and H3 are eliminated as causes ------------
    // (H2's verdict is about error surfacing, not causation: a
    // proven H2 explains the silence, never the non-mount, so it
    // cannot gate H4. The plan's "H1–H3 eliminated" is read as
    // H1 + H3 eliminated, H2 settled either way — see eval §5.)
    const v = Object.fromEntries(verdicts.map((l) => [l.hypothesis, l.verdict]));
    if (v.H1 === 'eliminated' && v.H3 === 'eliminated') {
      try {
        const res = await fetch(`${LIVE_URL}/app.bundle.js`);
        if (!res.ok) throw new Error(`bundle fetch HTTP ${res.status}`);
        bundleBytes = Buffer.from(await res.arrayBuffer());
        pageErrors.length = 0;
        consoleErrors.length = 0;
        await page.goto(`${fixtureUrl}/h4`, { timeout: 30_000 });
        let mounted = false;
        let lastChildren = -1;
        for (let i = 0; i < POLL_ROUNDS; i++) {
          const state = await page.evaluate(() => {
            const root = document.querySelector('.todoapp');
            return [root ? root.children.length : -1, document.getElementsByTagName('h1').length];
          });
          lastChildren = state[0];
          if (state[0] > 0 && state[1] > 0) {
            mounted = true;
            break;
          }
          await sleep(POLL_MS);
        }
        const ev = {
          bundleBytes: bundleBytes.length,
          mounted,
          lastChildren,
          pageErrors: pageErrors.slice(),
          consoleErrors: consoleErrors.slice(),
        };
        if (mounted) verdict('H4', 'eliminated', ev);
        else if (ev.pageErrors.length > 0) verdict('H4', 'proven', ev);
        else verdict('H4', 'inconclusive', ev);
      } catch (e) {
        verdict('H4', 'inconclusive', { error: String(e?.message ?? e) });
      }
    } else {
      verdict('H4', 'not-run', {
        reason: 'runs only if H1 and H3 are eliminated as causes',
        verdicts: v,
      });
    }

    console.error('[diag-todomvc-bidi] DONE');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[diag-todomvc-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
