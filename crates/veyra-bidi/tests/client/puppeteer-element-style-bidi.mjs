// Gate 1 (M95): Puppeteer over BiDi — `Element.style`, Tier 1.
// The same assertions as Gate 1 (cdp-element-style.mjs),
// driven over BiDi. The server is spawned here (debug
// `veyra bidi --port 0`; the port is parsed from its stdout)
// and killed in `finally`. The fixture server (127.0.0.1, no
// live sites) serves one page with an empty div (#a) and a
// pre-styled div (#b).
//
// Assertions (plan §2, 51 total): (1) 4, (2) 11, (3) 2, (4) 7,
// (5) 5, (6) 3, (7) 8, (8) 2, (9) 3, (10) 1, (11) 1, (12) 1,
// (13) 2.
//
// Usage: node puppeteer-element-style-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Element.style Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="a"></div>' +
  '<div id="b" style="color: green; width: 5px"></div>' +
  '</body></html>';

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
      console.error(`[puppeteer-element-style-bidi] ${step} OK`);
    };

    // (1) presence + type.
    eq(await page.evaluate(() => typeof document.getElementById('a').style), 'object', 'el.style is an object');
    eq(await page.evaluate(() => typeof document.createElement('div').style), 'object', 'detached el.style is an object');
    eq(await page.evaluate(() => document.createTextNode('x').style === undefined), true, 'style undefined on a text node');
    eq(await page.evaluate(() => document.style === undefined), true, 'style undefined on document');

    // (2) `in` — the M89 root cause, verbatim, plus the six
    // vendor names React 19.2.5 probes.
    eq(await page.evaluate(() => 'animation' in document.createElement('div').style), true, '"animation" in style (React probe)');
    for (const name of ['WebkitAnimation', 'MozAnimation', 'transition', 'WebkitTransition', 'MozTransition']) {
      eq(await page.evaluate((n) => n in document.createElement('div').style, name), true, `"${name}" in style`);
    }
    eq(await page.evaluate(() => 'foobar' in document.createElement('div').style), false, '"foobar" not in style');
    eq(await page.evaluate(() => 'backgroundColor' in document.createElement('div').style), true, '"backgroundColor" in style (unset)');
    eq(await page.evaluate(() => 'cssFloat' in document.createElement('div').style), true, '"cssFloat" in style');
    eq(await page.evaluate(() => 'color' in document.createElement('div').style), true, '"color" in style (unset)');
    eq(await page.evaluate(() => 'length' in document.createElement('div').style), true, '"length" in style (target own prop)');
    eq(await page.evaluate(() => 'cssText' in document.createElement('div').style), true, '"cssText" in style (target own prop)');

    // (3) unset properties read "".
    eq(await page.evaluate(() => document.getElementById('a').style.color), '', 'unset color reads ""');
    eq(await page.evaluate(() => document.getElementById('a').style.backgroundColor), '', 'unset backgroundColor reads ""');

    // (4) camelCase write → attribute → computed style. The
    // display write and the getComputedStyle read are separate
    // evaluates: inside one evaluate the computed-style map is
    // still the pre-write one.
    eq(await page.evaluate(() => { document.getElementById('a').style.color = 'red'; return document.getElementById('a').style.color; }), 'red', 'camelCase write reads back');
    eq(await page.evaluate(() => document.getElementById('a').getAttribute('style')), 'color: red', 'write lands in the style attribute');
    eq(await page.evaluate(() => { document.getElementById('a').style.width = '10px'; return document.getElementById('a').style.width; }), '10px', 'second camelCase write reads back');
    eq(await page.evaluate(() => { document.getElementById('a').style.display = 'none'; return true; }), true, 'write display none');
    eq(await page.evaluate(() => getComputedStyle(document.getElementById('a')).display), 'none', 'computed style reflects the inline write');
    eq(await page.evaluate(() => { document.getElementById('a').style.display = 'block'; return true; }), true, 'write display block');
    eq(await page.evaluate(() => getComputedStyle(document.getElementById('a')).display), 'block', 'computed style reflects the second write');

    // (5) methods.
    eq(
      await page.evaluate(() => { const s = document.getElementById('a').style; s.setProperty('background-color', 'blue', 'important'); return s.getPropertyValue('background-color') + '|' + s.getPropertyPriority('background-color'); }),
      'blue|important',
      'setProperty important + getPropertyPriority',
    );
    eq(await page.evaluate(() => document.getElementById('a').style.getPropertyPriority('color')), '', 'getPropertyPriority "" when not important');
    eq(await page.evaluate(() => document.getElementById('a').style.removeProperty('background-color')), 'blue', 'removeProperty returns the old value');
    eq(await page.evaluate(() => document.getElementById('a').style.getPropertyValue('background-color')), '', 'value gone after removeProperty');
    eq(await page.evaluate(() => document.getElementById('a').style.removeProperty('background-color')), '', 'removeProperty of an absent property returns ""');

    // (6) cssText.
    eq(await page.evaluate(() => { const s = document.getElementById('a').style; s.cssText = 'color: red; width: 10px'; return s.cssText; }), 'color: red; width: 10px', 'cssText round-trip');
    eq(await page.evaluate(() => document.getElementById('a').getAttribute('style')), 'color: red; width: 10px', 'cssText lands in the attribute');
    eq(await page.evaluate(() => { const s = document.getElementById('a').style; s.cssText = 'color: notacolor; width: 20px'; return s.cssText; }), 'width: 20px', 'cssText drops the invalid declaration');

    // (7) length / item / indexed access / Object.keys.
    eq(await page.evaluate(() => { document.getElementById('a').style.cssText = 'color: red; width: 10px'; return document.getElementById('a').style.length; }), 2, 'length 2');
    eq(await page.evaluate(() => document.getElementById('a').style.item(0)), 'color', 'item(0)');
    eq(await page.evaluate(() => document.getElementById('a').style.item(1)), 'width', 'item(1)');
    eq(await page.evaluate(() => document.getElementById('a').style.item(99)), '', 'item(99) is "" (MDN)');
    eq(await page.evaluate(() => document.getElementById('a').style[0]), 'color', 'style[0]');
    eq(await page.evaluate(() => document.getElementById('a').style[1]), 'width', 'style[1]');
    eq(await page.evaluate(() => document.getElementById('a').style[2] === undefined), true, 'style[2] is undefined');
    eq(await page.evaluate(() => JSON.stringify(Object.keys(document.getElementById('a').style))), '["0","1"]', 'Object.keys is the index list');

    // (8) invalid-value silent no-op (fresh element #c).
    eq(
      await page.evaluate(() => { const d = document.createElement('div'); d.id = 'c'; document.body.appendChild(d); d.style.color = 'notacolor'; d.style.setProperty('width', 'abc'); d.style.setProperty('foobar', '1px'); d.style.opacity = '2'; return d.getAttribute('style'); }),
      null,
      'invalid writes leave the attribute absent',
    );
    eq(await page.evaluate(() => document.getElementById('c').style.color), '', 'invalid write reads back ""');

    // (9) same-object identity + liveness.
    eq(await page.evaluate(() => document.getElementById('a').style === document.getElementById('a').style), true, 'same element, same style object');
    eq(await page.evaluate(() => document.getElementById('a').style === document.getElementById('b').style), false, 'different elements, different style objects');
    eq(
      await page.evaluate(() => { const a = document.getElementById('a'); const s = a.style; a.setAttribute('style', 'color: blue'); return s === a.style && s.color === 'blue'; }),
      true,
      'style object stays live across a direct setAttribute',
    );

    // (10) detached-element read/write.
    eq(
      await page.evaluate(() => { const d = document.createElement('div'); d.style.color = 'red'; d.style.width = '3px'; return d.style.color + '|' + d.style.width + '|' + d.getAttribute('style'); }),
      'red|3px|color: red; width: 3px',
      'detached div read/write',
    );

    // (11) custom properties via methods.
    eq(
      await page.evaluate(() => { const s = document.getElementById('b').style; s.setProperty('--x', '7px'); return s.getPropertyValue('--x') + '|' + ('--x' in s) + '|' + s.length; }),
      '7px|true|3',
      'custom property via setProperty/getPropertyValue/in/length',
    );

    // (12) Attributes MutationEvent on a style write.
    await page.evaluate(() => { window.__seen = []; const o = new MutationObserver(function (rs) { for (const r of rs) window.__seen.push(r.type + ':' + r.attributeName); }); o.observe(document.getElementById('b'), { attributes: true }); document.getElementById('b').style.color = 'purple'; });
    eq(
      await page.evaluate(async () => { await Promise.resolve(); await Promise.resolve(); return JSON.stringify(window.__seen); }),
      '["attributes:style"]',
      'style write records attributes:style',
    );

    // (13) empty value removes.
    eq(await page.evaluate(() => { document.getElementById('b').style.color = ''; return document.getElementById('b').getAttribute('style'); }), 'width: 5px; --x: 7px', 'empty assignment removes the property');
    eq(await page.evaluate(() => { document.getElementById('b').style.setProperty('width', ''); return document.getElementById('b').getAttribute('style'); }), '--x: 7px', 'setProperty empty value removes the property');

    console.error('[puppeteer-element-style-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-element-style-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
