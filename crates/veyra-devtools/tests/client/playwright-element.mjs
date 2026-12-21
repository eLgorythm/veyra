// Gate 1 (M54): Playwright over CDP — global Element /
// HTMLElement / HTML*Element constructors + document.createRange
// + HTMLImageElement bindings.
//
// connectOverCDP -> newPage -> goto(local fixture) ->
// (1) typeof / instanceof / prototype-chain / Illegal
//     constructor checks through `page.evaluate`;
// (2) `page.$('text=Para One')` / `page.getByText('Para One')`
//     GREEN — the driver's `isVisibleTextNode` calls
//     `document.createRange()`, `selectNode`, `getBoundingClientRect`
//     and `setStart(document, 0)` end to end;
// (3) img `complete` + `naturalWidth` / `naturalHeight` — a
//     good 1×1 data: PNG, a 404 image, a no-src image, and a
//     src-set-after-load image;
// (4) the M38 §3 deviation is closed: `div.value = x` creates
//     an OWN property; `input.value` still works.
//
// Usage: node playwright-element.mjs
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

// 1×1 transparent PNG — the VALID RGBA one from the loader
// test (`loader.rs:1410`), NOT the `cdp-preload.mjs:57`
// fixture: that PNG is CORRUPT (its zlib stream fails the
// Adler-32 check and its IDAT CRC is wrong — confirmed with
// zlib + PIL), so it decodes to nothing and `complete` would
// read `true` with natural size 0 for the wrong reason.
// (The preload fixture itself is untouched: its gate only
// measures fetch timing, which does not depend on decode.)
const PNG_1X1_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

const fixtureHtml =
  '<!doctype html><title>Veyra Element Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="app"><p id="para">Para One</p><p id="para2">Para Two</p>' +
  '<div id="hidden" style="display:none">Hidden</div>' +
  '<input id="inp" type="text" value="v0">' +
  '<textarea id="ta">ta0</textarea>' +
  `<img id="good" src="data:image/png;base64,${PNG_1X1_B64}">` +
  '<img id="broken" src="/missing.png">' +
  '<img id="nosrc"><img id="late">' +
  "<script>document.getElementById('late').src = '/missing2.png';</script>" +
  '</div></body>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/missing.png' || req.url === '/missing2.png') {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('nope');
    return;
  }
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

