// Gate: XPath/document.evaluate kedalaman (Playwright CDP).
// Twin of puppeteer-xpath-evaluate-bidi.mjs (same checks; transport differs).
// Build 12 tes re-run 8 (El 2026-12-12), T8-08 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. PIN checks assert the
// documented deviation as-is, labeled explicitly.
// Usage: node playwright-xpath-evaluate.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>XPathMain</title><body><div class="a">one</div><div class="b">two</div><span>three</span></body>');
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
  console.error(`[xpath] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  try {
    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(400);
    const ev = async (name, expr, want) => {
      const got = await page.evaluate(expr).catch((e) => 'driver-threw:' + e.message);
      record(name, { ok: got === want, detail: 'got=' + JSON.stringify(got) + ' want=' + JSON.stringify(want) });
    };
    await ev("1 ORDERED_NODE_SNAPSHOT_TYPE snapshotLength", "(() => String(document.evaluate('//div', document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotLength))()", "2");
    await ev("2 snapshotItem isi + urutan", "(() => { const s = document.evaluate('//div', document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null); return [s.snapshotItem(0).textContent, s.snapshotItem(1).textContent].join('|'); })()", "one|two");
    await ev("3 FIRST_ORDERED_NODE_TYPE singleNodeValue", "(() => document.evaluate('//span', document, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue.textContent)()", "three");
    await ev("4 NUMBER_TYPE count()", "(() => String(document.evaluate('count(//div)', document, null, XPathResult.NUMBER_TYPE, null).numberValue))()", "2");
    await ev("5 STRING_TYPE string()", "(() => document.evaluate('string(//title)', document, null, XPathResult.STRING_TYPE, null).stringValue)()", "XPathMain");
    await ev("6 BOOLEAN_TYPE predikat perbandingan", "(() => String(document.evaluate('count(//div)>1', document, null, XPathResult.BOOLEAN_TYPE, null).booleanValue))()", "true");
    await ev("7 predikat atribut [@class]", "(() => String(document.evaluate(\"//div[@class='b']\", document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotLength))()", "1");
    await ev("8 ekspresi invalid throw SyntaxError + namespace resolver diterima", "(() => { let a; try { document.evaluate('//[', document, null, XPathResult.ANY_TYPE, null); a = 'no-throw'; } catch (e) { a = e.name; } let b; try { b = 'ok:' + document.evaluate('//x:div', document, () => 'urn:x', XPathResult.ANY_TYPE, null).resultType; } catch (e) { b = 'threw:' + e.name; } return a + '|' + b; })()", "SyntaxError|ok:4");
  } finally { await browser.close(); }
} catch (e) {
  console.error(`[xpath] ERROR ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
