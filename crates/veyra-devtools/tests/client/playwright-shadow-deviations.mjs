// Gate: shadow DOM Tier-1 deviation pins (real click, slotchange, :host).
// Twin of puppeteer-shadow-deviations-bidi.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-07 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node playwright-shadow-deviations.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Shadow</title><body>
    <div id=host><span id=light>light</span></div>
    <script>
      const root = document.getElementById('host').attachShadow({ mode: 'open' });
      root.innerHTML = '<style>:host { color: rgb(9, 9, 9); }</style>'
        + '<button id=sbtn style="width:120px;height:40px">ShadowBtn</button>'
        + '<slot></slot>';
      window.__shadowClicks = 0;
      root.getElementById('sbtn').addEventListener('click', () => { window.__shadowClicks += 1; });
      window.__slotChanges = 0;
      root.querySelector('slot').addEventListener('slotchange', () => { window.__slotChanges += 1; });
    </script>
  </body>`);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, r) => {
  const ok = r?.ok === true;
  results.push({ name, ok });
  console.error(`[shadow-deviations] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  try {
    await page.goto(origin + '/', { timeout: 30_000 });
    record("1 PIN deviation: slotchange does not fire on assigned-node change", await page.evaluate("(async () => { try { \n      const host = document.getElementById('host');\n      const before = window.__slotChanges;\n      const extra = document.createElement('span');\n      extra.textContent = 'extra';\n      host.appendChild(extra);\n      await new Promise((r) => setTimeout(r, 400));\n      const ok = window.__slotChanges === before;\n      return { ok, detail: 'before=' + before + ' after=' + window.__slotChanges }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 PIN deviation: :host style does not apply", await page.evaluate("(() => { try { \n      const color = getComputedStyle(document.getElementById('host')).color;\n      return { ok: color !== 'rgb(9, 9, 9)', detail: color }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 PIN deviation: ::slotted does not match/apply", await page.evaluate("(() => { try { \n      let matched = 'none';\n      try { matched = String(document.querySelector('::slotted(span)')); } catch (e) { matched = 'threw:' + e.name; }\n      return { ok: matched === 'null' || matched.startsWith('threw:'), detail: matched }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 PIN gap: adoptedStyleSheets absent", await page.evaluate("(() => { try { \n      const root = document.getElementById('host').shadowRoot;\n      const ok = typeof root.adoptedStyleSheets === 'undefined' && typeof CSSStyleSheet === 'undefined' || typeof root.adoptedStyleSheets === 'undefined';\n      return { ok, detail: [typeof root.adoptedStyleSheets, typeof CSSStyleSheet].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 shadow el.click() still works (retargeting baseline)", await page.evaluate("(() => { try { \n      const root = document.getElementById('host').shadowRoot;\n      root.getElementById('sbtn').click();\n      return { ok: window.__shadowClicks === 1, detail: 'clicks=' + window.__shadowClicks }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    // 6 PIN deviation: real input click does not land in shadow
    // (no layout/paint composition). Selector piercing resolves
    // the button; the click either errors or misses.
    let clickErr = '';
    try { await page.click('#sbtn', { timeout: 8_000 }); } catch (e) { clickErr = e.message.split('\n')[0]; }
    await sleep(400);
    record('6 PIN deviation: real click does not land in shadow root', await page.evaluate(() => ({
      ok: window.__shadowClicks === 1, detail: 'clicks=' + window.__shadowClicks,
    })).catch((e) => ({ ok: false, detail: clickErr + ' ' + e.message })));

  } finally { await browser.close(); }
} catch (e) {
  console.error(`[shadow-deviations] ERROR ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();

}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
