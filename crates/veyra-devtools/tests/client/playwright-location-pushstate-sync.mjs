// M160 gate: `location.pathname` / `history.length` /
// `history.state` synchronous within one script after
// `pushState` (HTML §7.4.4). CDP, Playwright 1.65.0. Same
// 10 checks as puppeteer-location-pushstate-sync-bidi.mjs.
//
// Checks 1-5 + 7 run in order in one evaluate (COLLECT);
// 6 is a back() evaluate whose readings are smuggled out
// via localStorage, read by the next evaluate; 8 is the
// post-traversal state; 9 is a push-after-back evaluate
// (the forward entry must truncate); 10 is the evaluate
// after 9's drain. Every evaluate is total (the M157 §4.1 lesson); every `take` is guarded so one
// throwing step cannot hide the rest.
//
// Lengths are deltas against L0 (the length read in Node
// right after goto): the fresh-tab length differs by driver
// (CDP 2 / BiDi 1 — M102 note), so no absolute length is
// ever pinned.
//
// NOTE (pre-existing engine behavior, verified on the M159
// binary — NOT an M160 scope item): an evaluate that queues
// a traversal (`history.back()`) loses its return value —
// the drain's traversal rebuilds the runtime before the
// reply is delivered, so the driver resolves `undefined`.
// Check 6 therefore does NOT read the length from the
// back() evaluate's return: the evaluate stores
// `before,after` in `localStorage` (engine-side, survives
// the traversal reload) and the next evaluate reads it
// back. The return value of the back() evaluate itself is
// never asserted.
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-location-pushstate-sync.mjs
// Exit 0 = all 10 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>PushState Sync Fixture</title></head><body>
<p>pushState sync fixture</p>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

// Retry an evaluate while the traversal's document reload is
// still destroying/recreating the execution context (the
// "Execution context was destroyed" race — the reload lands
// after BACK_PROBE's drain; the next evaluate can arrive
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

// Checks 1-5 + 7 in one evaluate; `var` throughout: one
// evaluate, one realm — no cross-evaluate const clash
// (M133/M134/M151 trap). L0 arrives as the evaluate arg.
const COLLECT = (L0) => {
  const obs = {};
  const take = (k, fn) => {
    try { obs[k] = { ok: true, v: fn() }; }
    catch (e) { obs[k] = { ok: false, err: String((e && e.message) || e) }; }
  };
  // 7 needs its listener before any history call.
  var pops = 0;
  window.addEventListener('popstate', () => { pops++; });

  // 1: THE discriminator — pushState then read in the SAME
  // script. M159 reads the stale values here (pathname '/', length
  // delta 0, state null); Chrome reads the new ones.
  take('c1', () => {
    history.pushState({ x: 1 }, '', '/other?q=2#pushed');
    return [
      location.pathname,
      location.search,
      location.hash,
      location.href === location.origin + '/other?q=2#pushed',
      history.length - L0,
      JSON.stringify(history.state),
    ].join(',');
  });
  // 2: replaceState with a URL — pathname moves, length stays.
  take('c2', () => {
    history.replaceState({ y: 2 }, '', '/replaced?a=1');
    return [
      location.pathname,
      location.search,
      location.hash,
      location.href === location.origin + '/replaced?a=1',
      history.length - L0,
      JSON.stringify(history.state),
    ].join(',');
  });
  // 3: replaceState WITHOUT a URL — URL stays, state moves,
  // length stays.
  take('c3', () => {
    history.replaceState({ z: 3 }, '');
    return [
      location.pathname,
      location.search,
      location.hash,
      location.href === location.origin + '/replaced?a=1',
      history.length - L0,
      JSON.stringify(history.state),
    ].join(',');
  });
  // 4: pushState WITHOUT a URL — new entry, same URL,
  // length +1.
  take('c4', () => {
    history.pushState({ w: 4 }, '');
    return [
      location.pathname,
      location.search,
      location.hash,
      location.href === location.origin + '/replaced?a=1',
      history.length - L0,
      JSON.stringify(history.state),
    ].join(',');
  });
  // 5: a second pushState in the same script — the second
  // fold reads the first fold's cells (length +2 total).
  take('c5', () => {
    history.pushState({ v: 5 }, '', '/second');
    return [
      location.pathname,
      location.search,
      location.hash,
      location.href === location.origin + '/second',
      history.length - L0,
      JSON.stringify(history.state),
    ].join(',');
  });
  // 7: popstate does NOT fire synchronously.
  take('c7', () => String(pops));
  return obs;
};

