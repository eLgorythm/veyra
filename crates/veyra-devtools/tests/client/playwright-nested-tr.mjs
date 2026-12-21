// M156 gate: parser drops a <tr> after a nested-table cell (M154 §5.3
// finding). CDP, Playwright 1.65.0.
//
// Same 6 checks as puppeteer-nested-tr-bidi.mjs (see its header for
// the check list + the two plan corrections in eval §4.2).
// Check 7 (WPT tree-construction count) is measured separately
// with cargo (see eval §3.6), not an in-page check.
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-nested-tr.mjs
// Exit 0 = all 6 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>Nested TR Fixture</title></head><body>
<table id="t"><tr><td>o1</td></tr><tr><td><table id="inner"><tr><td>inner</td></tr></table></td></tr><tr><td>second</td></tr></table>
<table id="tLast"><tr><td>o1</td></tr><tr><td><table id="innerLast"><tr><td>inner</td></tr></table></td></tr></table>
<table id="tFirst"><tr><td><table id="innerFirst"><tr><td>inner</td></tr></table></td></tr><tr><td>second</td></tr></table>
<table id="tTop"><tr><td>x</td></tr></table><p id="after">after</p>
<table id="outer"><title>x</title><table id="mid"><table id="third"><tr><td>b</td></tr></table>
<table id="tStray"><tr><td>a</td></tr><table id="tStray2"><tr><td>b</td></tr></table>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

// One evaluate collects every observation; each is guarded so
// one throwing getter cannot hide the rest.
const COLLECT = () => {
  const obs = {};
  const take = (k, fn) => {
    try { obs[k] = { ok: true, v: fn() }; }
    catch (e) { obs[k] = { ok: false, err: String((e && e.message) || e) }; }
  };
  const byId = (id) => document.getElementById(id);
  const text = (n) => (n ? n.textContent : null);

  take('midRows', () => byId('t').rows.length);
  take('midSecond', () => byId('t').rows[2] ? byId('t').rows[2].cells[0].textContent : null);
  take('midInnerRows', () => byId('inner').rows.length);
  take('midFoster', () => {
    // Any text node before #t in the body containing "second"?
    let found = false;
    for (const n of document.body.childNodes) {
      if (n === byId('t')) break;
      if (n.nodeType === 3 && n.textContent.includes('second')) found = true;
    }
    return found;
  });
  take('lastRows', () => byId('tLast').rows.length);
  take('lastInnerRows', () => byId('innerLast').rows.length);
  take('firstRows', () => byId('tFirst').rows.length);
  take('firstSecond', () => byId('tFirst').rows[1] ? byId('tFirst').rows[1].cells[0].textContent : null);
  take('topRows', () => byId('tTop').rows.length);
  take('topAfter', () => {
    // nextElementSibling is ABSENT in Veyra (M133 gap) — use
    // body.children order instead.
    const kids = [...document.body.children].map((e) => e.id);
    const i = kids.indexOf('tTop');
    return kids[i + 1] || null;
  });
  take('titleBodyTables', () => {
    const outer = byId('outer');
    const kids = [...document.body.children].map((e) => e.id);
    const i = kids.indexOf('outer');
    return [
      kids[i + 1] || null,
      byId('mid').parentElement ? byId('mid').parentElement.id : null,
      byId('third').parentElement === document.body,
      byId('third').rows.length,
      text(byId('third').rows[0] ? byId('third').rows[0].cells[0] : null),
    ].join(',');
  });
  take('strayRows', () => byId('tStray').rows.length);
  take('straySecond', () => {
    const s2 = byId('tStray2');
    return [
      s2 ? 'exists' : 'missing',
      s2 && s2.parentElement === document.body,
      s2 ? s2.rows.length : -1,
      s2 && s2.rows[0] ? text(s2.rows[0].cells[0]) : null,
    ].join(',');
  });
  return obs;
};

async function main() {
  // Fixture server (loopback, ephemeral port).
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
    await page.goto(`http://127.0.0.1:${fixturePort}/`);

    const obs = await page.evaluate(COLLECT);
    const v = (k) => obs[k]?.v;
    const ok = (k) => obs[k]?.ok === true;

    check('1-mid-nested', ok('midRows') && v('midRows') === 3
      && ok('midSecond') && v('midSecond') === 'second'
      && ok('midInnerRows') && v('midInnerRows') === 1
      && ok('midFoster') && v('midFoster') === false,
      `rows=${v('midRows')} second=${v('midSecond')} inner=${v('midInnerRows')} foster=${v('midFoster')} err=${obs.midRows?.err}`);
    check('2-last-nested', ok('lastRows') && v('lastRows') === 2
      && ok('lastInnerRows') && v('lastInnerRows') === 1,
      `rows=${v('lastRows')} inner=${v('lastInnerRows')}`);
    check('3-first-nested', ok('firstRows') && v('firstRows') === 2
      && ok('firstSecond') && v('firstSecond') === 'second',
      `rows=${v('firstRows')} second=${v('firstSecond')}`);
    check('4-top-close', ok('topRows') && v('topRows') === 1
      && ok('topAfter') && v('topAfter') === 'after',
      `rows=${v('topRows')} next=${v('topAfter')}`);
    check('5-title-start-tag', ok('titleBodyTables') && v('titleBodyTables') === 'third,outer,true,1,b',
      `v=${v('titleBodyTables')}`);
    check('6-stray-table', ok('strayRows') && v('strayRows') === 1
      && ok('straySecond') && v('straySecond') === 'exists,true,1,b',
      `rows=${v('strayRows')} second=${v('straySecond')}`);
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
