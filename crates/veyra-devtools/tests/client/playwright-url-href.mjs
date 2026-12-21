// M124 gate — URL serialization keeps the fragment, permanent regression.
// Finding F3 (Testing #3): `new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href`
// dropped `#frag` (the `to_display()` fetch-safe form leaked into the
// JS-visible serialization). The fix is `to_display()` → `to_href()` at
// the four JS-visible serialization points in `veyra-js/src/bindings.rs`.
// Same 6 checks as `puppeteer-url-href-bidi.mjs`, driven over CDP.
// Fixture: loopback `http` server only (no live network). The `<img>`
// src uses the loopback fixture URL so the image fetch never leaves
// the machine; the `new URL()` / `<a>` checks use the exact F3 repro
// URL (constructing a URL never fetches).
// Exit 0 = all 6 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node playwright-url-href.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const PNG_1X1 = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);
const fixtureHtml = (imgUrl) =>
  '<!doctype html><html><head><title>URL Href Fixture</title></head><body>' +
  '<a id="frag" href="https://example.com:8080/p/a/th?q=1&r=2#frag">frag</a>' +
  '<a id="emptyfrag" href="https://example.com/a#">emptyfrag</a>' +
  `<img id="imgfrag" src="${imgUrl}">` +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/p.png') {
    res.writeHead(200, { 'content-type': 'image/png' });
    res.end(PNG_1X1);
    return;
  }
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml(`http://127.0.0.1:${fixture.address().port}/p.png#frag`));
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[url-href-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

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
let code = 0;
try {
  const port = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
      10_000,
    );
    const checkPort = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) {
        clearTimeout(timer);
        resolve(Number(m[1]));
      }
    };
    server.stdout.on('data', checkPort);
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}; stderr=${serverErr}`));
    });
    checkPort();
  });

  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  try {
    const page = await browser.newPage();
    await page.goto(fixtureUrl, { timeout: 30_000 });

    const F3 = 'https://example.com:8080/p/a/th?q=1&r=2#frag';
    // 1. `URL.prototype.href` keeps `#frag` (the F3 repro).
    check(
      'url-href-fragment',
      (await page.evaluate(() => new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href)) === F3,
      await page.evaluate(() => new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href),
    );
    // 2. `URL.prototype.toString()` is the same serialization.
    check(
      'url-tostring-fragment',
      (await page.evaluate(() => new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').toString())) === F3,
    );
    // 3. `<a href="...#frag">` `.href` keeps the fragment.
    check(
      'anchor-href-fragment',
      (await page.evaluate(() => document.getElementById('frag').href)) === F3,
    );
    // 4. `<img src="...#frag">` `.src` keeps the fragment.
    const imgSrc = await page.evaluate(() => document.getElementById('imgfrag').src);
    check('img-src-fragment', imgSrc === `${fixtureUrl}p.png#frag`, imgSrc);
    // 5. No fragment → no `#` invented; empty fragment → bare `#`.
    check(
      'url-no-fragment-unchanged',
      (await page.evaluate(() => new URL('https://example.com/a').href)) === 'https://example.com/a',
    );
    check(
      'url-empty-fragment-keeps-hash',
      (await page.evaluate(() => new URL('https://example.com/a#').href)) === 'https://example.com/a#',
    );
    check(
      'anchor-empty-fragment-keeps-hash',
      (await page.evaluate(() => document.getElementById('emptyfrag').href)) === 'https://example.com/a#',
    );
    // 6. Fetch/navigation to a `#frag` URL still works (the fragment
    // never reaches the wire — the fetch sites keep `to_display()`).
    await page.goto(`${fixtureUrl}#section`, { timeout: 30_000 });
    check('navigate-to-frag-url', (await page.title()) === 'URL Href Fixture');
    const fetchOk = await page.evaluate(async (u) => {
      const r = await fetch(`${u}#frag`);
      return r.ok && (await r.text()).includes('URL Href Fixture');
    }, fixtureUrl);
    check('fetch-to-frag-url', fetchOk === true);

    console.log(JSON.stringify({ ok: results.every((r) => r.ok), passed: results.filter((r) => r.ok).length, failed: results.filter((r) => !r.ok) }));
    if (!results.every((r) => r.ok)) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[url-href-cdp] ERROR ${e?.message ?? e}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
