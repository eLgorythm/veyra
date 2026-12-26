// Gate (T-05, CDP twin): worker-navigator — Playwright-owned tab twin of
// puppeteer-worker-navigator-bidi.mjs. Fixture + CHECKS copied verbatim from the BiDi gate
// (which runs both drivers internally via `veyra both`); this twin
// proves the surface through Playwright CDP alone.
// Build 20 tes re-run 7 (El 2026-12-10), T-05 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node playwright-worker-navigator.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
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
const check = (name, r, discriminating) => {
  const ok = r?.ok === true;
  const detail = ok ? '' : JSON.stringify(r);
  results.push({ name, ok, detail, discriminating });
  console.error(`[worker-navigator] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

let code = 0;
let server = null;
let browser = null;
try {
  server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = ''; let serverErr = '';
  server.stdout.on('data', (d) => { serverOut += d; });
  server.stderr.on('data', (d) => { serverErr += d; });
  const cdpPort = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no port in 10s: ${serverErr}`)), 10_000);
    const probe = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(probe, 50);
    };
    probe();
  });
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(`${origin}/page`, { timeout: 30_000 });
  await page.evaluate((url) => { window.__w = new Worker(url); }, `${origin}/w.js`);
  let worker = null;
  for (let i = 0; i < 50 && !worker; i++) {
    const list = page.workers();
    if (list.length === 1) worker = list[0];
    else await sleep(200);
  }
  if (!worker) throw new Error(`worker did not appear: ${page.workers().length}`);
  const pageUA = await page.evaluate(() => navigator.userAgent);
  const pagePlatform = await page.evaluate(() => navigator.platform);
  const runOne = async (w, c) => {
    try {
      const src = typeof c.src === 'function'
        ? c.src(c.name.includes('userAgent equals') ? pageUA : pagePlatform)
        : c.src;
      const r = await w.evaluate(src);
      if (!r || typeof r !== 'object' || !('ok' in r)) {
        return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
      }
      return r;
    } catch (e) {
      return { ok: false, detail: `driver threw: ${e.message}` };
    }
  };
  for (const c of CHECKS) {
    check(c.name, await runOne(worker, c));
  }
} catch (error) {
  console.error(`[worker-navigator] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (browser) await Promise.race([browser.close().catch(() => {}), sleep(5000)]);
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
