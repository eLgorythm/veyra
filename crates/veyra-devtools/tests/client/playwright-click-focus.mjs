// M126 gate — click-to-focus, permanent regression.
// Same 9 checks as `puppeteer-click-focus-bidi.mjs`, driven over CDP.
// Finding F2 (Testing #3): a mouse click never moved focus.
// Fix: `Engine::dispatch_mouse_event` focuses the hit target after
// an unprevented `mousedown` (HTML Standard §6.6.4; Pointer Events
// §"The `mousedown` event" note). `el.click()` never focuses
// (HTML §6.6.4 note) — `dispatch_click` stays unfocused.
// Fixture: loopback `http` server only (no live network).
// Exit 0 = all 9 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node playwright-click-focus.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!doctype html><html><head><title>Focus Page</title></head><body>' +
  '<input id="a" type="text">' +
  '<input id="b" type="text">' +
  '<button id="btn">Go</button>' +
  '<input id="dis" type="text" disabled>' +
  '<div id="plain">plain text</div>' +
  '<a id="link" href="#x">link</a>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[click-focus-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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

    // Install focus-event counters + the mousedown blocker before any click.
    await page.evaluate(() => {
      window.__c = {};
      for (const id of ['a', 'b', 'btn', 'dis', 'plain', 'link']) {
        const el = document.getElementById(id);
        window.__c[id] = { focus: 0, focusin: 0, focusout: 0, blur: 0, change: 0 };
        for (const t of ['focus', 'focusin', 'focusout', 'blur', 'change']) {
          el.addEventListener(t, () => { window.__c[id][t]++; });
        }
      }
      window.__block = false;
      document.getElementById('a').addEventListener('mousedown', (e) => {
        if (window.__block) e.preventDefault();
      });
    });
    const state = () => page.evaluate(() => ({
      active: document.activeElement ? document.activeElement.id : '<none>',
      c: JSON.parse(JSON.stringify(window.__c)),
      aVal: document.getElementById('a').value,
    }));

    // 1. Click text input A → A focused; focus + focusin fired once each.
    await page.click('#a');
    const s1 = await state();
    check('click-focuses-input', s1.active === 'a' && s1.c.a.focus === 1 &&
      s1.c.a.focusin === 1, JSON.stringify(s1));

    // 2. Typing via the driver AFTER the click lands in A. Raw
    // `keyboard.type` — NOT `page.type`, which focuses the
    // element itself first and would pass even without the fix
    // (caught by the negative control: `page.type` landed 'xy'
    // on the unmodified tree). This is the user-visible proof
    // from Testing #3.
    await page.keyboard.type('xy');
    const s2 = await state();
    check('typing-lands-after-click', s2.aVal === 'xy' && s2.active === 'a',
      JSON.stringify(s2));

    // 3. Click input B → A blurs (focusout + blur; change, value moved
    // since focus) and B is focused.
    await page.click('#b');
    const s3 = await state();
    check('click-away-blurs', s3.active === 'b' && s3.c.a.focusout === 1 &&
      s3.c.a.blur === 1 && s3.c.a.change === 1 && s3.c.b.focus === 1 &&
      s3.c.b.focusin === 1, JSON.stringify(s3));

    // 4. Click the button → activeElement is the button.
    await page.click('#btn');
    const s4 = await state();
    check('click-focuses-button', s4.active === 'btn' && s4.c.btn.focus === 1 &&
      s4.c.btn.focusin === 1 && s4.c.b.focusout === 1 && s4.c.b.blur === 1,
      JSON.stringify(s4));

    // 5. Click the plain <div> → activeElement unchanged.
    await page.click('#plain');
    const s5 = await state();
    check('click-div-no-focus', s5.active === 'btn' &&
      s5.c.plain.focus === 0, JSON.stringify(s5));

    // 6. Click the disabled input → no focus. Playwright's
    // `locator.click` waits for the element to become enabled
    // (30 s timeout on a disabled element), so this check uses
    // `page.mouse.click` at the element's centre — the direct
    // Input path with no actionability waiting (same as
    // `playwright-click.mjs` group 2).
    const disCentre = await page.evaluate(() => {
      const r = document.getElementById('dis').getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
    });
    await page.mouse.click(disCentre.x, disCentre.y);
    const s6 = await state();
    check('click-disabled-no-focus', s6.active === 'btn' &&
      s6.c.dis.focus === 0, JSON.stringify(s6));

    // 7. mousedown preventDefault → click does NOT focus.
    await page.evaluate(() => { window.__block = true; });
    await page.click('#a');
    const s7 = await state();
    check('mousedown-preventdefault-blocks-focus', s7.active === 'btn' &&
      s7.c.a.focus === 1, JSON.stringify(s7));

    // 8. Unblocked re-click focuses A; a second click on the already
    // focused A fires no second focus/focusin (ptr_eq no-op).
    await page.evaluate(() => { window.__block = false; });
    await page.click('#a');
    const s8a = await state();
    await page.click('#a');
    const s8b = await state();
    check('reclick-focused-no-second-focus', s8a.active === 'a' &&
      s8a.c.a.focus === 2 && s8a.c.a.focusin === 2 && s8b.c.a.focus === 2 &&
      s8b.c.a.focusin === 2, JSON.stringify({ s8a, s8b }));

    // 9. JS el.click() never focuses (HTML §6.6.4 note verbatim —
    // "calling the `click()` method on an element ... won't cause
    // the element to get focused"); `dispatch_click` stays unfocused.
    await page.evaluate(() => { document.getElementById('b').click(); });
    const s9 = await state();
    check('js-click-no-focus', s9.active === 'a' && s9.c.b.focus === 1,
      JSON.stringify(s9));

    console.log(JSON.stringify({ ok: results.every((r) => r.ok), passed: results.filter((r) => r.ok).length, failed: results.filter((r) => !r.ok) }));
    if (!results.every((r) => r.ok)) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[click-focus-cdp] ERROR ${e?.message ?? e}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
