// Gate: composedPath non-shadow, capture/bubble order, once/passive/stopImmediate.
// Twin of playwright-event-propagation.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-13 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-event-propagation-bidi.mjs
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
  console.error(`[event-propagation] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 composedPath plain tree returns path (M187 flip)", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      const mid = document.createElement('div');\n      const leaf = document.createElement('button');\n      mid.appendChild(leaf); host.appendChild(mid); document.body.appendChild(host);\n      let path = null;\n      leaf.addEventListener('click', (e) => { path = e.composedPath(); });\n      leaf.click();\n      const names = path ? path.map((n) => n === window ? 'window' : (n.nodeName || String(n))) : [];\n      host.remove();\n      const ok = Array.isArray(path) && path.length > 0 && names[0] === 'BUTTON' && names[names.length-1] === 'window';\n      return { ok, detail: JSON.stringify(names) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 capture/target/bubble order across document/window", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      const leaf = document.createElement('button');\n      host.appendChild(leaf); document.body.appendChild(host);\n      const order = [];\n      const on = (t, label, cap) => t.addEventListener('click', () => order.push(label), cap);\n      on(window, 'win-cap', true); on(document, 'doc-cap', true);\n      on(host, 'host-cap', true); on(leaf, 'leaf', false);\n      on(host, 'host-bub', false); on(document, 'doc-bub', false);\n      on(window, 'win-bub', false);\n      leaf.click();\n      host.remove();\n      const ok = JSON.stringify(order) === JSON.stringify(['win-cap','doc-cap','host-cap','leaf','host-bub','doc-bub','win-bub']);\n      return { ok, detail: JSON.stringify(order) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 once listener fires once", await page.evaluate("(async () => { try { \n      const el = document.createElement('button'); document.body.appendChild(el);\n      let n = 0;\n      el.addEventListener('click', () => { n += 1; }, { once: true });\n      el.click(); el.click();\n      el.remove();\n      return { ok: n === 1, detail: 'n=' + n }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 passive preventDefault ignored (M187 flip)", await page.evaluate("(async () => { try { \n      const el = document.createElement('button'); document.body.appendChild(el);\n      let defaultPrevented = null;\n      el.addEventListener('click', (e) => { e.preventDefault(); defaultPrevented = e.defaultPrevented; }, { passive: true });\n      el.click();\n      el.remove();\n      return { ok: defaultPrevented === false, detail: String(defaultPrevented) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 stopImmediatePropagation stops next listener (M187 flip)", await page.evaluate("(async () => { try { \n      const el = document.createElement('button'); document.body.appendChild(el);\n      const order = [];\n      el.addEventListener('click', (e) => { order.push('a'); e.stopImmediatePropagation(); });\n      el.addEventListener('click', () => order.push('b'));\n      document.body.addEventListener('click', () => order.push('body'), { once: true });\n      el.click();\n      el.remove();\n      return { ok: JSON.stringify(order) === '[\"a\"]', detail: JSON.stringify(order) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("6 eventPhase 1/2/3 (M187 flip)", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      const leaf = document.createElement('button');\n      host.appendChild(leaf); document.body.appendChild(host);\n      const phases = [];\n      host.addEventListener('click', (e) => phases.push('cap:' + e.eventPhase), true);\n      leaf.addEventListener('click', (e) => phases.push('target:' + e.eventPhase));\n      host.addEventListener('click', (e) => phases.push('bub:' + e.eventPhase));\n      leaf.click();\n      host.remove();\n      const ok = JSON.stringify(phases) === JSON.stringify(['cap:1','target:2','bub:3']);\n      return { ok, detail: JSON.stringify(phases) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("7 currentTarget vs target", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      const leaf = document.createElement('button');\n      host.appendChild(leaf); document.body.appendChild(host);\n      let seen = '';\n      host.addEventListener('click', (e) => { seen = (e.target === leaf) + '|' + (e.currentTarget === host); });\n      leaf.click();\n      host.remove();\n      return { ok: seen === 'true|true', detail: seen }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[event-propagation] ERROR ${e.message}`);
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
