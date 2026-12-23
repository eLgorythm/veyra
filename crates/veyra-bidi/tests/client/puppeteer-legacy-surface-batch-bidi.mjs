// Gate: legacy surface batch pins (CSS.supports, import.meta.resolve, style props, innerText, matches/closest, calc).
// Twin of playwright-legacy-surface-batch.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-19 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-legacy-surface-batch-bidi.mjs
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
  console.error(`[legacy-surface-batch] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 CSS.supports basics; PIN single-arg declaration false", await page.evaluate("(() => { try { \n      const ok = typeof CSS !== 'undefined' && typeof CSS.supports === 'function'\n        && CSS.supports('display', 'flex') === true && CSS.supports('(display: flex)') === true && CSS.supports('display: flex') === false\n        && CSS.supports('nonsense-prop', 'x') === false;\n      return { ok, detail: [typeof CSS, typeof CSS.supports, CSS.supports('display','flex'), CSS.supports('nonsense-prop','x')].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 CSS.escape present (M194)", await page.evaluate("(() => { try { \n      return { ok: typeof CSS.escape === 'function' && CSS.escape('1a') === '\\\\31 a', detail: typeof CSS.escape }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 PIN deviation: @supports rule not applied", await page.evaluate("(() => { try { \n      const style = document.createElement('style');\n      style.textContent = '@supports (display: flex) { #sup { color: rgb(1, 2, 3); } }';\n      const el = document.createElement('div'); el.id = 'sup'; el.textContent = 'x';\n      document.head.appendChild(style); document.body.appendChild(el);\n      const color = getComputedStyle(el).color;\n      style.remove(); el.remove();\n      return { ok: color !== 'rgb(1, 2, 3)', detail: String(color) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 Element.style custom properties via methods", await page.evaluate("(() => { try { \n      const el = document.createElement('div');\n      el.style.setProperty('--brand', 'rgb(4, 5, 6)');\n      el.style.setProperty('color', 'var(--brand)');\n      document.body.appendChild(el);\n      const got = el.style.getPropertyValue('--brand');\n      const computed = getComputedStyle(el).color;\n      el.remove();\n      const ok = got.trim() === 'rgb(4, 5, 6)';\n      return { ok, detail: 'got=' + got + ' computed=' + computed }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 innerText excludes hidden text (M232 style flush)", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = 'a<br>b<span style=\"display:none\">hidden</span>c';\n      document.body.appendChild(host);\n      const it = host.innerText;\n      const tc = host.textContent;\n      host.remove();\n      const ok = tc === 'abhiddenc' && !it.includes('hidden');\n      return { ok, detail: JSON.stringify({ it, tc }) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("6 matches/closest complex selectors", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<section class=wrap><p><a id=lnk href=\"#\">x</a></p></section>';\n      document.body.appendChild(host);\n      const a = host.querySelector('#lnk');\n      const ok = a.matches('section.wrap p > a#lnk') && a.closest('section').className === 'wrap'\n        && a.closest('table') === null && !a.matches('span');\n      host.remove();\n      return { ok, detail: [a.matches('section.wrap p > a#lnk'), a.closest('section') && a.closest('section').className].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("7 PIN: computed width returns calc() unresolved; offsetWidth present (M232)", await page.evaluate("(() => { try { \n      const el = document.createElement('div');\n      el.style.width = 'calc(100px + 50px)';\n      el.style.height = 'calc(2 * 30px)';\n      document.body.appendChild(el);\n      const cs = getComputedStyle(el);\n      const ok = cs.width === 'calc(100px + 50px)' && el.offsetWidth === 150;\n      el.remove();\n      return { ok, detail: cs.width + '|' + cs.height }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("8 PIN: calc % computed width unresolved string (M232)", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.style.width = '200px';\n      const el = document.createElement('div');\n      el.style.width = 'calc(100% - 40px)';\n      host.appendChild(el); document.body.appendChild(host);\n      const w = getComputedStyle(el).width;\n      host.remove();\n      return { ok: w === 'calc(100% - 40px)', detail: String(w) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("9 URL.createObjectURL present (M198)", await page.evaluate("(() => { try { \n      return { ok: typeof URL.createObjectURL === 'function', detail: typeof URL.createObjectURL }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("10 style cssText round-trip", await page.evaluate("(() => { try { \n      const el = document.createElement('div');\n      el.style.cssText = 'color: red; margin-top: 4px;';\n      const ok = el.style.color === 'red' && el.style.marginTop === '4px' && el.style.cssText.includes('color');\n      return { ok, detail: el.style.cssText }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("11 computed display div=block span=inline (M232 flush)", await page.evaluate("(() => { try { \n      const d = document.createElement('div');\n      const s = document.createElement('span');\n      document.body.appendChild(d); document.body.appendChild(s);\n      const ok = getComputedStyle(d).display === 'block' && getComputedStyle(s).display === 'inline';\n      d.remove(); s.remove();\n      return { ok, detail: [getComputedStyle(d).display, getComputedStyle(s).display].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("12 classList toggle/contains/replace", await page.evaluate("(() => { try { \n      const el = document.createElement('div');\n      el.classList.add('a', 'b');\n      const t1 = el.classList.toggle('a');\n      const t2 = el.classList.toggle('c', true);\n      const ok = t1 === false && t2 === true && el.classList.contains('b') && el.classList.contains('c')\n        && el.className.split(' ').sort().join(',') === 'b,c';\n      return { ok, detail: el.className }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[legacy-surface-batch] ERROR ${e.message}`);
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
