// M120 Gate 1 — BiDi (Puppeteer): dedicated worker realms.
//
// A page's `new Worker('/w.js')` creates a dedicated-worker
// realm: Puppeteer sees it via `page.workers()`, evaluates
// in it, gets `WorkerCreated`/`WorkerDestroyed`, sees a
// worker throw as the page's `pageerror`, and round-trips a
// `postMessage`.
//
// Assertions (5):
//   (workers-listed) after `new Worker('/w.js')`,
//        `page.workers()` lists one worker whose url ends
//        with `/w.js`.
//   (worker-evaluate) `worker.evaluate(() => self.__mark)`
//        returns 42 — the evaluation ran in the worker realm.
//   (worker-created-destroyed) `WorkerCreated` fired on
//        create; after `w.terminate()`, `WorkerDestroyed`
//        fired and `page.workers()` is empty.
//   (worker-error-pageerror) a worker whose script throws
//        at load surfaces as a page `pageerror`.
//   (postmessage-roundtrip) `w.postMessage('ping')` comes
//        back as `'echo:ping'` on `w.onmessage`.
//
// The worker creation is async through the engine drain (the
// `Create` action drains after the evaluate that queued it),
// so every worker observation polls up to 5 s. All assertions
// run even if an earlier one fails; the script exits 1 if any
// failed (summary JSON on stdout, per-assertion lines on
// stderr). The server is spawned here (debug `veyra bidi
// --port 0`) and killed in `finally`.
// Usage: node puppeteer-worker-realms-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// --- Fixtures -------------------------------------------------------
// /page: blank page; the worker is created from the test.
// /w.js: marks itself 42 and echoes every message.
// /bad.js: throws at load.
const pageHtml =
  '<!doctype html><html><head><title>w</title></head><body></body></html>';
const workerJs =
  'self.__mark = 42;\n' +
  'self.onmessage = (e) => { self.postMessage("echo:" + e.data); };\n';
const badWorkerJs = "throw new Error('boom-worker');\n";

const fixture = http.createServer((req, res) => {
  if (req.url === '/w.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(workerJs);
  } else if (req.url === '/bad.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(badWorkerJs);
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
    `[puppeteer-worker-realms-bidi] ${ok ? 'PASS' : 'FAIL'} (${name})${detail ? ` ${detail}` : ''}`,
  );
  if (!ok) failures.push(name);
};

const poll = async (fn, timeoutMs = 5000) => {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const value = await fn();
    if (value) return value;
    if (Date.now() > deadline) return value;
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
    // (workers-listed) + (worker-created-destroyed) + (worker-evaluate)
    // share one page: create the worker, observe it, evaluate in
    // it, terminate it.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      let created = 0;
      let destroyed = 0;
      page.on('workercreated', () => {
        created += 1;
      });
      page.on('workerdestroyed', () => {
        destroyed += 1;
      });
      await page.goto(pageUrl, { timeout: 30_000 });
      await page.evaluate((url) => {
        window.__w = new Worker(url);
      }, workerUrl);
      const workers = await poll(async () => {
        const list = page.workers();
        return list.length === 1 ? list : null;
      });
      // Puppeteer's BiDi `Worker.url()` is the realm's
      // `origin` by design (`BidiWebWorker` calls
      // `super(realm.origin)` — the WD's
      // `DedicatedWorkerRealmInfo` carries no script URL),
      // so the assertion is the origin, not `/w.js`.
      const origin = `http://127.0.0.1:${port}`;
      summary.workersListed = {
        count: workers ? workers.length : page.workers().length,
        url: workers ? workers[0].url() : null,
        created,
      };
      check(
        'workers-listed',
        !!workers && workers[0].url() === origin,
        `count=${page.workers().length} url=${workers ? workers[0].url() : null}`,
      );
      check('worker-created', created === 1, `created=${created}`);
      if (workers) {
        const mark = await workers[0].evaluate(() => self.__mark);
        summary.workerEvaluate = { mark };
        check('worker-evaluate', mark === 42, `mark=${mark}`);
        await page.evaluate(() => {
          window.__w.terminate();
        });
        const gone = await poll(async () =>
          page.workers().length === 0 ? true : null,
        );
        summary.workerDestroyed = { destroyed, workersLeft: page.workers().length };
        check(
          'worker-created-destroyed',
          gone === true && destroyed === 1,
          `destroyed=${destroyed} left=${page.workers().length}`,
        );
      } else {
        check('worker-evaluate', false, 'no worker to evaluate in');
        check('worker-created-destroyed', false, 'no worker to terminate');
      }
      await page.close();
    }

    // (worker-error-pageerror) A worker whose script throws at
    // load surfaces as a page `pageerror` (Puppeteer maps the
    // worker's `log.entryAdded` to it).
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      let pageError = null;
      page.on('pageerror', (err) => {
        pageError = String(err && err.message ? err.message : err);
      });
      await page.goto(pageUrl, { timeout: 30_000 });
      await page.evaluate((url) => {
        window.__bad = new Worker(url);
      }, `http://127.0.0.1:${port}/bad.js`);
      const seen = await poll(async () => (pageError ? true : null));
      summary.workerError = { pageError };
      check(
        'worker-error-pageerror',
        seen === true && pageError !== null && pageError.includes('boom-worker'),
        `pageError=${pageError}`,
      );
      await page.close();
    }

    // (postmessage-roundtrip) The worker echoes `ping` back.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl, { timeout: 30_000 });
      await page.evaluate((url) => {
        window.__reply = null;
        const w = new Worker(url);
        w.onmessage = (e) => {
          window.__reply = e.data;
        };
        w.postMessage('ping');
      }, workerUrl);
      const reply = await poll(async () =>
        page.evaluate(() => window.__reply),
      );
      summary.postmessage = { reply };
      check('postmessage-roundtrip', reply === 'echo:ping', `reply=${reply}`);
      await page.close();
    }

    console.log(JSON.stringify({ ok: failures.length === 0, failures, ...summary }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  code = 1;
  console.error(`[puppeteer-worker-realms-bidi] FAIL: ${e.message}`);
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
