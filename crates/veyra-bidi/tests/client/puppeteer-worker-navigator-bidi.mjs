// M172 gate — worker `navigator` (+ `Headers` in workers,
// chain item 16): the dedicated-worker global scope gains a
// `navigator` object with exactly the `WorkerNavigator`
// members Veyra can truthfully provide, and the `Headers`
// constructor (the M166 follow-up that belongs with item 16).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet in the WORKER
// via BOTH drivers (`page.workers()` + `worker.evaluate(...)`)
// and passes only when both agree. Local HTTP fixture
// in-script (M146/M165 pattern): `/page` serves a blank page,
// `/w.js` the worker script. The worker creation is async
// through the engine drain (the `Create` action drains after
// the evaluate that queued it), so the worker is polled on
// both drivers up to 5 s (the M120 pattern).
//
// Checks (18): (1) `typeof navigator === "object"`;
// `self.navigator === navigator`; (2) `navigator ===
// navigator` across reads (installed once, same object);
// (3) `userAgent` === the page's `navigator.userAgent`
// (exact `Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)`);
// (4) `platform` === the page's `navigator.platform`; (5)
// `appVersion === ""` (spec getter steps — pin the empty
// string, do NOT "fix" it to the UA string); (6)
// `appCodeName === "Mozilla"`; (7) `appName === "Netscape"`;
// (8) `product === "Gecko"`; (9) `hardwareConcurrency`:
// `typeof` number, integer, `>= 1`; (10) `onLine ===
// true`; (11) `language` / `languages` absent; (12)
// `userAgentData` absent (deliberate non-gap); (13)
// `maxTouchPoints` absent; (14) `clipboard` absent; (15)
// `productSub` / `vendor` / `vendorSub` absent
// (Window-only); (16) `Headers`: `typeof Headers ===
// "function"` in the worker; `new Headers([["x-a","1"]])
// .get("x-a") === "1"`; set/append/delete + iteration
// round-trip (entries string posted back); (17) get-only:
// assigning `navigator.userAgent` does not stick; (18)
// M120 boundary intact: `typeof window/document/fetch ===
// "undefined"` in the worker — AND `typeof navigator ===
// "object"`, so the check is non-vacuous on the negctl
// binary (it still pins the boundary).
//
// Negctl vs the M171 binary: 0/18 expected (every check
// touches `navigator` or `Headers` in the worker, neither
// of which exists there — `typeof` reads are safe but
// false, property reads on `undefined` throw inside the
// total snippets).
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-worker-navigator-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const pageHtml =
  '<!DOCTYPE html><html><head><title>Worker Navigator Page</title></head><body></body></html>';
const workerJs = 'self.__mark = 42;\n';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    res.end(pageHtml);
  } else if (url.pathname === '/w.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    res.end(workerJs);
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

const poll = async (fn, timeoutMs = 5000) => {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const value = await fn();
    if (value) return value;
    if (Date.now() > deadline) return value;
    await sleep(100);
  }
};

