// M161 gate: `document.write` / `page.setContent` Tier 1
// (HTML §8.4 — write sesudah load). CDP, Playwright 1.65.0.
// Same 10 checks as puppeteer-document-write-bidi.mjs.
//
// 1: the four methods exist. 2: `open()` flips
// `readyState` to `"loading"`. 3: `write` (multi-arg join)
// + `close` replaces the document (title + body). 4:
// `writeln` appends U+000A. 5: URL + `history.length`
// unchanged after the rewrite. 6: scripts in the written
// content execute. 7: Playwright `page.setContent` — the
// real one (its evaluate is `document.open();
// console.debug(tag); document.write(html);
// document.close();` and it waits for `load` via the tag,
// so this check fails outright if `console.debug` is not a
// real `"debug"` console message or if the tag entry dies
// with the old runtime). 8: URL + length unchanged after
// setContent. 9: a FRESH `about:blank` page — implicit
// open (`write` with no `open()`), URL stays `about:blank`,
// length unchanged. 10: the OLD DOM is still visible in the
// same evaluate after `close()` (drain semantics — the
// clearing happens at the drain, not in `open()`).
//
// Every evaluate is total (the M157 §4.1 lesson); every
// `take` is guarded so one throwing step cannot hide the
// rest. Lengths are deltas against L0 (the length read in
// Node right after goto): the fresh-tab length differs by
// driver (CDP 2 / BiDi 1 — M102 note), so no absolute
// length is ever pinned.
//
// NOTE (pre-existing engine behavior, verified on the M159
// binary — NOT an M161 scope item, same family as M160
// check 6): an evaluate that queues a rewrite (`close()`)
// loses its return value — the drain rebuilds the runtime
// before the reply is delivered, so the driver resolves
// `undefined`. Check 10 therefore does NOT read anything
// from the close() evaluate's return: the evaluate stores
// the post-close DOM reading in `localStorage` (engine-side,
// survives the rewrite reload) and the next evaluate reads
// it back. The return value of the close() evaluate itself
// is never asserted.
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-document-write.mjs
// Exit 0 = all 10 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>DocWrite Fixture</title></head><body><p id="old">old</p><script>window.__marker = 'fixture-script-ran';</script></body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

// Retry an evaluate while the rewrite's document reload is
// still destroying/recreating the execution context (the
// "Execution context was destroyed" race — the reload lands
// after the close() drain; the next evaluate can arrive
// before the new context exists). Retries ONLY that error,
// so a genuinely-executed call is never repeated.
const evalRetry = async (page, fn, arg, tries = 20) => {
  for (let i = 0; ; i++) {
    try { return await page.evaluate(fn, arg); }
    catch (e) {
      if (!String((e && e.message) || e).includes('Execution context was destroyed')) throw e;
      if (i + 1 >= tries) throw e;
      await new Promise((r) => setTimeout(r, 500));
    }
  }
};

// 1 + 2 in one evaluate. No `close()` here, so no rewrite
// is queued and the return value survives. `var` throughout:
// one evaluate, one realm — no cross-evaluate const clash
// (M133/M134/M151 trap).
const METHODS_AND_OPEN = () => {
  const obs = {};
  const take = (k, fn) => {
    try { obs[k] = { ok: true, v: fn() }; }
    catch (e) { obs[k] = { ok: false, err: String((e && e.message) || e) }; }
  };
  // 1: the four methods exist.
  take('c1', () => [
    typeof document.write,
    typeof document.writeln,
    typeof document.open,
    typeof document.close,
  ].join(','));
  // 2: `open()` flips `readyState` to `"loading"`.
  take('c2', () => {
    document.open();
    return document.readyState;
  });
  return obs;
};

