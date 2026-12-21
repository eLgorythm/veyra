// Gate: outerHTML setter/getter + innerHTML serialization round-trip.
// Twin of playwright-outer-html.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-12 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-outer-html-bidi.mjs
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
  console.error(`[outer-html] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 setter replaces node with parsed fragment", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p id=old>old</p>';\n      document.body.appendChild(host);\n      host.querySelector('#old').outerHTML = '<span id=new>new</span><b>two</b>';\n      const ok = !host.querySelector('#old') && host.querySelector('#new').textContent === 'new'\n        && host.children.length === 2;\n      host.remove();\n      return { ok, detail: host.innerHTML }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 setter context: table row inside tbody", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<table><tbody><tr id=r><td>a</td></tr></tbody></table>';\n      document.body.appendChild(host);\n      host.querySelector('#r').outerHTML = '<tr id=r2><td>b</td></tr>';\n      const ok = !!host.querySelector('#r2') && host.querySelector('#r2 td').textContent === 'b';\n      host.remove();\n      return { ok, detail: host.innerHTML }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 no-parent setter is no-op", await page.evaluate("(async () => { try { \n      const el = document.createElement('div');\n      el.textContent = 'x';\n      let threw = 'none';\n      try { el.outerHTML = '<p>y</p>'; } catch (e) { threw = e.name; }\n      const ok = threw === 'none' && el.textContent === 'x' && el.tagName === 'DIV';\n      return { ok, detail: threw + '|' + el.outerHTML }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 parent is Document throws NoModificationAllowedError", await page.evaluate("(async () => { try { \n      let name = 'none';\n      try { document.documentElement.outerHTML = '<html></html>'; } catch (e) { name = e.name; }\n      const ok = name === 'NoModificationAllowedError';\n      return { ok, detail: name }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 getter serialization: attributes + void element", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<img src=\"a.png\" alt=\"A &amp; B\"><br><p title=\"q\">t</p>';\n      const html = host.innerHTML;\n      const ok = html.includes('<img') && html.includes('alt=\"A &amp; B\"') && html.includes('<br>')\n        && !html.includes('</br>') && !html.includes('</img>');\n      return { ok, detail: html }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("6 entity round-trip innerHTML", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.textContent = '<a> & \"b\"';\n      const html = host.innerHTML;\n      const back = document.createElement('div');\n      back.innerHTML = html;\n      const ok = html.includes('&lt;a&gt;') && html.includes('&amp;') && back.textContent === '<a> & \"b\"';\n      return { ok, detail: html }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[outer-html] ERROR ${e.message}`);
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
