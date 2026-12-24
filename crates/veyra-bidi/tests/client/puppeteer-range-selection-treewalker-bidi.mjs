// Gate: Range/Selection/TreeWalker refresh + filter exception pin (112).
// Twin of playwright-range-selection-treewalker.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-15 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-range-selection-treewalker-bidi.mjs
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
  console.error(`[range-selection-treewalker] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 createRange setStart/setEnd toString", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p>hello <b>bold</b> world</p>';\n      document.body.appendChild(host);\n      const r = document.createRange();\n      r.setStart(host.querySelector('p').firstChild, 2);\n      r.setEnd(host.querySelector('b').firstChild, 2);\n      const s = r.toString();\n      host.remove();\n      return { ok: s === 'llo bo', detail: JSON.stringify(s) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 extract/clone/deleteContents present (M189)", await page.evaluate("(() => { try { \n      const r = document.createRange();\n      const ok = typeof r.extractContents === 'function' && typeof r.cloneContents === 'function'\n        && typeof r.deleteContents === 'function' && typeof r.cloneRange === 'function';\n      return { ok, detail: [typeof r.extractContents, typeof r.cloneContents, typeof r.deleteContents].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 selectNodeContents + cloneRange + collapse", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p>abc</p>';\n      document.body.appendChild(host);\n      const r = document.createRange();\n      r.selectNodeContents(host.querySelector('p'));\n      const before = r.toString();\n      const c = r.cloneRange();\n      c.collapse(true);\n      const ok = before === 'abc' && c.collapsed === true && r.collapsed === false;\n      host.remove();\n      return { ok, detail: [before, c.collapsed, r.collapsed].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 getSelection via addRange anchor/focus + toString", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p>select me please</p>';\n      document.body.appendChild(host);\n      const text = host.querySelector('p').firstChild;\n      const sel = window.getSelection();\n      const r = document.createRange();\n      r.setStart(text, 0); r.setEnd(text, 6);\n      sel.removeAllRanges();\n      sel.addRange(r);\n      const ok = sel.toString() === 'select' && sel.anchorNode === text && sel.anchorOffset === 0\n        && sel.focusOffset === 6 && sel.rangeCount === 1 && sel.isCollapsed === false;\n      sel.removeAllRanges();\n      host.remove();\n      return { ok, detail: [sel.toString(), sel.rangeCount].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 setBaseAndExtent present (M189); collapseToEnd/extend present (M236); collapse works", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p>abcdef</p>';\n      document.body.appendChild(host);\n      const text = host.querySelector('p').firstChild;\n      const sel = window.getSelection();\n      const absent = typeof sel.setBaseAndExtent === 'function' && typeof sel.collapseToEnd === 'function'\n        && typeof sel.collapseToStart === 'function' && typeof sel.extend === 'function';\n      sel.collapse(text, 3);\n      const ok = absent && sel.isCollapsed === true && sel.anchorOffset === 3;\n      sel.removeAllRanges();\n      host.remove();\n      return { ok, detail: [absent, sel.isCollapsed, sel.anchorOffset].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("6 TreeWalker nextNode order; PIN previousNode after exhaust returns P", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p>a<b>b</b></p><span>c</span>';\n      document.body.appendChild(host);\n      const w = document.createTreeWalker(host, NodeFilter.SHOW_ELEMENT);\n      const seen = [];\n      let n;\n      while ((n = w.nextNode())) seen.push(n.tagName);\n      const back = w.previousNode();\n      host.remove();\n      const ok = JSON.stringify(seen) === JSON.stringify(['P','B','SPAN']) && back && back.tagName === 'P';\n      return { ok, detail: JSON.stringify(seen) + ' back=' + (back && back.tagName) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("7 TreeWalker filter accept/reject/skip", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p>a</p><span>b</span><p>c</p>';\n      document.body.appendChild(host);\n      const w = document.createTreeWalker(host, NodeFilter.SHOW_ELEMENT, {\n        acceptNode: (node) => node.tagName === 'P' ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT,\n      });\n      const seen = [];\n      let n;\n      while ((n = w.nextNode())) seen.push(n.textContent);\n      host.remove();\n      return { ok: JSON.stringify(seen) === JSON.stringify(['a','c']), detail: JSON.stringify(seen) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("8 PIN 112: TreeWalker filter exception propagates to nextNode caller", await page.evaluate("(() => { try { \n      const host = document.createElement('div');\n      host.innerHTML = '<p>a</p>';\n      document.body.appendChild(host);\n      let onerrorFired = false;\n      const h = () => { onerrorFired = true; };\n      window.addEventListener('error', h);\n      const w = document.createTreeWalker(host, NodeFilter.SHOW_ELEMENT, {\n        acceptNode: () => { throw new Error('filter-boom'); },\n      });\n      let caught = 'none';\n      try { w.nextNode(); } catch (e) { caught = e.message; }\n      window.removeEventListener('error', h);\n      host.remove();\n      const ok = caught.includes('filter-boom') && onerrorFired === false;\n      return { ok, detail: caught + ' onerror=' + onerrorFired }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[range-selection-treewalker] ERROR ${e.message}`);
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
