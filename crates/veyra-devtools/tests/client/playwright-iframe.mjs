// Gate (M179, CDP): iframe Tier 1 same-origin nested browsing
// context. Twin of puppeteer-iframe-bidi.mjs (same fixture,
// same checks; transport-specific tail differs).
//
// Checks: src same-origin load + contentDocument read + child
// script ran; srcdoc; about:blank; contentWindow identity +
// window.frames/length + numeric index; cross-origin
// contentDocument === null + contentWindow present + location
// href SecurityError; load event on the iframe element; src
// setter navigates; nested iframe; name reflect; frame
// evaluate via page.frames(); Page.getFrameTree childFrames;
// removal discards the context (frames shrink).
// Nondiscriminating: main title + createElement typeof.
//
// Usage: node playwright-iframe.mjs
// Exit 0 = all assertions passed; exit 1 = failure.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const frameHtml =
  '<!doctype html><html><head><title>Child Frame</title></head><body>' +
  '<p id="msg">child-body</p>' +
  '<iframe id="nested" src="/nested.html"></iframe>' +
  '<script>window.__childRan = 41 + 1;</script></body></html>';
const frame2Html =
  '<!doctype html><html><head><title>Child Two</title></head>' +
  '<body>second</body></html>';
const nestedHtml =
  '<!doctype html><html><head><title>Nested</title></head>' +
  '<body>nested-body</body></html>';

function makeFixture(crossBase) {
  return http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    res.writeHead(200, { 'content-type': 'text/html' });
    if (url.pathname === '/frame.html') return res.end(frameHtml);
    if (url.pathname === '/frame2.html') return res.end(frame2Html);
    if (url.pathname === '/nested.html') return res.end(nestedHtml);
    if (url.pathname === '/cross.html') {
      return res.end(
        '<!doctype html><title>Cross</title><body>cross-body' +
          '<script>window.__crossRan = true;</script></body>',
      );
    }
    res.end(
      '<!doctype html><html><head><title>Main Page</title>' +
        '<script>window.__loads = 0;</script></head><body>' +
        '<iframe id="f" name="kid" src="/frame.html" ' +
        'onload="window.__loads += 1"></iframe>' +
        '<iframe id="sd" srcdoc="<p>srcdoc-body</p>"></iframe>' +
        '<iframe id="blank"></iframe>' +
        `<iframe id="xo" src="${crossBase}/cross.html"></iframe>` +
        '</body></html>',
    );
  });
}

const cross = makeFixture('');
await new Promise((r) => cross.listen(0, '127.0.0.1', r));
const crossBase = `http://127.0.0.1:${cross.address().port}`;
const fixture = makeFixture(crossBase);
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${fixture.address().port}`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`no port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    else setTimeout(check, 50);
  };
  check();
});

const fail = (step, message) => { throw new Error(`FAIL ${step}: ${message}`); };
let passed = 0;
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  passed += 1;
  console.error(`[playwright-iframe] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    eq(await page.title(), 'Main Page', 'nd1 main title');
    eq(
      await page.evaluate(() => typeof document.createElement),
      'function',
      'nd2 createElement typeof',
    );

    eq(
      await page.evaluate(() => {
        const f = document.getElementById('f');
        const doc = f.contentDocument;
        if (!doc) return 'no-doc:' + String(doc);
        return doc.title + '|' + doc.getElementById('msg').textContent;
      }),
      'Child Frame|child-body',
      '1 src same-origin contentDocument',
    );
    eq(
      await page.evaluate(() => {
        const f = document.getElementById('f');
        return String(f.contentWindow && f.contentWindow.__childRan);
      }),
      '42',
      '2 child script ran',
    );
    eq(
      await page.evaluate(() => {
        const doc = document.getElementById('sd').contentDocument;
        return doc ? doc.body.textContent.trim() : 'no-doc';
      }),
      'srcdoc-body',
      '3 srcdoc contentDocument',
    );
    eq(
      await page.evaluate(() => {
        const doc = document.getElementById('blank').contentDocument;
        return doc ? doc.URL + '|' + String(!!doc.body) : 'no-doc';
      }),
      'about:blank|true',
      '4 about:blank contentDocument',
    );
    eq(
      await page.evaluate(() => {
        const f = document.getElementById('f');
        return [
          f.contentWindow === f.contentWindow,
          window.length,
          window[0] === f.contentWindow,
          window.frames === window,
          f.name,
          f.contentWindow.name,
          f.src.endsWith('/frame.html'),
        ].join('|');
      }),
      'true|4|true|true|kid|kid|true',
      '5 contentWindow identity + frames/length/name/src',
    );
    eq(
      await page.evaluate(() => {
        const xo = document.getElementById('xo');
        let hrefErr = 'none';
        try { void xo.contentWindow.location.href; } catch (e) { hrefErr = e.name; }
        return [
          String(xo.contentDocument),
          String(!!xo.contentWindow),
          hrefErr,
          String(xo.contentWindow.closed),
        ].join('|');
      }),
      'null|true|SecurityError|false',
      '6 cross-origin blocked, contentWindow present',
    );
    eq(
      await page.evaluate(() => window.__loads >= 1),
      true,
      '7 load event fired on iframe element',
    );
    eq(
      await page.evaluate(() => {
        const nested = document.getElementById('f').contentDocument
          .getElementById('nested');
        const doc = nested && nested.contentDocument;
        return doc ? doc.title + '|' + doc.body.textContent.trim() : 'no-nested';
      }),
      'Nested|nested-body',
      '8 nested iframe',
    );

    // frame evaluate through page.frames()
    const childFrame = page.frames().find((fr) => fr.url().includes('/frame.html'));
    eq(!!childFrame, true, '9 page.frames() sees child');
    eq(
      childFrame ? await childFrame.evaluate(() => document.title + ':' + window.__childRan) : 'none',
      'Child Frame:42',
      '10 frame.evaluate into child',
    );

    // Page.getFrameTree childFrames via raw CDP session
    const cdp = await page.context().newCDPSession(page);
    const tree = await cdp.send('Page.getFrameTree');
    const kids = tree.frameTree.childFrames || [];
    eq(kids.length, 4, '11 getFrameTree childFrames count');
    eq(
      kids.some((k) => k.frame.url.includes('/frame.html')),
      true,
      '12 getFrameTree child url',
    );

    // src setter navigates
    await page.evaluate(() => {
      document.getElementById('f').src = '/frame2.html';
    });
    await page.waitForFunction(
      () => document.getElementById('f').contentDocument.title === 'Child Two',
      null,
      { timeout: 10_000 },
    );
    eq(true, true, '13 src setter navigates');

    // removal discards
    const before = page.frames().length;
    await page.evaluate(() => document.getElementById('f').remove());
    await page.waitForFunction(
      () => window.length === 3,
      null,
      { timeout: 10_000 },
    );
    eq(page.frames().length < before, true, '14 removal discards context');

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-iframe] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
  cross.close();
}
process.exit(code);
