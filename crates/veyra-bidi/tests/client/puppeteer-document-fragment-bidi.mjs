// Gate: document.createDocumentFragment (exists since M180) driver-level.
// Twin of playwright-document-fragment.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-02 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-document-fragment-bidi.mjs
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
  console.error(`[document-fragment] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 typeof + instanceof DocumentFragment + nodeType 11", await page.evaluate("(async () => { try { \n      const f = document.createDocumentFragment();\n      const ok = typeof document.createDocumentFragment === 'function'\n        && f instanceof DocumentFragment && f.nodeType === 11 && f.nodeName === '#document-fragment';\n      return { ok, detail: ok ? '' : [typeof document.createDocumentFragment, f instanceof DocumentFragment, f.nodeType, f.nodeName].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 appendChild + childNodes/children", await page.evaluate("(async () => { try { \n      const f = document.createDocumentFragment();\n      const a = document.createElement('span'); a.textContent = 'a';\n      const b = document.createElement('b'); b.textContent = 'b';\n      f.appendChild(a); f.appendChild(b); f.appendChild(document.createTextNode('t'));\n      const ok = f.childNodes.length === 3 && f.children.length === 2\n        && f.firstChild === a && f.lastChild.nodeType === 3 && f.textContent === 'abt';\n      return { ok, detail: ok ? '' : [f.childNodes.length, f.children.length, f.textContent].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 insert into document moves children, fragment empties", await page.evaluate("(async () => { try { \n      const host = document.createElement('div'); document.body.appendChild(host);\n      const f = document.createDocumentFragment();\n      const a = document.createElement('i'); a.id = 'frag-a'; a.textContent = 'A';\n      const b = document.createElement('i'); b.id = 'frag-b'; b.textContent = 'B';\n      f.appendChild(a); f.appendChild(b);\n      host.appendChild(f);\n      const ok = host.childNodes.length === 2 && host.children[0] === a && host.children[1] === b\n        && f.childNodes.length === 0 && document.getElementById('frag-a') === a && a.parentNode === host;\n      host.remove();\n      return { ok, detail: ok ? '' : [host.childNodes.length, f.childNodes.length].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 querySelector(All) inside fragment", await page.evaluate("(async () => { try { \n      const f = document.createDocumentFragment();\n      f.innerHTML = '<p class=x>one</p><p class=x>two</p>';\n      const ok = f.querySelector('.x').textContent === 'one' && f.querySelectorAll('.x').length === 2\n        && f.getElementById === undefined || typeof f.querySelector === 'function';\n      return { ok, detail: ok ? '' : String(f.querySelectorAll('.x').length) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 nested fragment flattens on insert", await page.evaluate("(async () => { try { \n      const host = document.createElement('div'); document.body.appendChild(host);\n      const inner = document.createDocumentFragment();\n      const s = document.createElement('span'); s.textContent = 'deep';\n      inner.appendChild(s);\n      const outer = document.createDocumentFragment();\n      outer.appendChild(inner);\n      host.appendChild(outer);\n      const ok = host.childNodes.length === 1 && host.firstChild === s && host.textContent === 'deep';\n      host.remove();\n      return { ok, detail: ok ? '' : [host.childNodes.length, host.textContent].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("6 insertBefore fragment", await page.evaluate("(() => { try { \n      const host = document.createElement('div'); host.innerHTML = '<em>mid</em>';\n      document.body.appendChild(host);\n      const f = document.createDocumentFragment();\n      const a = document.createElement('span'); a.textContent = 'pre';\n      f.appendChild(a);\n      host.insertBefore(f, host.firstChild);\n      const ok = host.children[0] === a && host.children.length === 2 && host.textContent === 'premid';\n      host.remove();\n      return { ok, detail: ok ? '' : host.innerHTML }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("7 fragment ownerDocument + parentNode null", await page.evaluate("(() => { try { \n      const f = document.createDocumentFragment();\n      const ok = f.ownerDocument === document && f.parentNode === null && f.isConnected === false;\n      return { ok, detail: ok ? '' : [f.ownerDocument === document, String(f.parentNode), f.isConnected].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("8 cloneNode/append/prepend present (M186)", await page.evaluate("(() => { try { \n      const f = document.createDocumentFragment();\n      const d = document.createElement('div');\n      const ok = typeof f.cloneNode === 'function' && typeof f.append === 'function'\n        && typeof f.prepend === 'function' && typeof d.cloneNode === 'function'\n        && typeof d.append === 'function' && typeof document.body.append === 'function';\n      return { ok, detail: [typeof f.cloneNode, typeof f.append, typeof d.append].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[document-fragment] ERROR ${e.message}`);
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
