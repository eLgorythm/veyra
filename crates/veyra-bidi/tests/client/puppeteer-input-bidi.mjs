// Gate 1 (M67): Puppeteer over BiDi — `input.performActions`.
// Puppeteer's `page.click` / `page.type` / `keyboard.press` /
// `page.hover` / `mouse.wheel` / `touchscreen.tap` ALL go
// through `input.performActions` (bidi/Input.js + core/
// BrowsingContext.js:395), so this is the real driver gate:
// click a button, type into an input, press Enter to submit a
// form, tap via touchscreen, double-click fires `dblclick`.
//
// Everything clicked is fully in-viewport (this gate's
// elements are all above the fold; M88 scrolling exists,
// but nothing here needs it).
//
// Steps: (1) page.click button -> click counter 1, dblclick 0,
// mousedown/mouseup button 0 + buttons 1/0; (2) click {count: 2}
// -> click 3, dblclick 1, second click detail 2; (3)
// right-click -> mousedown/mouseup button 2 (no click
// assertion: the engine fires click on right-button release
// too, deviation (a)); (4) page.hover -> mousemove, no click;
// (5) mouse.move steps 5 -> several mousemoves (floats
// accepted); (6) page.type into input -> value exact; (7)
// keyboard.press Enter in a form input -> form submits (M66
// rule, now via BiDi); (8) Backspace x2 -> value shrinks; (9)
// Shift + ArrowLeft -> selection extends; (10) keydown
// listener: press 'a' -> key 'a' code 'KeyA' shiftKey false,
// Shift down + press 'a' -> key 'A' shiftKey true,
// mouse.reset() (releaseActions) -> press 'a' -> shiftKey
// false again; (11) checkbox/radio via page.click -> checked
// flips, group unchecks; (12) link click -> navigation,
// page.url() is the new page (M66 burst over BiDi); (13)
// touchscreen.tap -> touchstart + touchend + click +1; (14)
// two-finger touchStart handles -> two touchstart events, both
// touchend on end(); (15) mouse.wheel -> succeeds (M88,
// real scrolling; this page is short, so nothing moves —
// the actual wheel scroll is proven by Gate 1
// `puppeteer-scroll-bidi.mjs` group 6).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-input-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const urlDecode = (s) => decodeURIComponent(s.replace(/\+/g, ' '));

const PAGE_HTML = `<!DOCTYPE html><html><head><title>Input page</title></head><body style="margin:0">
<div><button id="btn" type="button">Click me</button></div>
<div><a id="nav" href="/page-input-2.html">Go to page 2</a></div>
<div><input type="text" id="txt" value=""></div>
<div><textarea id="area"></textarea></div>
<div><input type="checkbox" id="chk" value="yes"> check</div>
<div><input type="radio" id="r1" name="color" value="red"> red <input type="radio" id="r2" name="color" value="blue"> blue</div>
<form id="f" action="/form-echo" method="get"><input type="text" id="fq" name="fq" value=""><input type="submit" id="go" name="send" value="Go"></form>
<script>
window.__log = [];
window.__keys = [];
window.__moves = 0;
window.__clicks = 0;
window.__dblclicks = 0;
window.__lastDetail = 0;
window.__touchLog = [];
window.addEventListener('mousemove', () => { window.__moves += 1; });
const btn = document.getElementById('btn');
btn.addEventListener('mousedown', (e) => window.__log.push('mousedown:' + e.button + ':' + e.buttons));
btn.addEventListener('mouseup', (e) => window.__log.push('mouseup:' + e.button + ':' + e.buttons));
btn.addEventListener('click', (e) => { window.__clicks += 1; window.__lastDetail = e.detail; window.__log.push('click:' + e.detail); });
btn.addEventListener('dblclick', () => { window.__dblclicks += 1; });
btn.addEventListener('touchstart', (e) => window.__touchLog.push('touchstart:' + e.touches.length));
btn.addEventListener('touchend', (e) => window.__touchLog.push('touchend:' + e.touches.length));
const txt = document.getElementById('txt');
txt.addEventListener('keydown', (e) => window.__keys.push(e.key + '/' + e.code + '/' + e.shiftKey));
</script>
</body></html>`;