// 6 (second evaluate): `back()` then read `history.length`
// in the SAME script — traversal is async, so the length
// does NOT change yet. The return value is LOST (see the
// NOTE above), so the two readings are stored in
// `localStorage` and read back by the next evaluate.
const BACK_PROBE = () => {
  try {
    var before = history.length;
    history.back();
    var after = history.length;
    localStorage.setItem('m160-back', before + ',' + after);
    return 'stored';
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 6 (third evaluate, after the drain applies the queued
// back()): the `localStorage` reading from BACK_PROBE —
// `before,after` must be equal (length unchanged in the
// same script as the back() call).
const READ_BACK = () => {
  try {
    return localStorage.getItem('m160-back');
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 8 (fourth evaluate): the post-traversal state — current
// entry is the c4 one again (pathname '/replaced', length
// delta 3, state {w:4}).
const AFTER_BACK = (L0) => {
  try {
    return [location.pathname, history.length - L0, JSON.stringify(history.state)].join(',');
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 9 (fifth evaluate): push after back — the forward entry
// ('/second') truncates; length delta stays 3, pathname
// '/third', state null.
const PUSH_AFTER_BACK = (L0) => {
  try {
    history.pushState(null, '', '/third#frag');
    return [location.pathname, location.hash, history.length - L0, JSON.stringify(history.state)].join(',');
  } catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

// 10 (sixth evaluate, after 9's drain): the push landed.
const AFTER_THIRD = (L0) => {
  try {
    return [location.pathname, history.length - L0].join(',');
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
    const L0 = await page.evaluate(() => history.length);

    const obs = await page.evaluate(COLLECT, L0);
    const v = (k) => obs[k]?.v;
    const ok = (k) => obs[k]?.ok === true;

    check('1-pushstate-sync', ok('c1') && v('c1') === '/other,?q=2,#pushed,true,1,{"x":1}', `v=${v('c1')} err=${obs.c1?.err}`);
    check('2-replacestate-url', ok('c2') && v('c2') === '/replaced,?a=1,,true,1,{"y":2}', `v=${v('c2')} err=${obs.c2?.err}`);
    check('3-replacestate-no-url', ok('c3') && v('c3') === '/replaced,?a=1,,true,1,{"z":3}', `v=${v('c3')} err=${obs.c3?.err}`);
    check('4-pushstate-no-url', ok('c4') && v('c4') === '/replaced,?a=1,,true,2,{"w":4}', `v=${v('c4')} err=${obs.c4?.err}`);
    check('5-pushstate-second', ok('c5') && v('c5') === '/second,,,true,3,{"v":5}', `v=${v('c5')} err=${obs.c5?.err}`);
    check('7-popstate-not-sync', ok('c7') && v('c7') === '0', `v=${v('c7')} err=${obs.c7?.err}`);

    // The return value is lost by design (see NOTE) — only
    // the localStorage side channel is asserted, below.
    await page.evaluate(BACK_PROBE);
    const backPair = await evalRetry(page, READ_BACK);
    check('6-back-length-same-script', backPair === `${L0 + 3},${L0 + 3}`, `v=${backPair}`);
    const afterBack = await evalRetry(page, AFTER_BACK, L0);
    check('8-after-back', afterBack === '/replaced,3,{"w":4}', `v=${afterBack}`);
    const pushAfterBack = await evalRetry(page, PUSH_AFTER_BACK, L0);
    check('9-push-after-back', pushAfterBack === '/third,#frag,3,null', `v=${pushAfterBack}`);
    const afterThird = await evalRetry(page, AFTER_THIRD, L0);
    check('10-after-third', afterThird === '/third,3', `v=${afterThird}`);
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
