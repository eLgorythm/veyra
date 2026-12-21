// Gate 1 (M55): Playwright over CDP — intrinsic form-control
// size. Unstyled controls in a plain fixture — every visible
// control's `boundingBox()` is non-zero with the EXACT Veyra
// numbers (M55 §0: ch = measure_text("0") = 8px at 16px with
// the engine's 0.5em fallback measurer, line-height 19.2px),
// `page.locator('#inp').fill('Elfan')` GREEN on the UNSTYLED
// input (the M38 failure, end to end — no explicit size in
// the fixture), and `isVisible()` true for the visible
// controls, false for the hidden input.
//
// Usage: node playwright-form-size.mjs
// Exit code 0 = the whole flow passed. Note: Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down (the server
// is not owned by the client); the script kills the server
// child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// ids in DOM order: inp, s10, s0, sabc, cb, rb, sub, sub2, res,
// cssw, ta, ta2, ta3, tah, b0, b1, sel, sel3, selm, hid.
const fixtureHtml =
  '<!doctype html><title>Veyra Form Size Fixture</title>' +
  '<body style="margin:0">' +
  '<input id="inp">' +
  '<input id="s10" size="10">' +
  '<input id="s0" size="0">' +
  '<input id="sabc" size="abc">' +
  '<input id="cb" type="checkbox">' +
  '<input id="rb" type="radio">' +
  '<input id="sub" type="submit" value="Go">' +
  '<input id="sub2" type="submit">' +
  '<input id="res" type="reset">' +
  '<input id="cssw" style="width:100px">' +
  '<textarea id="ta"></textarea>' +
  '<textarea id="ta2" cols="10" rows="3"></textarea>' +
  '<textarea id="ta3">hello</textarea>' +
  '<textarea id="tah" style="height:50px"></textarea>' +
  '<button id="b0"></button>' +
  '<button id="b1">Btn</button>' +
  '<select id="sel"><option>one</option><option>longer option text</option></select>' +
  '<select id="sel3" size="3"><option>one</option><option>longer option text</option></select>' +
  '<select id="selm" multiple><option>one</option><option>longer option text</option></select>' +
  '<input id="hid" type="hidden">' +
  '</body>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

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
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

const fail = (step, message) => {
  console.error(`FAIL ${step}: ${message}\nserver stdout: ${serverOut}\nserver stderr=${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

const ok = (step) => console.error(`[playwright-form-size] ${step} OK`);

const approx = (a, b, tol = 0.05) => Math.abs(a - b) <= tol;

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });

  // 1. Exact Veyra boxes + displays, one evaluate returning a
  // JSON report. ch = 8px, line-height = 19.2px (M55 §0).
  const boxes = await page.evaluate(() => {
    const ids = ['inp', 's10', 's0', 'sabc', 'cb', 'rb', 'sub', 'sub2', 'res', 'cssw',
      'ta', 'ta2', 'ta3', 'tah', 'b0', 'b1', 'sel', 'sel3', 'selm', 'hid'];
    const out = {};
    for (const id of ids) {
      const el = document.getElementById(id);
      const r = el.getBoundingClientRect();
      out[id] = {
        w: r.width,
        h: r.height,
        display: window.getComputedStyle(el).display,
      };
    }
    return out;
  });
  const ch = 8;
  const lh = 19.2;
  // [width, height, display]; select width is the SUM of the
  // option widths (24 + 144 = 168) — Veyra lays the options
  // out inline on one line (see Gate 0 note in layout.rs).
  const want = {
    inp: [20 * ch, lh, 'inline-block'],
    s10: [10 * ch, lh, 'inline-block'],
    s0: [20 * ch, lh, 'inline-block'],
    sabc: [20 * ch, lh, 'inline-block'],
    cb: [13, 13, 'inline-block'],
    rb: [13, 13, 'inline-block'],
    sub: [2 * ch, lh, 'inline-block'],
    sub2: [6 * ch, lh, 'inline-block'],
    res: [5 * ch, lh, 'inline-block'],
    cssw: [100, lh, 'inline-block'],
    ta: [20 * ch, 2 * lh, 'inline-block'],
    ta2: [10 * ch, 3 * lh, 'inline-block'],
    ta3: [20 * ch, 2 * lh, 'inline-block'],
    tah: [20 * ch, 50, 'inline-block'],
    b0: [2 * ch, lh, 'inline-block'],
    b1: [3 * ch, lh, 'inline-block'],
    sel: [168, lh, 'inline-block'],
    sel3: [168, 3 * lh, 'inline-block'],
    selm: [168, 4 * lh, 'inline-block'],
    hid: [0, 0, 'none'],
  };
  for (const [id, [w, h, display]] of Object.entries(want)) {
    const got = boxes[id];
    if (!approx(got.w, w) || !approx(got.h, h) || got.display !== display) {
      fail('boxes', `#${id}: expected ${w}x${h} display=${display}, got ${got.w}x${got.h} display=${got.display}`);
    }
  }
  ok('boxes');
  // Sane proportions, stated independently of the exact
  // numbers: input wider than tall, textarea taller than
  // input, checkbox square.
  const b = boxes;
  if (!(b.inp.w > b.inp.h)) fail('proportions', 'input is not wider than tall');
  if (!(b.ta.h > b.inp.h && b.ta.w === b.inp.w)) fail('proportions', 'textarea is not taller than input at the same width');
  if (!(b.cb.w === b.cb.h)) fail('proportions', 'checkbox is not square');
  ok('proportions');

  // 2. `isVisible()` — true for the visible controls, false
  // for the hidden input.
  for (const id of ['inp', 'ta', 'sel', 'b1', 'cb']) {
    if (!(await page.locator(`#${id}`).isVisible())) fail('isVisible', `#${id} reported hidden`);
  }
  if (await page.locator('#hid').isVisible()) fail('isVisible', '#hid (type=hidden) reported visible');
  ok('isVisible');

  // 3. The M38 failure, end to end: `fill()` on the UNSTYLED
  // input — before M55 the driver called it "not visible"
  // (800x0 box) and fill failed. No explicit size anywhere
  // in this fixture.
  await page.locator('#inp').fill('Elfan');
  const filled = await page.locator('#inp').inputValue();
  if (filled !== 'Elfan') fail('fill input', `expected "Elfan", got ${JSON.stringify(filled)}`);
  ok('fill input');
  await page.locator('#ta').fill('hello world');
  const taFilled = await page.locator('#ta').inputValue();
  if (taFilled !== 'hello world') fail('fill textarea', `expected "hello world", got ${JSON.stringify(taFilled)}`);
  ok('fill textarea');

  console.log(JSON.stringify({ ok: true, steps: 3 }));
  await browser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail('exception', String(e && e.message ? e.message : e));
}
