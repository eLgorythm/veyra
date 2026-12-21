// M147 gate — windows-1252 decode fallback (CDP-only; the
// decode is engine-level and driver-independent, so one
// driver suffices).
//
// The fixture serves the same Latin-1 document bytes six
// ways; the gate reads `document.body.textContent` and
// expects the single character "café" (U+00E9) every time:
// (a) `Content-Type: text/html; charset=windows-1252` →
// "café"; (b) `charset=iso-8859-1` → "café"; (c) no charset
// + bytes invalid as UTF-8 → windows-1252 → "café";
// (d) no charset + valid UTF-8 → UTF-8 preserved ("café",
// not the mojibake "cafÃ©"); (e) `<meta
// charset=windows-1252>` with no header charset → "café";
// (f) UTF-8 BOM wins over a conflicting charset label → "café".
//
// The server is spawned here (debug `veyra devtools
// --port 0`; the port is parsed from its stdout) and killed
// in `finally`.
//
// Usage: node playwright-windows1252-cdp.mjs
// Exit 0 = all checks pass; exit 1 = failure.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const CAFE_LATIN1 = Buffer.from('café', 'latin1'); // 63 61 66 E9
const CAFE_UTF8 = Buffer.from('café', 'utf8'); // 63 61 66 C3 A9
const BOM = Buffer.from([0xef, 0xbb, 0xbf]);

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond });
  console.error(`[windows1252-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};
const eq = (name, got, expected) =>
  check(name, JSON.stringify(got) === JSON.stringify(expected), `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);

async function main() {
  const fullDoc = (withMeta, encoding) => {
    const text = withMeta
      ? `<!doctype html><html><head><meta charset=windows-1252><title>t</title></head><body>café</body></html>`
      : `<!doctype html><html><head><title>t</title></head><body>café</body></html>`;
    return Buffer.from(text, encoding);
  };
  const routes = {
    '/a': { headers: { 'content-type': 'text/html; charset=windows-1252' }, body: fullDoc(false, 'latin1') },
    '/b': { headers: { 'content-type': 'text/html; charset=iso-8859-1' }, body: fullDoc(false, 'latin1') },
    '/c': { headers: { 'content-type': 'text/html' }, body: fullDoc(false, 'latin1') },
    '/d': { headers: { 'content-type': 'text/html' }, body: fullDoc(false, 'utf8') },
    '/e': { headers: { 'content-type': 'text/html' }, body: fullDoc(true, 'latin1') },
    '/f': { headers: { 'content-type': 'text/html; charset=windows-1252' }, body: Buffer.concat([BOM, fullDoc(false, 'utf8')]) },
  };

  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const route = routes[url.pathname];
    if (route) {
      res.writeHead(200, route.headers);
      res.end(route.body);
    } else {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('unknown route');
    }
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  let serverOut = '';
  server.stdout.on('data', (d) => { serverOut += d.toString(); });
  const port = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
    const poll = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    };
    server.stdout.on('data', poll);
    server.on('exit', (c) => { clearTimeout(t); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    poll();
  });

  let browser;
  try {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const ctx = browser.contexts()[0] ?? (await browser.newContext());
    const page = await ctx.newPage();
    const text = () => page.evaluate(() => document.body.textContent);
    for (const [route, name] of [
      ['/a', 'w1252-header-charset'],
      ['/b', 'w1252-iso8859-1-label'],
      ['/c', 'w1252-no-charset-invalid-utf8'],
      ['/d', 'w1252-valid-utf8-preserved'],
      ['/e', 'w1252-meta-charset'],
      ['/f', 'w1252-bom-wins'],
    ]) {
      await page.goto(`${origin}${route}`, { waitUntil: 'load', timeout: 15000 });
      eq(name, await text(), 'café');
    }
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixture.close();
  }

  const failed = results.filter((r) => !r.ok);
  console.log(JSON.stringify({ ok: failed.length === 0, passed: results.length - failed.length, failed: failed.map((f) => f.name), total: results.length }));
  if (failed.length > 0) process.exit(1);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
