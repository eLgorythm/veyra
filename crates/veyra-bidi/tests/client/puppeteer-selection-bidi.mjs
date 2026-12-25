// Gate 3 (M58): Puppeteer over BiDi — the selection /
// TreeWalker / DOMRect / Document surface. Same surface as
// Gates 1–2, but through the REAL puppeteer-core client
// against the REAL BiDi server: `script.evaluate` for the
// Document / DOMRect / TreeWalker / isContentEditable
// checks, a JS-driven selection round-trip
// (`selectNodeContents` + `addRange` → `toString()` —
// Puppeteer has no `locator.selectText()`), and
// `page.screenshot()` (BiDi `captureScreenshot`).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-selection-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const pageHtml =
  `<html><head><title>Selection</title></head><body>` +
  `<p id="p">Hello world</p>` +
  `<div id="box" style="width:100px;height:50px">x</div>` +
  `<div id="e" contenteditable="true"><span id="c">x</span></div><div id="n">plain</div>` +
  `<div id="root"><div id="x"><p id="y">deep</p></div><p id="z">last</p></div>` +
  `</body></html>`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-selection-bidi] ${step} OK`);
};

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml);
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
    const page = await browser.newPage();
    await page.goto(origin, { timeout: 10000, waitUntil: 'domcontentloaded' });

    // 1. Document global shape.
    eq(await page.evaluate(() => typeof Document), 'function', '1 typeof Document');
    eq(await page.evaluate(() => document instanceof Document), true, '1 document instanceof Document');
    eq(await page.evaluate(() => document instanceof Node), true, '1 document instanceof Node');
    eq(await page.evaluate(() => document.constructor === HTMLDocument), true, '1 document.constructor');
    eq(await page.evaluate(() => Document.prototype.constructor === Document), true, '1 Document.prototype.constructor');
    eq(
      await page.evaluate(() => {
        try {
          new HTMLDocument();
          return 'no-throw';
        } catch (e) {
          return e.constructor.name + ':' + e.message;
        }
      }),
      'TypeError:Illegal constructor',
      '1 new HTMLDocument() throws (Document constructible M242)',
    );

    // 2. DOMRect: instanceof + numbers from the live layout,
    // construction + derived edges + toJSON + fromRect.
    eq(
      await page.evaluate(() => {
        const r = document.getElementById('box').getBoundingClientRect();
        return r instanceof DOMRect && r instanceof DOMRectReadOnly && r.width === 100 && r.height === 50;
      }),
      true,
      '2 getBoundingClientRect instanceof DOMRect, 100x50',
    );
    eq(
      await page.evaluate(() => {
        const r = new DOMRect(1, 2, 3, 4);
        return r.x === 1 && r.top === 2 && r.right === 4 && r.bottom === 6 && r instanceof DOMRectReadOnly;
      }),
      true,
      '2 new DOMRect values + derived edges',
    );
    eq(
      await page.evaluate(() => JSON.stringify(new DOMRect(1, 2, 3, 4).toJSON())),
      '{"x":1,"y":2,"width":3,"height":4,"top":2,"right":4,"bottom":6,"left":1}',
      '2 toJSON stringifies like Chrome',
    );
    eq(
      await page.evaluate(() => {
        const r = DOMRect.fromRect({ x: 5, y: 6, width: 7, height: 8 });
        return r instanceof DOMRect && r.x === 5 && r.bottom === 14;
      }),
      true,
      '2 DOMRect.fromRect',
    );
    eq(
      await page.evaluate(() => {
        const r = new DOMRectReadOnly(1, 2, 3, 4);
        r.x = 9;
        return r.x === 1 && r.right === 4;
      }),
      true,
      '2 DOMRectReadOnly fields stay read-only',
    );

    // 3. createTreeWalker: order + NodeFilter constants +
    // REJECT (subtree skipped) vs SKIP (subtree searched).
    eq(
      await page.evaluate(() => {
        const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT);
        const out = [];
        let n;
        while ((n = w.nextNode()) !== null) out.push(n.id);
        return JSON.stringify(out);
      }),
      '["x","y","z"]',
      '3 walker SHOW_ELEMENT order',
    );
    eq(await page.evaluate(() => NodeFilter.SHOW_ELEMENT), 1, '3 SHOW_ELEMENT is 1');
    eq(await page.evaluate(() => NodeFilter.SHOW_ALL), 4294967295, '3 SHOW_ALL is 0xFFFFFFFF');
    eq(await page.evaluate(() => NodeFilter.FILTER_REJECT), 2, '3 FILTER_REJECT is 2');
    eq(
      await page.evaluate(() => {
        const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT, {
          acceptNode(n) {
            return n.id === 'x' ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT;
          },
        });
        const out = [];
        let n;
        while ((n = w.nextNode()) !== null) out.push(n.id);
        return JSON.stringify(out);
      }),
      '["z"]',
      '3 REJECT skips the subtree',
    );
    eq(
      await page.evaluate(() => {
        const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT, {
          acceptNode(n) {
            return n.id === 'x' ? NodeFilter.FILTER_SKIP : NodeFilter.FILTER_ACCEPT;
          },
        });
        const out = [];
        let n;
        while ((n = w.nextNode()) !== null) out.push(n.id);
        return JSON.stringify(out);
      }),
      '["y","z"]',
      '3 SKIP searches the subtree',
    );

    // 4. JS-driven selection round-trip (Puppeteer has no
    // `locator.selectText()`): selectNodeContents + addRange,
    // then the Selection reads back. The anchor is the
    // ELEMENT (selectNodeContents anchors on (p, 0) →
    // (p, childCount)) — not the first text node.
    eq(
      await page.evaluate(() => {
        const r = document.createRange();
        r.selectNodeContents(document.getElementById('p'));
        window.getSelection().addRange(r);
        return window.getSelection().toString();
      }),
      'Hello world',
      '4 selection text after addRange',
    );
    eq(await page.evaluate(() => window.getSelection().rangeCount), 1, '4 rangeCount 1');
    eq(
      await page.evaluate(() => window.getSelection().anchorNode === document.getElementById('p')),
      true,
      '4 anchorNode is the paragraph element',
    );
    eq(await page.evaluate(() => window.getSelection().anchorOffset), 0, '4 anchorOffset 0');
    eq(await page.evaluate(() => window.getSelection().focusOffset), 1, '4 focusOffset 1');
    eq(
      await page.evaluate(() => window.getSelection() === document.getSelection()),
      true,
      '4 window and document return the same Selection',
    );
    eq(
      await page.evaluate(() => {
        const s = window.getSelection();
        s.removeAllRanges();
        return s.rangeCount === 0 && s.toString() === '' && s.isCollapsed;
      }),
      true,
      '4 removeAllRanges clears the selection',
    );

    // 5. BiDi screenshot (browsingContext.captureScreenshot):
    // PNG magic + non-trivial length.
    const shot = await page.screenshot({ encoding: 'binary' });
    if (!Buffer.isBuffer(shot) || shot.length < 1000) {
      fail('5 screenshot', `expected a PNG buffer >= 1000 bytes, got ${shot?.length}`);
    }
    if (!shot.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))) {
      fail('5 screenshot', 'screenshot is not a PNG');
    }
    console.error(`[puppeteer-selection-bidi] 5 screenshot OK (${shot.length} bytes)`);

    // 6. isContentEditable: the flag itself + inheritance.
    eq(await page.evaluate(() => document.getElementById('e').isContentEditable), true, '6 contenteditable element true');
    eq(await page.evaluate(() => document.getElementById('c').isContentEditable), true, '6 plain child inherits true');
    eq(await page.evaluate(() => document.getElementById('n').isContentEditable), false, '6 plain div false');
    eq(await page.evaluate(() => document.body.isContentEditable), false, '6 body false');

    await browser.close();
  } finally {
    server.kill('SIGTERM');
    fixture.close();
  }
  console.log(JSON.stringify({ ok: true, steps: 6 }));
}

main().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