const ok = (step) => console.error(`[playwright-element] ${step} OK`);

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });

  // 1. Globals, instanceof, prototype chain, Illegal
  // constructor — one evaluate returning a JSON report.
  const globals = await page.evaluate(() => {
    const div = document.getElementById('para');
    const input = document.getElementById('inp');
    const img = document.getElementById('good');
    const throws = (fn) => {
      try {
        fn();
        return null;
      } catch (e) {
        return String(e);
      }
    };
    return {
      typeofs: [
        typeof Element,
        typeof HTMLElement,
        typeof HTMLDivElement,
        typeof HTMLInputElement,
        typeof HTMLTextAreaElement,
        typeof HTMLImageElement,
        typeof HTMLUnknownElement,
        typeof Range,
      ],
      instanceofs: [
        div instanceof HTMLParagraphElement,
        div instanceof HTMLElement,
        div instanceof Element,
        div instanceof Node,
        input instanceof HTMLInputElement,
        input instanceof HTMLTextAreaElement,
        img instanceof HTMLImageElement,
        document.createElement('weirdtag') instanceof HTMLUnknownElement,
        document instanceof Element,
      ],
      chain: [
        Object.getPrototypeOf(div) === HTMLParagraphElement.prototype,
        Object.getPrototypeOf(HTMLParagraphElement.prototype) === HTMLElement.prototype,
        Object.getPrototypeOf(HTMLElement.prototype) === Element.prototype,
        Object.getPrototypeOf(Element.prototype) === Node.prototype,
        HTMLParagraphElement.prototype.constructor === HTMLParagraphElement,
        Element.prototype.constructor === Element,
        Range.prototype.constructor === Range,
      ],
      illegal: [
        throws(() => new Element()),
        throws(() => Element()),
        throws(() => new HTMLDivElement()),
        throws(() => new HTMLElement()),
      ],
      rangeConstructs: (() => {
        const r = new Range();
        return r instanceof Range && r.collapsed && r.startContainer === document;
      })(),
      rangePlainThrows: throws(() => Range()),
      shadowRoots: [
        div.shadowRoot,
        input.shadowRoot,
        img.shadowRoot,
      ],
    };
  });
  const expect = (step, got, want) => {
    if (JSON.stringify(got) !== JSON.stringify(want)) {
      fail(step, `expected ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
    }
    ok(step);
  };
  expect('globals typeof', globals.typeofs, ['function', 'function', 'function', 'function', 'function', 'function', 'function', 'function']);
  expect('globals instanceof', globals.instanceofs, [true, true, true, true, true, false, true, true, false]);
  expect('globals chain', globals.chain, [true, true, true, true, true, true, true]);
  expect(
    'globals illegal',
    globals.illegal.map((e) => e !== null && e.includes('Illegal constructor')),
    [true, true, true, true],
  );
  if (!globals.rangeConstructs) fail('globals range', 'new Range() did not construct at the document root');
  ok('globals range');
  if (!globals.rangePlainThrows || !globals.rangePlainThrows.includes('TypeError')) {
    fail('globals range plain', `expected a TypeError, got ${JSON.stringify(globals.rangePlainThrows)}`);
  }
  ok('globals range plain');
  expect('globals shadowRoot', globals.shadowRoots, [null, null, null]);

  // 2. The driver's text engine: `page.$('text=...')` and
  // `getByText` — `isVisibleTextNode` → `document.createRange()`
  // → `selectNode` → `getBoundingClientRect` →
  // `setStart(document, 0)`, end to end.
  const textHandle = await page.$('text=Para One');
  if (!textHandle) fail('text selector', "page.$('text=Para One') returned null");
  const textTag = await textHandle.evaluate((el) => el.id);
  if (textTag !== 'para') fail('text selector', `expected #para, got #${textTag}`);
  ok('text selector');
  const byText = await page.getByText('Para Two');
  const byTextCount = await byText.count();
  if (byTextCount !== 1) fail('getByText', `expected 1 match, got ${byTextCount}`);
  const byTextId = await byText.first().evaluate((el) => el.id);
  if (byTextId !== 'para2') fail('getByText', `expected #para2, got #${byTextId}`);
  ok('getByText');
  // A hidden node's text IS matched by the text query — the
  // `text=` engine returns the smallest element containing
  // the text and has NO visibility filter (`elementMatchesText`
  // in the driver checks text only; visibility lives in
  // `isElementVisible`, used by `isVisible()` / actions, not
  // by the query). So this asserts the handle IS returned —
  // and that `isVisible()` separately reports it hidden.
  const hiddenHandle = await page.$('text=Hidden');
  if (!hiddenHandle) fail('text hidden', "page.$('text=Hidden') returned null (the text engine matches hidden text too)");
  const hiddenId = await hiddenHandle.evaluate((el) => el.id);
  if (hiddenId !== 'hidden') fail('text hidden', `expected #hidden, got #${hiddenId}`);
  ok('text hidden');
  if (await page.locator('#hidden').isVisible()) fail('isVisible hidden', '#hidden (display:none) reported visible');
  if (!(await page.locator('#para').isVisible())) fail('isVisible para', '#para reported hidden');
  ok('isVisible');

  // 3. Range rects through the driver: visible → non-empty,
  // hidden → zeros; getClientRects is an array of one.
  const rects = await page.evaluate(() => {
    const r = document.createRange();
    r.selectNodeContents(document.getElementById('para'));
    const a = r.getBoundingClientRect();
    const b = document.getElementById('para').getBoundingClientRect();
    const h = document.createRange();
    h.selectNodeContents(document.getElementById('hidden'));
    const hz = h.getBoundingClientRect();
    return {
      visible: [a.width > 0, a.height > 0, a.x === b.x, a.y === b.y, a.width === b.width],
      hidden: [hz.width, hz.height, hz.x, hz.y],
      clientRectsLen: document.getElementById('para').getClientRects().length,
      rangeClientRectsLen: r.getClientRects().length,
      hiddenClientRectsLen: document.getElementById('hidden').getClientRects().length,
      rangeText: r.toString(),
    };
  });
  expect('range rect visible', rects.visible, [true, true, true, true, true]);
  expect('range rect hidden', rects.hidden, [0, 0, 0, 0]);
  expect('range rects lens', [rects.clientRectsLen, rects.rangeClientRectsLen, rects.hiddenClientRectsLen], [1, 1, 0]);
  if (rects.rangeText !== 'Para One') fail('range toString', `expected "Para One", got ${JSON.stringify(rects.rangeText)}`);
  ok('range toString');

  // 4. img state through the driver.
  const imgs = await page.evaluate(() => {
    const g = document.getElementById('good');
    const b = document.getElementById('broken');
    const n = document.getElementById('nosrc');
    const l = document.getElementById('late');
    return {
      good: [g.complete, g.naturalWidth, g.naturalHeight],
      broken: [b.complete, b.naturalWidth, b.naturalHeight],
      nosrc: [n.complete, n.naturalWidth, n.src],
      late: [l.complete, l.naturalWidth, l.src.endsWith('/missing2.png')],
    };
  });
  expect('img good', imgs.good, [true, 1, 1]);
  expect('img broken', imgs.broken, [true, 0, 0]);
  expect('img nosrc', imgs.nosrc, [true, 0, '']);
  expect('img late', imgs.late, [true, 0, true]); // M211 dynamic img loads (404 -> complete)

  // 5. The M38 §3 deviation is closed: `div.value = x` is an
  // own property; `input.value` still goes through the model.
  const values = await page.evaluate(() => {
    const div = document.getElementById('para');
    div.value = 'x';
    const input = document.getElementById('inp');
    input.value = 'hello';
    return {
      divValue: div.value,
      divOwn: div.hasOwnProperty('value'),
      inputValue: input.value,
      inputType: input.type,
    };
  });
  expect('values', values, { divValue: 'x', divOwn: true, inputValue: 'hello', inputType: 'text' });

  console.log(JSON.stringify({ ok: true, steps: 5 }));
  await browser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail('exception', String(e && e.message ? e.message : e));
}
