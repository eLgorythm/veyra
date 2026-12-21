// M141 Gate — BiDi (Puppeteer): worker realm events under silence.
//
// Reproduction for the worker-listing flake (M129 / M133 / M139):
// `page.workers()` stayed empty through a 5–10 s poll although the
// worker itself ran fine. Hypothesis (starvation-by-silence): the
// BiDi server forwards events only as a side effect of command
// processing, so a `WorkerCreated`/`WorkerDestroyed` born AFTER
// its triggering `evaluate` response sits in the broadcast channel
// until the next command arrives — and a silent poll never sends
// one. The poll duration is therefore irrelevant (5 s → 10 s did
// not cure it).
//
// This gate polls LOCAL state only during the wait — `page.workers()`
// is a sync local read, `sleep` is local — and sends ZERO BiDi
// commands while waiting. Any `evaluate`/`getRealms` traffic during
// the wait would trigger the drain and HIDE the bug (§2.4 of the
// plan). Each check runs the create/destroy cycle 5 times; a check
// passes only if ALL 5 cycles pass. The worker is created by a
// `setTimeout(..., 50)` in the page, so the `realmCreated` event
// is born on an engine idle tick AFTER the triggering evaluate's
// response — the deterministic form of the under-load condition
// behind the original flake (a direct create cannot reproduce
// it: the Create drain runs inside the evaluate's own engine
// processing).
//
// Assertions (2):
//   (realmCreated-under-silence) after a timer creates
//        `new Worker('/w.js')`, `page.workers()` lists the
//        worker within 10 s of SILENT polling, and the worker
//        evaluates `1+1 === 2`.
//   (realmDestroyed-under-silence) after a timer terminates
//        the worker, `page.workers()` is empty within 5 s of
//        SILENT polling.
//
// The server is spawned here (debug `veyra bidi --port 0`) and
// killed in `finally`.
// Usage: node puppeteer-worker-silence-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// --- Fixtures (same shape as the M120 gate) ------------------------
// /page: blank page; the worker is created from the test.
// /w.js: marks itself 42 and echoes every message.
const pageHtml =
  '<!doctype html><html><head><title>w</title></head><body></body></html>';
const workerJs =
  'self.__mark = 42;\n' +
  'self.onmessage = (e) => { self.postMessage("echo:" + e.data); };\n';

