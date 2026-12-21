// M125 gate — `location.href` setter navigates, permanent regression.
// Same 8 checks as `puppeteer-location-href-bidi.mjs`, driven over CDP.
// Finding F4 (Testing #3): `location.href = <url>` was a silent no-op
// (the `href` accessor in `build_location` was getter-only). The fix
// adds the setter in `crates/veyra-js/src/bindings.rs`: resolve against
// the document URL, throw `SyntaxError` on an unparseable value (live
// HTML Standard §7.2.4 `href` setter step 3), no-op `javascript:`
// (the engine has no `javascript:` execution path), otherwise queue a
// `NavigateAction` for the engine drain (`after_js_for`), which
// fragment-pushes via `apply_fragment_only` (M104) or navigates.
// Fixture: loopback `http` server only (no live network).
// Exit 0 = all 8 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node playwright-location-href.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml = (title, marker) =>
  '<!doctype html><html><head><title>' + title + '</title></head><body>' +
  '<div id="marker">' + marker + '</div>' +
  '<div id="sec1">section 1</div><div id="sec2">section 2</div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml('Page A', 'page-a'));
    return;
  }
  if (url.pathname === '/page2') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml('Page B', 'page-b'));
    return;
  }
  if (url.pathname === '/frag') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml('Frag Page', 'frag-page'));
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;
const page2Url = `${fixtureUrl}page2`;
const fragUrl = `${fixtureUrl}frag`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[location-href-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => {
  serverOut += d;
});
server.stderr.on('data', (d) => {
  serverErr += d;
});
let code = 0;
try {
  const port = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
      10_000,
    );
    const checkPort = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) {
        clearTimeout(timer);
        resolve(Number(m[1]));
      }
    };
    server.stdout.on('data', checkPort);
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}; stderr=${serverErr}`));
    });
    checkPort();
  });

  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  try {
    const page = await browser.newPage();
    await page.goto(fixtureUrl, { timeout: 30_000 });

    // 1. Absolute-URL assignment navigates; history +1; href/title update.
    const len0 = await page.evaluate(() => history.length);
    await page.evaluate((u) => { location.href = u; }, page2Url);
    const navDeadline = Date.now() + 10_000;
    while (!page.url().includes('/page2') && Date.now() < navDeadline) await sleep(100);
    const after1 = await page.evaluate(() => ({
      href: location.href,
      title: document.title,
      len: history.length,
      marker: document.getElementById('marker').textContent,
    }));
    check('absolute-navigate', page.url().includes('/page2') && after1.href === page2Url &&
      after1.title === 'Page B' && after1.len === len0 + 1 && after1.marker === 'page-b',
      JSON.stringify({ url: page.url(), ...after1 }));

    // 2. Relative URL resolves against the document URL.
    await page.evaluate(() => { location.href = '/frag'; });
    const nav2Deadline = Date.now() + 10_000;
    while (!page.url().includes('/frag') && Date.now() < nav2Deadline) await sleep(100);
    const after2 = await page.evaluate(() => ({
      href: location.href,
      title: document.title,
    }));
    check('relative-resolves', page.url().includes('/frag') && after2.href === fragUrl &&
      after2.title === 'Frag Page', JSON.stringify({ url: page.url(), ...after2 }));

    // 3. Fragment-only assignment pushes history WITHOUT refetching,
    // updates location.hash, and fires hashchange (oldURL/newURL).
    await page.evaluate(() => {
      window.__probe = 1;
      window.__hashchanges = [];
      window.addEventListener('hashchange', (e) => {
        window.__hashchanges.push([e.oldURL, e.newURL]);
      });
    });
    const len1 = await page.evaluate(() => history.length);
    await page.evaluate((u) => { location.href = u; }, `${fragUrl}#sec2`);
    const fragDeadline = Date.now() + 10_000;
    while (Date.now() < fragDeadline) {
      const h = await page.evaluate(() => location.hash);
      if (h === '#sec2') break;
      await sleep(100);
    }
    await sleep(600);
    const after3 = await page.evaluate(() => ({
      hash: location.hash,
      href: location.href,
      len: history.length,
      probe: window.__probe,
      marker: document.getElementById('marker').textContent,
      changes: window.__hashchanges,
    }));
    check('fragment-push-no-refetch', after3.hash === '#sec2' && after3.href === `${fragUrl}#sec2` &&
      after3.len === len1 + 1 && after3.probe === 1 && after3.marker === 'frag-page' &&
      after3.changes.length === 1 && after3.changes[0][0] === fragUrl &&
      after3.changes[0][1] === `${fragUrl}#sec2`, JSON.stringify(after3));

    // 4. Same-fragment assignment pushes nothing, fires nothing.
    const len2 = await page.evaluate(() => history.length);
    await page.evaluate(() => { location.href = location.href; });
    await sleep(700);
    const after4 = await page.evaluate(() => ({
      len: history.length,
      changes: window.__hashchanges.length,
      probe: window.__probe,
      hash: location.hash,
    }));
    check('same-fragment-noop', after4.len === len2 && after4.changes === 1 &&
      after4.probe === 1 && after4.hash === '#sec2', JSON.stringify(after4));

    // 5. Byte-identical URL (no fragment) is a no-op: `apply_fragment_only`
    // returns true (display forms equal, fragments equal) so the drain
    // skips `navigate_with_body`. Chrome reloads here; Veyra no-ops —
    // recorded deviation (eval §2.5), pinned, not a reload.
    await page.evaluate((u) => { location.href = u; }, fragUrl);
    const nav3Deadline = Date.now() + 10_000;
    while (Date.now() < nav3Deadline) {
      const h = await page.evaluate(() => location.hash);
      if (h === '') break;
      await sleep(100);
    }
    await sleep(600);
    await page.evaluate(() => {
      window.__probe = 1;
      window.__hashchanges = [];
      window.addEventListener('hashchange', (e) => {
        window.__hashchanges.push([e.oldURL, e.newURL]);
      });
    });
    const len3 = await page.evaluate(() => history.length);
    await page.evaluate(() => { location.href = location.href; });
    await sleep(700);
    const after5 = await page.evaluate(() => ({
      href: location.href,
      len: history.length,
      changes: window.__hashchanges.length,
      probe: window.__probe,
    }));
    check('byte-identical-noop', after5.href === fragUrl && after5.len === len3 &&
      after5.changes === 0 && after5.probe === 1, JSON.stringify(after5));

    // 6. Unparseable value throws `SyntaxError` (live HTML Standard
    // §7.2.4 `href` setter step 3) and navigates nowhere.
    const after6 = await page.evaluate(() => {
      const before = { href: location.href, len: history.length };
      let err = null;
      try {
        location.href = 'http://';
      } catch (e) {
        err = e.name + ':' + e.message;
      }
      return { before, err, href: location.href, len: history.length };
    });
    check('invalid-throws-syntaxerror', after6.err !== null &&
      after6.err.startsWith('SyntaxError') &&
      after6.href === after6.before.href && after6.len === after6.before.len,
      JSON.stringify(after6));

    // 7. Empty string resolves to the document URL itself → no-op.
    const after7 = await page.evaluate(() => {
      const before = { href: location.href, len: history.length };
      let err = null;
      try {
        location.href = '';
      } catch (e) {
        err = e.name;
      }
      return { before, err, href: location.href, len: history.length };
    });
    await sleep(500);
    const after7b = await page.evaluate(() => ({
      href: location.href, len: history.length,
    }));
    check('empty-string-noop', after7.err === null &&
      after7.href === after7.before.href && after7.len === after7.before.len &&
      after7b.href === after7.before.href && after7b.len === after7.before.len,
      JSON.stringify({ ...after7, ...after7b }));

    // 8. `javascript:` assignment no-ops: no navigation, no throw,
    // no script execution.
    const after8 = await page.evaluate(() => {
      window.__probe2 = 1;
      const before = { href: location.href, len: history.length };
      let err = null;
      try {
        location.href = 'javascript:window.__probe2 = 99';
      } catch (e) {
        err = e.name;
      }
      return { before, err, probe2: window.__probe2, href: location.href, len: history.length };
    });
    await sleep(500);
    const after8b = await page.evaluate(() => ({
      probe2: window.__probe2, href: location.href, len: history.length,
    }));
    check('javascript-noop', after8.err === null && after8.probe2 === 1 &&
      after8.href === after8.before.href && after8.len === after8.before.len &&
      after8b.probe2 === 1 && after8b.href === after8.before.href &&
      after8b.len === after8.before.len, JSON.stringify({ ...after8, ...after8b }));

    console.log(JSON.stringify({ ok: results.every((r) => r.ok), passed: results.filter((r) => r.ok).length, failed: results.filter((r) => !r.ok) }));
    if (!results.every((r) => r.ok)) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[location-href-cdp] ERROR ${e?.message ?? e}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
