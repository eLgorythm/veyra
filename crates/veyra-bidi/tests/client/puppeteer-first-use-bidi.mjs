// M116 Gate 1 — BiDi: first-use tax (measure, then decide).
//
// The M107 tax (first isolated-realm call ~280–340 ms) is gone:
// M111 measured 23–28 ms, and this gate measures it again in the
// current world. The verdict is NO-WIN / keep-lazy — pre-creating
// sandbox runtimes at navigation would cost ~one creation per
// registered sandbox on EVERY navigation to save ~20 ms on the
// first call only. These assertions pin the lazy shape so a
// future pre-create attempt must move them deliberately:
//
// Assertions (5), medians of 5 runs where a time is gated:
//   (known-fast) first evaluate in a KNOWN sandbox after a
//        navigation: median < 50 ms.
//   (new-pays) first evaluate in a NEW sandbox name: succeeds
//        AND a `script.realmCreated` for it is observed (it pays
//        first-use — the assertion is that it WORKS and the realm
//        event rides along, not that it is fast).
//   (nav-cost) navigation with 1 registered sandbox vs 0:
//        the delta is SMALLER than the first-evaluate saving
//        (median known-fast time) — i.e. navigation does not
//        pay the creation cost upfront.
//   (unused-cost) a sandbox registered via `script.createRealm`
//        but never evaluated: navigation time is ~the 0-sandbox
//        time (delta < 10 ms) — no runtime is created for it at
//        navigation.
//   (iso) a sandbox global is invisible in the main realm after
//        the navigation (M111 isolation holds).
//
// All assertions run even if an earlier one fails; the script
// exits 1 if any failed (summary JSON on stdout, per-assertion
// lines on stderr). The server is spawned here (debug
// `veyra bidi --port 0`) and killed in `finally`.
// Usage: node puppeteer-first-use-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
};

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra First-Use Fixture</title></head>' +
  '<body style="margin:0"><div id="x">x</div></body></html>';
const fixtureHtml2 =
  '<!doctype html><html><head><title>Veyra First-Use Fixture 2</title></head>' +
  '<body style="margin:0"><div id="x">x2</div></body></html>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/page2') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml2);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = `http://127.0.0.1:${port}/page`;
const page2Url = `http://127.0.0.1:${port}/page2`;