// 10 (first half): open + write (multi-arg join) + writeln
// + close, then read the DOM IN THE SAME evaluate — the old
// DOM must still be visible (the drain has not run yet).
// The reading is stored in `localStorage`; the return value
// is LOST by design (see NOTE) and never asserted.
const WRITE_PROBE = () => {
  try {
    document.open();
    document.write('<!doctype html><html><head><title>Baru</title><script>window.__written = 42;</script></head><body><h1>', 'baru', '</h1>');
    document.writeln('baris');
    document.write('</body></html>');
    document.close();
    // 10: read AFTER close() — still the OLD DOM. Via
    // getElementById: body.textContent would also include
    // the fixture script's source text.
    localStorage.setItem('m161-old', document.getElementById('old').textContent);
    return 'stored';
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 3 + 4 + 5 + 6 + 10 (second half), after the drain applied
// the rewrite: the new document.
const AFTER_WRITE = (L0) => {
  try {
    return [
      document.title,
      document.body.textContent,
      location.href === location.origin + '/',
      history.length - L0,
      String(window.__written),
      localStorage.getItem('m161-old'),
    ].join('|');
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 8, after `page.setContent`: URL + length unchanged, new
// title/body/script marker.
const AFTER_SETCONTENT = (L0) => {
  try {
    return [
      document.title,
      document.body.textContent,
      location.href === location.origin + '/',
      history.length - L0,
      String(window.__sc),
    ].join('|');
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 9 (first half, fresh about:blank page): implicit open —
// `write` with no `open()` — then `close()`. Return value
// is LOST by design (see NOTE) and never asserted.
const BLANK_WRITE_PROBE = () => {
  try {
    document.write('<p>blank</p>');
    document.close();
    return 'stored';
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 9 (second half): the fresh page after the drain.
const AFTER_BLANK_WRITE = (L0b) => {
  try {
    return [
      document.body.textContent,
      location.href,
      history.length - L0b,
    ].join('|');
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

async function main() {
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
    } else {
      res.writeHead(404);
      res.end();
    }
  });
  const fixturePort = await new Promise((resolve) => {
    fixtureServer.listen(0, '127.0.0.1', () => resolve(fixtureServer.address().port));
  });
  const fixtureUrl = `http://127.0.0.1:${fixturePort}/`;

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
    await page.goto(fixtureUrl);
    const L0 = await page.evaluate(() => history.length);

    const obs = await page.evaluate(METHODS_AND_OPEN);
    const v = (k) => obs[k]?.v;
    const ok = (k) => obs[k]?.ok === true;
    check('1-methods-exist', ok('c1') && v('c1') === 'function,function,function,function', `v=${v('c1')} err=${obs.c1?.err}`);
    check('2-open-sets-loading', ok('c2') && v('c2') === 'loading', `v=${v('c2')} err=${obs.c2?.err}`);

    // The return value is lost by design (see NOTE) — only
    // the localStorage side channel is asserted, below.
    await page.evaluate(WRITE_PROBE);
    const afterWrite = await evalRetry(page, AFTER_WRITE, L0);
    // body textContent is 'barubaris\n': <h1>baru</h1> +
    // writeln('baris') + U+000A. The old-DOM side channel
    // (check 10) is the last field: 'old'.
    const parts = String(afterWrite).split('|');
    check('3-write-replaces-doc', parts[0] === 'Baru' && parts[1] === 'barubaris\n', `v=${afterWrite}`);
    check('4-writeln-adds-lf', parts[1] === 'barubaris\n', `v=${afterWrite}`);
    check('5-url-length-unchanged', parts[2] === 'true' && parts[3] === '0', `v=${afterWrite}`);
    check('6-written-script-runs', parts[4] === '42', `v=${afterWrite}`);
    check('10-old-dom-after-close', parts[5] === 'old', `v=${afterWrite}`);

    // 7: the real `page.setContent`. Guarded: on the old
    // binary the evaluate throws (no `document.open`), so
    // setContent rejects — that is a FAILED check 7, not a
    // gate crash; the remaining checks still run so the
    // negctl yields a complete tally.
    let scErr = '';
    try {
      await page.setContent('<html><head><title>SC</title><script>window.__sc = 7;</script></head><body><p>via-setcontent</p></body></html>', { timeout: 20000 });
    } catch (e) { scErr = String((e && e.message) || e); }
    check('7-setcontent', scErr === '', scErr || 'setContent resolved');
    const afterSC = await evalRetry(page, AFTER_SETCONTENT, L0);
    const sc = String(afterSC).split('|');
    check('8-setcontent-url-length', sc[0] === 'SC' && sc[1] === 'via-setcontent' && sc[2] === 'true' && sc[3] === '0' && sc[4] === '7', `v=${afterSC}`);

    // 9: a FRESH about:blank page (never navigated).
    const page2 = await ctx.newPage();
    const L0b = await page2.evaluate(() => history.length);
    await page2.evaluate(BLANK_WRITE_PROBE);
    const afterBlank = await evalRetry(page2, AFTER_BLANK_WRITE, L0b);
    check('9-blank-implicit-open', afterBlank === 'blank|about:blank|0', `v=${afterBlank}`);
    await page2.close();
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixtureServer.close();
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok).map((r) => r.name);
  console.log(JSON.stringify({ ok: failed.length === 0, passed, failed, total: results.length }));
  if (failed.length) process.exitCode = 1;
}

main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
