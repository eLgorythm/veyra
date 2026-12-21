// Gate: SVG/MathML foreign content + createElementNS validation.
// Twin of playwright-foreign-content.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-14 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-foreign-content-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Blank</title><body>BLANK</body>');
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, r) => {
  const ok = r?.ok === true;
  results.push({ name, ok });
  console.error(`[foreign-content] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 inline svg namespace + children", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<svg><circle r=\"5\"></circle><rect width=\"3\"></rect></svg>';\n      const svg = host.querySelector('svg');\n      const circle = host.querySelector('circle');\n      const ok = svg.namespaceURI === 'http://www.w3.org/2000/svg'\n        && circle.namespaceURI === 'http://www.w3.org/2000/svg'\n        && circle.getAttribute('r') === '5';\n      return { ok, detail: [svg.namespaceURI, circle.namespaceURI].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 math namespace", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<math><mi>x</mi><mo>+</mo></math>';\n      const math = host.querySelector('math');\n      const mi = host.querySelector('mi');\n      const ok = math.namespaceURI === 'http://www.w3.org/1998/Math/MathML'\n        && mi.namespaceURI === 'http://www.w3.org/1998/Math/MathML' && mi.textContent === 'x';\n      return { ok, detail: [math.namespaceURI, mi.namespaceURI].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 createElementNS svg + append", await page.evaluate("(async () => { try { \n      const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');\n      const c = document.createElementNS('http://www.w3.org/2000/svg', 'circle');\n      c.setAttribute('r', '9');\n      svg.appendChild(c);\n      document.body.appendChild(svg);\n      const ok = svg.namespaceURI === 'http://www.w3.org/2000/svg' && c.parentNode === svg\n        && document.querySelector('circle').getAttribute('r') === '9';\n      svg.remove();\n      return { ok, detail: svg.namespaceURI }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 createElementNS invalid name throws", await page.evaluate("(async () => { try { \n      let name = 'none';\n      try { document.createElementNS('http://www.w3.org/2000/svg', 'bad name'); } catch (e) { name = e.name; }\n      return { ok: name === 'InvalidCharacterError', detail: name }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 html integration point: div inside foreignObject", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<svg><foreignObject><div id=inner>html</div></foreignObject></svg>';\n      const inner = host.querySelector('#inner');\n      const ok = !!inner && inner.namespaceURI === 'http://www.w3.org/1999/xhtml' && inner.textContent === 'html';\n      return { ok, detail: inner ? inner.namespaceURI : 'missing' }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("6 serialization round-trip svg", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<svg viewBox=\"0 0 10 10\"><circle r=\"5\"></circle></svg>';\n      const html = host.innerHTML;\n      const ok = html.includes('<svg') && html.includes('viewBox=\"0 0 10 10\"') && html.includes('<circle');\n      return { ok, detail: html }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[foreign-content] ERROR ${e.message}`);
  code = 1;
} finally {
  if (browser) await Promise.race([browser.disconnect().catch(() => {}), sleep(5000)]);
  server.kill();
  fixture.close();

}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