const failures = [];
const check = (name, ok, detail = '') => {
  console.error(
    `[puppeteer-first-use-bidi] ${ok ? 'PASS' : 'FAIL'} (${name})${detail ? ` ${detail}` : ''}`,
  );
  if (!ok) failures.push(name);
};

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
const summary = {};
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
    // --- Raw-WS BiDi client (named sandboxes). ---
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    const events = [];
    ws.onmessage = (msg) => {
      let value;
      try {
        value = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (value.type === 'event') {
        events.push(value);
        return;
      }
      const entry = pending.get(value.id);
      if (entry) {
        pending.delete(value.id);
        entry(value);
      }
    };
    await new Promise((resolve, reject) => {
      ws.onopen = resolve;
      ws.onerror = () => reject(new Error('raw WebSocket connect failed'));
      setTimeout(() => reject(new Error('raw WebSocket open timeout 10s')), 10_000);
    });
    const call = (method, params = {}) => {
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10_000);
        pending.set(id, (reply) => {
          clearTimeout(timer);
          resolve(reply);
        });
        ws.send(JSON.stringify({ id, method, params }));
      });
    };
    const ok = (reply, method) => {
      if (reply.type !== 'success') {
        throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
      }
      return reply.result;
    };
    // Broadcast events drain AFTER the command reply (M107
    // lesson) — poll for them instead of sleeping.
    const waitForEvents = async (predicate, what) => {
      const deadline = Date.now() + 5000;
      for (;;) {
        if (predicate(events)) return true;
        if (Date.now() > deadline) return false;
        await sleep(25);
      }
    };
    ok(await call('session.status'), 'session.status');
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    ok(await call('session.subscribe', { events: ['script'] }), 'session.subscribe');

    const rawEval = async (expression, target, extra = {}) => {
      const r = await call('script.evaluate', { expression, target, ...extra });
      return ok(r, `script.evaluate ${JSON.stringify(target)}`);
    };
    const contextOf = async (url) => {
      const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
      const entry = (tree.contexts ?? []).find((c) => c.url === url);
      if (!entry) throw new Error(`no context with url ${url}`);
      return entry.context;
    };
    const isUndefined = (remote) => remote?.type === 'undefined';

    // Warm-up (throwaway): one full known-sandbox cycle.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl, { timeout: 30_000 });
      const ctx = await contextOf(pageUrl);
      await rawEval('window.__w = 1', { context: ctx, sandbox: 'iso' });
      await page.goto(page2Url, { timeout: 30_000 });
      await rawEval('window.__w', { context: ctx, sandbox: 'iso' });
      await page.close();
    }

    // (known-fast) First evaluate in a KNOWN sandbox after navigation.
    let knownMedian;
    {
      const runs = [];
      let fresh = true;
      for (let i = 0; i < 5; i++) {
        const page = await browser.newPage();
        page.setDefaultTimeout(30_000);
        await page.goto(pageUrl, { timeout: 30_000 });
        const ctx = await contextOf(pageUrl);
        await rawEval('window.__iso = 1', { context: ctx, sandbox: 'iso' });
        await page.goto(page2Url, { timeout: 30_000 });
        const t0 = performance.now();
        const r = await rawEval('window.__iso', { context: ctx, sandbox: 'iso' });
        runs.push(performance.now() - t0);
        // The sandbox global must be FRESH after the navigation
        // (navigation releases the runtime — M111 contract).
        if (!isUndefined(r.result)) fresh = false;
        await page.close();
      }
      knownMedian = median(runs);
      summary.knownFastMs = { runs: runs.map((x) => +x.toFixed(1)), median: +knownMedian.toFixed(1) };
      check('known-fast', knownMedian < 50 && fresh, `median=${knownMedian.toFixed(1)}ms fresh=${fresh}`);
    }

    // (new-pays) First evaluate in a NEW sandbox name.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl, { timeout: 30_000 });
      const ctx = await contextOf(pageUrl);
      const before = events.length;
      const r = await rawEval('window.__n = 1', { context: ctx, sandbox: 'brandnew' });
      const created = await waitForEvents(
        () => events.slice(before).some((e) => e.method === 'script.realmCreated' && e.params?.sandbox === 'brandnew'),
        'realmCreated for brandnew',
      );
      check('new-pays', r.result?.type === 'number' && r.result?.value === 1 && created, `result=${JSON.stringify(r.result)} realmCreated=${created}`);
      await page.close();
    }

    // (nav-cost) Navigation with 1 registered sandbox vs 0.
    let nav0Median;
    let nav1Median;
    {
      const timeNav = async (n) => {
        const runs = [];
        for (let i = 0; i < 5; i++) {
          const page = await browser.newPage();
          page.setDefaultTimeout(30_000);
          await page.goto(pageUrl, { timeout: 30_000 });
          const ctx = await contextOf(pageUrl);
          for (let k = 0; k < n; k++) {
            await rawEval(`window.__sb${k} = 1`, { context: ctx, sandbox: `sb${k}` });
          }
          const t0 = performance.now();
          await page.goto(page2Url, { timeout: 30_000 });
          runs.push(performance.now() - t0);
          await page.close();
        }
        return median(runs);
      };
      nav0Median = await timeNav(0);
      nav1Median = await timeNav(1);
      const delta = nav1Median - nav0Median;
      summary.navMs = { zero: +nav0Median.toFixed(1), one: +nav1Median.toFixed(1), delta: +delta.toFixed(1) };
      check('nav-cost', delta < knownMedian, `delta=${delta.toFixed(1)}ms saving=${knownMedian.toFixed(1)}ms`);
    }

    // (unused-cost) Sandbox registered via createRealm, never evaluated.
    {
      const runs = [];
      for (let i = 0; i < 5; i++) {
        const page = await browser.newPage();
        page.setDefaultTimeout(30_000);
        await page.goto(pageUrl, { timeout: 30_000 });
        const ctx = await contextOf(pageUrl);
        ok(
          await call('script.createRealm', { type: 'window', context: ctx, sandbox: 'unused' }),
          'script.createRealm (unused)',
        );
        const t0 = performance.now();
        await page.goto(page2Url, { timeout: 30_000 });
        runs.push(performance.now() - t0);
        await page.close();
      }
      const unusedMedian = median(runs);
      const delta = unusedMedian - nav0Median;
      summary.unusedNavMs = { median: +unusedMedian.toFixed(1), deltaVsZero: +delta.toFixed(1) };
      check('unused-cost', delta < 10, `delta=${delta.toFixed(1)}ms`);
    }

    // (iso) Sandbox global invisible in main after navigation.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl, { timeout: 30_000 });
      const ctx = await contextOf(pageUrl);
      await rawEval('window.__sec = 1', { context: ctx, sandbox: 'iso' });
      await page.goto(page2Url, { timeout: 30_000 });
      const r = await rawEval('window.__sec', { context: ctx });
      check('iso', isUndefined(r.result), `main reads __sec as ${JSON.stringify(r.result)}`);
      await page.close();
    }

    console.log(JSON.stringify({ ok: failures.length === 0, failures, ...summary }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  code = 1;
  console.error(`[puppeteer-first-use-bidi] FAIL: ${e.message}`);
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