const fixture = http.createServer((req, res) => {
  if (req.url === '/w.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(workerJs);
  } else {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml);
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = `http://127.0.0.1:${port}/page`;
const workerUrl = `http://127.0.0.1:${port}/w.js`;

const failures = [];
const check = (name, ok, detail = '') => {
  console.error(
    `[puppeteer-worker-silence-bidi] ${ok ? 'PASS' : 'FAIL'} (${name})${detail ? ` ${detail}` : ''}`,
  );
  if (!ok) failures.push(name);
};

// Silent poll: reads LOCAL state only (page.workers() is a sync
// local read). Returns { value, waitedMs } — waitedMs is the
// local time until the condition first held, or the full timeout
// when it never did. No BiDi traffic of any kind happens here.
const silentPoll = async (fn, timeoutMs = 5000) => {
  const started = Date.now();
  const deadline = started + timeoutMs;
  for (;;) {
    const value = fn();
    if (value) return { value, waitedMs: Date.now() - started };
    if (Date.now() > deadline) return { value, waitedMs: Date.now() - started };
    await sleep(100);
  }
};

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
  // M141: when M141_SERVER_LOG is set, mirror the server's
  // stderr to that file — the only way to verify the
  // `[m141] ... lagged` tripwire never fired (zero `Lagged`
  // across the runs), since stderr is otherwise discarded
  // on success.
  if (process.env.M141_SERVER_LOG) {
    fs.appendFileSync(process.env.M141_SERVER_LOG, d);
  }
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
    let created = 0;
    let destroyed = 0;

    // 5 cycles per check, ONE FRESH PAGE per cycle: on the old
    // tree a destroyed worker stays listed (its `realmDestroyed`
    // never arrives), so reusing the page would leak a stale
    // entry into the next cycle's appear poll — the poll would
    // "succeed" instantly with the dead worker and evaluating
    // in it throws `target.realm is not a registered Veyra
    // realm`. A fresh page per cycle keeps each cycle's verdict
    // independent. The worker is created by a TIMER, not by the
    // evaluate itself: the evaluate only schedules
    // `setTimeout(..., 50)` and returns at once, so the Create
    // is born on an engine idle tick ~50 ms later — AFTER the
    // post-command drain, while the server is idle. That is the
    // deterministic form of the flake: the direct-create trigger
    // (tried first) cannot reproduce it, because the Create
    // drain — including the worker-script fetch — runs inside
    // `after_js_for_in_realm`, i.e. inside the evaluate's own
    // engine processing, so the event is already in the channel
    // before the server's drain call (10/10 plain runs, 10/10
    // with a saturating timer load, and a 100 ms fixture delay
    // changed nothing — the fetch happened inside the evaluate
    // window). The timer path births the event while idle, with
    // no load and no fixture trickery, and the assertion is
    // unchanged: the event must arrive within 10 s of silence,
    // however the worker was created.
    const cycles = [];
    for (let i = 0; i < 5; i++) {
      const c = { cycle: i + 1 };
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      page.on('workercreated', () => {
        created += 1;
      });
      page.on('workerdestroyed', () => {
        destroyed += 1;
      });
      await page.goto(pageUrl, { timeout: 30_000 });
      await page.evaluate((url) => {
        window.__w = null;
        setTimeout(() => {
          window.__w = new Worker(url);
        }, 50);
      }, workerUrl);
      const appear = await silentPoll(
        () => (page.workers().length === 1 ? page.workers() : null),
        10_000,
      );
      c.appearWaitMs = appear.waitedMs;
      c.appeared = !!appear.value;
      c.createdEvents = created;
      if (!appear.value) {
        // Diagnostic, AFTER the verdict: one dummy command
        // (traffic) triggers the drain, then re-read. If the
        // worker appears now, it was alive all along and only
        // the event was stuck — the M139 raw discriminator
        // (registry correct + event missing). If it still does
        // not appear, the worker itself is broken (a different
        // bug). This runs after the poll failed, so it cannot
        // contaminate the check.
        await page.evaluate(() => 1);
        await sleep(200);
        c.stuckEventRecoveredByTraffic = page.workers().length === 1;
      }
      if (appear.value) {
        try {
          const sum = await appear.value[0].evaluate(() => 1 + 1);
          c.runs = sum === 2;
        } catch (e) {
          // A dead realm (stale listing) throws instead of
          // returning — record it, do not crash the gate.
          c.runs = false;
          c.runError = String(e && e.message ? e.message : e);
        }
      } else {
        c.runs = false;
      }
      await page.evaluate(() => {
        setTimeout(() => window.__w.terminate(), 50);
      });
      const gone = await silentPoll(
        () => (page.workers().length === 0 ? true : null),
        5_000,
      );
      c.goneWaitMs = gone.waitedMs;
      c.gone = !!gone.value;
      c.destroyedEvents = destroyed;
      await page.close();
      cycles.push(c);
    }
    summary.cycles = cycles;
    summary.createdEvents = created;
    summary.destroyedEvents = destroyed;
    check(
      'realmCreated-under-silence',
      cycles.every((c) => c.appeared && c.runs),
      `appearWaits=[${cycles.map((c) => c.appearWaitMs).join(',')}] runs=[${cycles.map((c) => c.runs).join(',')}] createdEvents=${created}`,
    );
    check(
      'realmDestroyed-under-silence',
      cycles.every((c) => c.gone),
      `goneWaits=[${cycles.map((c) => c.goneWaitMs).join(',')}] destroyedEvents=${destroyed}`,
    );

    console.log(JSON.stringify({ ok: failures.length === 0, failures, ...summary }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  code = 1;
  console.error(`[puppeteer-worker-silence-bidi] FAIL: ${e.message}`);
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
