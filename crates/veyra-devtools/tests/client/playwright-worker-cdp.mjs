// M120 Gate 1 — CDP (Playwright): dedicated worker realms.
//
// A page's `new Worker('/w.js')` creates a `worker` target:
// Playwright sees it via `page.workers()`, evaluates in it
// (string + function forms), and sees it go away on
// `terminate()`.
//
// Assertions (3):
//   (workers-listed) after `new Worker('/w.js')`,
//        `page.workers()` lists one worker whose url ends
//        with `/w.js`.
//   (worker-evaluate) `worker.evaluate(() => self.__mark)`
//        returns 42, and `worker.evaluate((x) => x * 2, 21)`
//        returns 42 — the evaluations ran in the worker
//        realm, in both the string and the function form.
//   (worker-terminated) after `w.terminate()`,
//        `page.workers()` is empty.
//
// The worker creation is async through the engine drain (the
// `Create` action drains after the evaluate that queued it),
// so the worker observation polls up to 5 s. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.
// Usage: node playwright-worker-cdp.mjs
// Exit code 0 = the whole flow passed.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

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

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => {
  serverOut += d;
});
server.stderr.on('data', (d) => {
  serverErr += d;
});
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () =>
      reject(
        new Error(
          `server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`,
        ),
      ),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

const failures = [];
const check = (name, ok, detail = '') => {
  console.error(
    `[playwright-worker-cdp] ${ok ? 'PASS' : 'FAIL'} (${name})${detail ? ` ${detail}` : ''}`,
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
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(pageUrl, { timeout: 30_000 });
    await page.evaluate((url) => {
      window.__w = new Worker(url);
    }, workerUrl);
    const workers = await poll(async () => {
      const list = page.workers();
      return list.length === 1 ? list : null;
    });
    check(
      'workers-listed',
      !!workers && workers[0].url() === workerUrl,
      `count=${page.workers().length} url=${workers ? workers[0].url() : null}`,
    );
    if (workers) {
      const mark = await workers[0].evaluate(() => self.__mark);
      check('worker-evaluate', mark === 42, `mark=${mark}`);
      const doubled = await workers[0].evaluate((x) => x * 2, 21);
      check('worker-evaluate-function', doubled === 42, `doubled=${doubled}`);
      await page.evaluate(() => {
        window.__w.terminate();
      });
      const gone = await poll(async () =>
        page.workers().length === 0 ? true : null,
      );
      check(
        'worker-terminated',
        gone === true,
        `workersLeft=${page.workers().length}`,
      );
    } else {
      check('worker-evaluate', false, 'no worker to evaluate in');
      check('worker-evaluate-function', false, 'no worker to evaluate in');
      check('worker-terminated', false, 'no worker to terminate');
    }
    console.log(JSON.stringify({ ok: failures.length === 0, failures }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  code = 1;
  console.error(`[playwright-worker-cdp] FAIL: ${e.message}`);
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