// Each check is a snippet string evaluated IN THE WORKER; it
// returns { ok, detail } and never throws (total by
// construction). NOTE: `\\n` inside a snippet is a newline
// escape IN THE SNIPPET — write it doubled in this file.
const CHECKS = [
  {
    name: '1 typeof navigator is object, self.navigator is navigator',
    src: `(async () => {
      try {
        const ok = typeof navigator === 'object' && self.navigator === navigator;
        return { ok, detail: ok ? '' : 'typeof=' + typeof navigator };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '2 navigator is the same object across reads',
    src: `(async () => {
      try {
        const ok = navigator === navigator;
        return { ok, detail: ok ? '' : 'not identical' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '3 userAgent equals the page userAgent exactly',
    src: (pageUA) => `(async () => {
      try {
        const ok = navigator.userAgent === ${JSON.stringify(pageUA)};
        return { ok, detail: ok ? '' : 'userAgent=' + navigator.userAgent };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '4 platform equals the page platform',
    src: (pagePlatform) => `(async () => {
      try {
        const ok = navigator.platform === ${JSON.stringify(pagePlatform)};
        return { ok, detail: ok ? '' : 'platform=' + navigator.platform };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '5 appVersion is the empty string',
    src: `(async () => {
      try {
        const ok = navigator.appVersion === '';
        return { ok, detail: ok ? '' : 'appVersion=' + JSON.stringify(navigator.appVersion) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '6 appCodeName is Mozilla',
    src: `(async () => {
      try {
        const ok = navigator.appCodeName === 'Mozilla';
        return { ok, detail: ok ? '' : 'appCodeName=' + navigator.appCodeName };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '7 appName is Netscape',
    src: `(async () => {
      try {
        const ok = navigator.appName === 'Netscape';
        return { ok, detail: ok ? '' : 'appName=' + navigator.appName };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '8 product is Gecko',
    src: `(async () => {
      try {
        const ok = navigator.product === 'Gecko';
        return { ok, detail: ok ? '' : 'product=' + navigator.product };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '9 hardwareConcurrency is an integer >= 1',
    src: `(async () => {
      try {
        const v = navigator.hardwareConcurrency;
        const ok = typeof v === 'number' && Number.isInteger(v) && v >= 1;
        return { ok, detail: ok ? '' : 'hardwareConcurrency=' + v };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '10 onLine is true',
    src: `(async () => {
      try {
        const ok = navigator.onLine === true;
        return { ok, detail: ok ? '' : 'onLine=' + navigator.onLine };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '11 language and languages present (M249 locale cell)',
    src: `(async () => {
      try {
        const ok = typeof navigator.language === 'string' && navigator.language.length > 0
          && Array.isArray(navigator.languages) && navigator.languages[0] === navigator.language;
        return { ok, detail: ok ? '' : 'language=' + typeof navigator.language + ' languages=' + typeof navigator.languages };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '12 userAgentData is absent',
    src: `(async () => {
      try {
        const ok = typeof navigator.userAgentData === 'undefined';
        return { ok, detail: ok ? '' : 'userAgentData=' + typeof navigator.userAgentData };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '13 maxTouchPoints is absent',
    src: `(async () => {
      try {
        const ok = typeof navigator.maxTouchPoints === 'undefined';
        return { ok, detail: ok ? '' : 'maxTouchPoints=' + typeof navigator.maxTouchPoints };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '14 clipboard is absent',
    src: `(async () => {
      try {
        const ok = typeof navigator.clipboard === 'undefined';
        return { ok, detail: ok ? '' : 'clipboard=' + typeof navigator.clipboard };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '15 productSub vendor vendorSub are absent',
    src: `(async () => {
      try {
        const ok = typeof navigator.productSub === 'undefined'
          && typeof navigator.vendor === 'undefined'
          && typeof navigator.vendorSub === 'undefined';
        return { ok, detail: ok ? '' : 'productSub=' + typeof navigator.productSub + ' vendor=' + typeof navigator.vendor + ' vendorSub=' + typeof navigator.vendorSub };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '16 Headers in the worker: construct, get/set/append/delete, iterate',
    src: `(async () => {
      try {
        if (typeof Headers !== 'function') return { ok: false, detail: 'typeof Headers=' + typeof Headers };
        const h = new Headers([['x-a', '1']]);
        if (h.get('x-a') !== '1') return { ok: false, detail: 'get=' + h.get('x-a') };
        h.set('x-b', '2');
        h.append('x-a', '3');
        let s = '';
        for (const [k, v] of h.entries()) { s += k + '=' + v + ';'; }
        h.delete('x-b');
        const ok = s === 'x-a=1, 3;x-b=2;' && h.get('x-a') === '1, 3' && h.has('x-b') === false;
        return { ok, detail: ok ? '' : 'entries=' + JSON.stringify(s) + ' get=' + h.get('x-a') + ' has-x-b=' + h.has('x-b') };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '17 get-only: assigning userAgent does not stick',
    src: `(async () => {
      try {
        const before = navigator.userAgent;
        navigator.userAgent = 'spoofed';
        const ok = navigator.userAgent === before;
        return { ok, detail: ok ? '' : 'after=' + navigator.userAgent };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '18 M120 boundary intact: window document fetch undefined, navigator present',
    src: `(async () => {
      try {
        const ok = typeof window === 'undefined'
          && typeof document === 'undefined'
          && typeof fetch === 'undefined'
          && typeof navigator === 'object';
        return { ok, detail: ok ? '' : 'window=' + typeof window + ' document=' + typeof document + ' fetch=' + typeof fetch + ' navigator=' + typeof navigator };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
];

const results = [];
const check = (name, bidi, cdp) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail });
  console.error(`[worker-navigator] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M171 gate.)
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
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort };
}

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
  await page.goto(`${origin}/page`, { timeout: 15_000 });

  cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${both.cdpPort}`, { timeout: 10_000 });
  const cdpCtx = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const cdpPage = cdpCtx.pages().find((p) => p.url().includes('/page'));
  if (!cdpPage) throw new Error(`Playwright CDP did not list the BiDi tab; pages: ${JSON.stringify(cdpCtx.pages().map((p) => p.url()))}`);
  cdpPage.setDefaultTimeout(30_000);

  // The page's UA / platform, for checks 3–4 (read once,
  // from the page realm, via the BiDi driver).
  const pageUA = await page.evaluate(() => navigator.userAgent);
  const pagePlatform = await page.evaluate(() => navigator.platform);

  // Create the worker from the page; poll both drivers for it.
  await page.evaluate((url) => {
    window.__w = new Worker(url);
  }, `${origin}/w.js`);
  const bidiWorkers = await poll(async () => {
    const list = page.workers();
    return list.length === 1 ? list : null;
  });
  const cdpWorkers = await poll(async () => {
    const list = cdpPage.workers();
    return list.length === 1 ? list : null;
  });
  if (!bidiWorkers || !cdpWorkers) {
    throw new Error(`worker did not appear on both drivers: bidi=${page.workers().length} cdp=${cdpPage.workers().length}`);
  }
  const bidiWorker = bidiWorkers[0];
  const cdpWorker = cdpWorkers[0];

  // One evaluate per driver, in the worker; a snippet that
  // throws at the driver level (not inside the snippet) is a
  // failure with the driver error as the detail.
  const runOne = async (worker, c) => {
    try {
      const src = typeof c.src === 'function'
        ? c.src(c.name.includes('userAgent equals') ? pageUA : pagePlatform)
        : c.src;
      const r = await worker.evaluate(src);
      if (!r || typeof r !== 'object' || !('ok' in r)) {
        return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
      }
      return r;
    } catch (e) {
      return { ok: false, detail: `driver threw: ${e.message}` };
    }
  };

  for (const c of CHECKS) {
    const bidi = await runOne(bidiWorker, c);
    const cdp = await runOne(cdpWorker, c);
    check(c.name, bidi, cdp);
  }
} catch (error) {
  console.error(`[worker-navigator] ERROR ${error?.message ?? error}`);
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