const PAGE2_HTML = `<!DOCTYPE html><html><head><title>Page 2</title></head><body style="margin:0"><div id="t">page two</div></body></html>`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-input-bidi] ${step} OK`);
};
const has = (list, needle, step) => {
  if (!list.includes(needle)) {
    fail(step, `expected list to include ${JSON.stringify(needle)}, got ${JSON.stringify(list)}`);
  }
  console.error(`[puppeteer-input-bidi] ${step} OK`);
};
const ok = (cond, step, extra = '') => {
  if (!cond) fail(step, extra || 'condition false');
  console.error(`[puppeteer-input-bidi] ${step} OK`);
};

async function main() {
  const fixture = http.createServer((req, res) => {
    const [path] = req.url.split('?');
    if (path === '/page-input.html') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(PAGE_HTML);
      return;
    }
    if (path === '/page-input-2.html') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(PAGE2_HTML);
      return;
    }
    if (path === '/form-echo') {
      const raw = req.url.split('?')[1] || '';
      const lines = [`method=${req.method}`];
      for (const pair of raw.split('&')) {
        if (!pair) continue;
        const [k, v = ''] = pair.split('=');
        lines.push(`${urlDecode(k)}=${urlDecode(v)}`);
      }
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(
        `<!DOCTYPE html><html><head><title>Echo</title></head><body style="margin:0"><div id="t">${lines.join('\n')}</div></body></html>`,
      );
      return;
    }
    res.writeHead(404, { 'content-type': 'text/plain' });
    res.end('not found');
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = '';
  server.stderr.on('data', (chunk) => {
    serverOut += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverOut}`));
    });
  });

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });

    const newInputPage = async () => {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-input.html`);
      return page;
    };
    const state = async (page) =>
      page.evaluate(() => ({
        log: window.__log,
        keys: window.__keys,
        moves: window.__moves,
        clicks: window.__clicks,
        dblclicks: window.__dblclicks,
        lastDetail: window.__lastDetail,
        touchLog: window.__touchLog,
      }));

    // 1-6: click, double-click, right-click, hover, move, type.
    {
      const page = await newInputPage();
      await page.click('#btn');
      let s = await state(page);
      eq(s.clicks, 1, '1 click counter is 1');
      eq(s.dblclicks, 0, '1 no dblclick yet');
      has(s.log, 'mousedown:0:1', '1 mousedown button 0 buttons 1');
      has(s.log, 'mouseup:0:0', '1 mouseup button 0 buttons 0');

      // Let the 500 ms click-count window expire, so step 2's
      // double-click is its own sequence (details 1, 2) rather
      // than a continuation of step 1's click (details 2, 3).
      await new Promise((r) => setTimeout(r, 600));

      await page.click('#btn', { count: 2 });
      s = await state(page);
      eq(s.clicks, 3, '2 click counter is 3 after count: 2');
      eq(s.dblclicks, 1, '2 dblclick fired once');
      eq(s.lastDetail, 2, '2 second click has detail 2');

      await page.click('#btn', { button: 'right' });
      s = await state(page);
      has(s.log, 'mousedown:2:2', '3 right mousedown button 2 buttons 2');
      has(s.log, 'mouseup:2:0', '3 right mouseup button 2 buttons 0');

      const clicksBefore = s.clicks;
      await page.hover('#btn');
      s = await state(page);
      ok(s.moves > 0, '4 hover produced mousemove', `moves=${s.moves}`);
      eq(s.clicks, clicksBefore, '4 hover produced no click');

      const movesBefore = s.moves;
      // y=10 is the button row (inside the document content:
      // a move below the content hits nothing and dispatches
      // no event — see Gate 2 phase G).
      await page.mouse.move(200, 10, { steps: 5 });
      s = await state(page);
      ok(s.moves - movesBefore >= 4, '5 mouse.move steps 5 produced several mousemoves', `delta=${s.moves - movesBefore}`);

      await page.type('#txt', 'hello');
      eq(await page.evaluate(() => document.getElementById('txt').value), 'hello', '6 page.type value is exact');
      await page.close();
    }

    // 7: Enter in a form input submits (M66 rule, via BiDi).
    {
      const page = await newInputPage();
      await page.type('#fq', 'query');
      await Promise.all([
        page.waitForNavigation({ waitUntil: 'load', timeout: 10_000 }),
        page.keyboard.press('Enter'),
      ]);
      ok(page.url().startsWith(`${origin}/form-echo?`), '7 Enter navigated to /form-echo', page.url());
      ok(page.url().includes('fq=query'), '7 Enter submitted fq=query', page.url());
      const echo = await page.evaluate(() => document.getElementById('t').textContent);
      ok(echo.includes('method=GET'), '7 echo method is GET', echo);
      await page.close();
    }

    // 8-10: Backspace, Shift+ArrowLeft selection, keydown records.
    {
      const page = await newInputPage();
      await page.type('#txt', 'hello');
      await page.keyboard.press('Backspace');
      await page.keyboard.press('Backspace');
      eq(await page.evaluate(() => document.getElementById('txt').value), 'hel', '8 Backspace x2 shrinks the value');

      await page.keyboard.down('Shift');
      await page.keyboard.press('ArrowLeft');
      const sel = await page.evaluate(() => ({
        start: document.getElementById('txt').selectionStart,
        end: document.getElementById('txt').selectionEnd,
      }));
      ok(sel.start < sel.end, '9 Shift+ArrowLeft extends the selection', JSON.stringify(sel));
      await page.keyboard.up('Shift');

      await page.evaluate(() => { window.__keys = []; });
      await page.keyboard.press('a');
      await page.keyboard.down('Shift');
      await page.keyboard.press('a');
      let keys = await page.evaluate(() => window.__keys);
      // The Shift keydown itself is logged too
      // (`Shift/ShiftLeft/true`) before the shifted `a`.
      eq(keys.join(','), 'a/KeyA/false,Shift/ShiftLeft/true,A/KeyA/true', '10 Shift down + press a records key A shiftKey true');
      // mouse.reset() calls input.releaseActions: Shift is released.
      await page.mouse.reset();
      await page.evaluate(() => { window.__keys = []; });
      await page.keyboard.press('a');
      keys = await page.evaluate(() => window.__keys);
      eq(keys.join(','), 'a/KeyA/false', '10 after releaseActions press a records shiftKey false');
      await page.close();
    }

    // 11: checkbox / radio via page.click.
    {
      const page = await newInputPage();
      eq(await page.evaluate(() => document.getElementById('chk').checked), false, '11 checkbox starts unchecked');
      await page.click('#chk');
      eq(await page.evaluate(() => document.getElementById('chk').checked), true, '11 click checks the checkbox');
      await page.click('#r1');
      eq(await page.evaluate(() => document.getElementById('r1').checked), true, '11 click checks radio r1');
      await page.click('#r2');
      eq(await page.evaluate(() => document.getElementById('r2').checked), true, '11 click checks radio r2');
      eq(await page.evaluate(() => document.getElementById('r1').checked), false, '11 radio group unchecks r1');
      await page.close();
    }

    // 12: link click navigates (M66 burst over BiDi).
    {
      const page = await newInputPage();
      await Promise.all([
        page.waitForNavigation({ waitUntil: 'load', timeout: 10_000 }),
        page.click('#nav'),
      ]);
      eq(page.url(), `${origin}/page-input-2.html`, '12 link click navigated to page 2');
      eq(await page.evaluate(() => document.getElementById('t').textContent), 'page two', '12 page 2 content loaded');
      await page.close();
    }

    // 13-14: touchscreen tap + two fingers. `tap` / `touchStart`
    // take COORDINATES (bidi/Input.js:616, api/Input.js:177),
    // not selectors — the button centre comes from
    // getBoundingClientRect (M58).
    {
      const page = await newInputPage();
      const btnCenter = await page.evaluate(() => {
        const r = document.getElementById('btn').getBoundingClientRect();
        return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
      });
      const clicksBefore = (await state(page)).clicks;
      await page.touchscreen.tap(btnCenter.x, btnCenter.y);
      let s = await state(page);
      has(s.touchLog, 'touchstart:1', '13 tap produced touchstart');
      has(s.touchLog, 'touchend:0', '13 tap produced touchend');
      eq(s.clicks, clicksBefore + 1, '13 tap produced one click (compatibility sequence)');

      await page.evaluate(() => { window.__touchLog = []; });
      const finger1 = await page.touchscreen.touchStart(btnCenter.x, btnCenter.y);
      const finger2 = await page.touchscreen.touchStart(btnCenter.x + 10, btnCenter.y);
      s = await state(page);
      eq(s.touchLog.join(','), 'touchstart:1,touchstart:2', '14 two fingers produced two touchstart events');
      await finger1.end();
      await finger2.end();
      s = await state(page);
      eq(s.touchLog.join(','), 'touchstart:1,touchstart:2,touchend:1,touchend:0', '14 both fingers ended');
      await page.close();
    }

    // 15: mouse.wheel (M88) succeeds; this page is short, so
    // nothing moves.
    {
      const page = await newInputPage();
      await page.mouse.wheel({ deltaY: 100 });
      const y = await page.evaluate(() => window.scrollY);
      eq(y, 0, '15 mouse.wheel succeeds and scrolls nothing on a short page');
      await page.close();
    }

    console.error('[puppeteer-input-bidi] ALL STEPS OK');
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill('SIGTERM');
    fixture.close();
  }
}

main().catch((e) => {
  console.error(e && e.stack ? e.stack : e);
  process.exit(1);
});
