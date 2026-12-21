// Gate 1 (M106): Puppeteer over BiDi — inline event-handler
// content attributes (`onclick="..."` etc., lazy compile at
// dispatch, Tier 1 scope: global + `this` + `event` param).
//
// Assertions (all on ONE page load, one fixture — no reloads,
// no `waitForSelector`: the M105 BiDi isolated-realm gap means
// `waitForSelector` fails after a second navigation, and a
// second-nav `page.click` would hit the same dead realm):
//   (1) parser `onclick` fires on a driver click, with
//       `this` = the element, `event.type`, `event.target`;
//   (2) parent `onclick` fires once on a bubbled click;
//   (3) `removeAttribute` unwires;
//   (4) `setAttribute` wires, and a later `setAttribute`
//       swaps the body;
//   (5) IDL override / `null` / re-`setAttribute` (most
//       recent writer wins; `null` does not reactivate);
//   (6) getter returns the compiled function, same identity;
//   (7) `addEventListener` + `onclick` both fire, inline
//       after (compiled at first dispatch); `removeEventListener`
//       cannot remove the inline handler;
//   (8) `oninput` fires on a dispatched `input` event;
//   (9) `onchange` fires via `page.select()`;
//   (10) SVG `rect` `onclick` fires via `el.click()`;
//   (11) syntax-error body never fires and does not break
//       other handlers;
//   (12) unknown `onmyevent` attribute never compiles.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-inline-handlers-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Inline Handlers Fixture</title>' +
  '</head><body style="margin:0">' +
  '<button id="btn" style="display:block;width:120px;height:40px" onclick="window.__log.push(\'attr-click:\' + this.id + \':\' + event.type + \':\' + event.target.id)">click me</button>' +
  '<div id="parent" onclick="window.__log.push(\'parent\')"><button id="child" style="display:block;width:120px;height:40px" onclick="window.__log.push(\'child\')">child</button></div>' +
  '<button id="swap" style="display:block;width:120px;height:40px" onclick="window.__log.push(\'v1\')">swap</button>' +
  '<button id="idl" style="display:block;width:120px;height:40px" onclick="window.__log.push(\'attr-idl\')">idl</button>' +
  '<button id="both" style="display:block;width:120px;height:40px" onclick="window.__log.push(\'inline\')">both</button>' +
  '<input id="inp" type="text" style="width:120px;height:30px" oninput="window.__log.push(\'input:\' + event.type)">' +
  '<select id="sel" onchange="window.__log.push(\'change:\' + this.value)"><option value="a">A</option><option value="b">B</option></select>' +
  '<svg width="120" height="40"><rect id="rect" x="5" y="5" width="100" height="30" onclick="window.__log.push(\'svg-click\')"></rect></svg>' +
  '<button id="bad" style="display:block;width:120px;height:40px" onclick="this is not valid js @@">bad</button>' +
  '<button id="unk" style="display:block;width:120px;height:40px" onmyevent="window.__log.push(\'unk\')">unk</button>' +
  '<script>window.__log = [];</script></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-inline-handlers-bidi] ${step} OK`);
};
const log = async (page) => page.evaluate(() => window.__log.join(','));
const resetLog = async (page) => page.evaluate(() => { window.__log = []; });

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
    await page.goto(`${base}/`, { timeout: 30_000 });

    // (1) Parser `onclick` fires on a driver click; `this` /
    // `event` / `target` are the element / event / target.
    await page.click('#btn');
    eq(await log(page), 'attr-click:btn:click:btn', '1 parser onclick fires on driver click');

    // (2) Parent `onclick` fires once on a bubbled click.
    await resetLog(page);
    await page.click('#child');
    eq(await log(page), 'child,parent', '2 parent onclick fires once on bubbled click');

    // (3) `removeAttribute` unwires.
    await page.evaluate(() => document.getElementById('parent').removeAttribute('onclick'));
    await resetLog(page);
    await page.click('#child');
    eq(await log(page), 'child', '3 removeAttribute unwires');

    // (4) `setAttribute` wires, and a later `setAttribute`
    // swaps the body.
    await page.evaluate(() => document.getElementById('swap').setAttribute('onclick', "window.__log.push('v2')"));
    await resetLog(page);
    await page.click('#swap');
    eq(await log(page), 'v2', '4a setAttribute wires');
    await page.evaluate(() => document.getElementById('swap').setAttribute('onclick', "window.__log.push('v3')"));
    await resetLog(page);
    await page.click('#swap');
    eq(await log(page), 'v3', '4b setAttribute swaps body');

    // (5) IDL override / `null` / re-`setAttribute`: most
    // recent writer wins; `null` does not reactivate.
    eq(
      await page.evaluate(() => {
        window.__f = function () { window.__log.push('idl'); };
        const el = document.getElementById('idl');
        el.onclick = window.__f;
        return el.onclick === window.__f;
      }),
      true,
      '5a IDL setter stores same function',
    );
    await resetLog(page);
    await page.click('#idl');
    eq(await log(page), 'idl', '5b IDL handler wins over attribute');
    eq(
      await page.evaluate(() => {
        const el = document.getElementById('idl');
        el.onclick = null;
        return el.onclick === null;
      }),
      true,
      '5c IDL null clears',
    );
    await resetLog(page);
    await page.click('#idl');
    eq(await log(page), '', '5d null does not reactivate attribute');
    await page.evaluate(() => document.getElementById('idl').setAttribute('onclick', "window.__log.push('attr2')"));
    await resetLog(page);
    await page.click('#idl');
    eq(await log(page), 'attr2', '5e later setAttribute re-activates');

    // (6) Getter returns the compiled function, same identity.
    eq(
      await page.evaluate(() => {
        const el = document.getElementById('btn');
        return typeof el.onclick === 'function' && el.onclick === el.onclick;
      }),
      true,
      '6 getter returns compiled function, same identity',
    );

    // (7) `addEventListener` + `onclick` both fire; the inline
    // handler counts as registered at first dispatch, so it
    // runs after the `addEventListener` entry.
    // `removeEventListener` cannot remove the inline handler.
    await page.evaluate(() => {
      window.__log = [];
      document.getElementById('both').addEventListener('click', function () { window.__log.push('ael'); });
    });
    await page.click('#both');
    eq(await log(page), 'ael,inline', '7a addEventListener + onclick both fire in order');
    await page.evaluate(() => {
      const el = document.getElementById('both');
      el.removeEventListener('click', el.onclick);
    });
    await page.click('#both');
    eq(await log(page), 'ael,inline,ael,inline', '7b removeEventListener cannot remove inline handler');

    // (8) `oninput` fires on a dispatched `input` event.
    await page.evaluate(() => {
      window.__log = [];
      document.getElementById('inp').dispatchEvent(new Event('input'));
    });
    eq(await log(page), 'input:input', '8 oninput fires on dispatched input event');

    // (9) `onchange` fires via `page.select()`.
    await resetLog(page);
    await page.select('#sel', 'b');
    eq(await log(page), 'change:b', '9 onchange fires via page.select');

    // (10) SVG `rect` `onclick` fires via `el.click()`.
    await page.evaluate(() => {
      window.__log = [];
      document.getElementById('rect').click();
    });
    eq(await log(page), 'svg-click', '10 SVG rect onclick fires via el.click');

    // (11) Syntax-error body never fires and does not break
    // other handlers (the once-recording is engine-tested).
    await resetLog(page);
    await page.click('#bad');
    eq(await log(page), '', '11a syntax-error body never fires');
    await page.click('#btn');
    eq(await log(page), 'attr-click:btn:click:btn', '11b other handlers still work after');

    // (12) Unknown `onmyevent` attribute never compiles.
    await page.evaluate(() => {
      window.__log = [];
      document.getElementById('unk').dispatchEvent(new Event('myevent'));
    });
    eq(await log(page), '', '12 unknown onmyevent never compiles');

    console.error('[puppeteer-inline-handlers-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-inline-handlers-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
