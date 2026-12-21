// Gate 1 (M87): Puppeteer over BiDi — `calc()` + `CSS.supports`,
// Tier 1. The same assertions as Gate 1 (cdp-calc.mjs), driven
// over BiDi.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture server (127.0.0.1, no live sites) serves one
// page with a 200px container and calc-styled children.
//
// Assertions (plan §2, 20 total): (1) 2, (2) 9, (3) 4, (4) 2,
// (5) 3. See cdp-calc.mjs header for the group (3) plan
// deviation (font-size 8px proven via `calc(2em)` layout,
// not via `getComputedStyle`) and the group (4) deviation
// (no `width` / `fontSize` camelCase accessor — the gate
// asserts via `getPropertyValue`).
//
// Usage: node puppeteer-calc-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Calc Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="wrap" style="width:200px">' +
  '<div id="a" style="width:calc(100% - 20px);height:10px"></div>' +
  '<div id="b" style="width:calc(50% + 10px);height:10px"></div>' +
  '<div id="c" style="width:50px;height:10px;margin-left:calc(10px * 2)"></div>' +
  '<div id="d" style="font-size:calc(16px / 2);width:calc(2em + 0px);height:10px"></div>' +
  '<div id="e" style="width:calc(100% - );height:10px"></div>' +
  '<div id="f" style="width:calc(1px / 0);height:10px"></div>' +
  '<div id="g" style="width:calc(10px * 1px);height:10px"></div>' +
  '</div></body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk
        .toString()
        .match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    // Puppeteer's goto waits for `document.readyState ===
    // "complete"` (M80).
    await page.goto(fixtureUrl, { timeout: 30_000 });

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-calc-bidi] ${step} OK`);
    };

    // (1) presence.
    const presence = await page.evaluate(() => [
      typeof CSS,
      typeof CSS.supports,
    ]);
    eq(presence[0], 'object', 'typeof CSS');
    eq(presence[1], 'function', 'typeof CSS.supports');

    // (2) supports — the M71 probe form first.
    const supports = await page.evaluate(() => [
      CSS.supports('width', 'calc(1px + 1px)'),
      CSS.supports('width', 'calc(100% - 20px)'),
      CSS.supports('width', 'calc(1px +)'),
      CSS.supports('width', 'banana'),
      CSS.supports('nosuchprop', '1px'),
      CSS.supports('width', '10px'),
      CSS.supports('(width: calc(1px + 1px))'),
      CSS.supports('(width: banana)'),
      CSS.supports('width: 10px'),
    ]);
    eq(supports[0], true, "supports('width','calc(1px + 1px)') (M71 probe form)");
    eq(supports[1], true, "supports('width','calc(100% - 20px)')");
    eq(supports[2], false, "supports('width','calc(1px +)')");
    eq(supports[3], false, "supports('width','banana')");
    eq(supports[4], false, "supports('nosuchprop','1px')");
    eq(supports[5], true, "supports('width','10px') (no regression)");
    eq(supports[6], true, "supports('(width: calc(1px + 1px))')");
    eq(supports[7], false, "supports('(width: banana)')");
    eq(supports[8], false, "supports('width: 10px') (bare declaration, no parens)");

    // (3) layout: rect widths off the real Engine.
    const layout = await page.evaluate(() => {
      const r = (id) => document.getElementById(id).getBoundingClientRect();
      return [
        r('a').width,
        r('b').width,
        r('c').x,
        r('d').width,
      ];
    });
    eq(layout[0], 180, 'width: calc(100% - 20px) in 200px container → 180');
    eq(layout[1], 110, 'width: calc(50% + 10px) → 110');
    eq(layout[2], 20, 'margin-left: calc(10px * 2) → rect x 20');
    eq(layout[3], 16, 'font-size: calc(16px / 2) → 8px, so width: calc(2em) → 16');

    // (4) serialization: calc survives getComputedStyle
    // space-joined, no commas. font-size serializes as the
    // DECLARED calc (Veyra's computed style stores declared
    // values — see the cdp-calc.mjs header note). Via
    // `getPropertyValue`: the camelCase surface
    // (`COMPUTED_CAMEL_PROPS`) has only 7 driver-read
    // properties — no `width` / `fontSize` accessor exists, so
    // `.width` is `undefined` (plan §2 group 4 as written
    // assumed it; recorded in the eval §2). `getPropertyValue`
    // is the any-property path and serializes through the same
    // `to_css`.
    const serial = await page.evaluate(() => {
      const a = document.getElementById('a');
      const d = document.getElementById('d');
      return [
        getComputedStyle(a).getPropertyValue('width'),
        getComputedStyle(d).getPropertyValue('font-size'),
      ];
    });
    eq(serial[0], 'calc(100% - 20px)', 'computed width serializes space-joined');
    eq(serial[1], 'calc(16px / 2)', 'computed font-size is the declared calc');

    // (5) invalid calc is dropped: the declaration falls back
    // to `auto`, so a block child is the full container width.
    const invalid = await page.evaluate(() => {
      const r = (id) => document.getElementById(id).getBoundingClientRect();
      return [r('e').width, r('f').width, r('g').width];
    });
    eq(invalid[0], 200, 'width: calc(100% - ) dropped → auto = 200');
    eq(invalid[1], 200, 'width: calc(1px / 0) dropped → auto = 200');
    eq(invalid[2], 200, 'width: calc(10px * 1px) dropped → auto = 200');

    console.error('[puppeteer-calc-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-calc-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
