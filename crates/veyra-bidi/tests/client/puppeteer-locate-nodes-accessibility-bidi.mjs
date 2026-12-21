// M164 gate: the `aria/` selector over BiDi — Puppeteer's
// `ARIAQueryHandler` drives `browsingContext.locateNodes`
// with the `accessibility` locator (verified in the installed
// puppeteer-core 25.19.0: `bidi/ElementHandle.js:191-192`
// sends `{type: 'accessibility', …}` via `frame.locateNodes`,
// and `common/AriaQueryHandler.js` parses
// `name[role="…"]`). Steps (plan §3 checks 15–16):
//   1. `page.$('aria/Save it[role="button"]')` -> the labelled
//      button (first in document order); `page.$$('aria/bar')`
//      -> both WPT divs; `page.$('aria/Nonexistent')` -> null.
//   2. `page.$('aria/Site header[role="banner"]')` -> the
//      header (implicit role through the client path).
//
// Strict: ANY step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line
// JSON summary, which the Rust integration test
// (`puppeteer_locate_nodes_accessibility_flow`) parses and
// asserts on. The server is spawned here (debug `veyra bidi
// --port 0`) and killed in `finally`.
//
// Usage: node puppeteer-locate-nodes-accessibility-bidi.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

// Same §3 fixture as the raw gate (plan §3): header with an
// implicit `banner` role, two WPT `banner` divs, a labelled
// button and a content-named button both called "Save it", a
// labelled checkbox, a plain div, a `display:none` banner,
// and an `#other` subtree.
const fixtureHtml =
  '<!doctype html><title>Locate AX</title>' +
  '<body><header aria-label="Site header">H</header>' +
  '<div role="banner" aria-label="bar">B1</div>' +
  '<div role="banner" aria-label="bar">B2</div>' +
  '<button id="save" aria-label="Save it">Save</button>' +
  '<button>Save it</button>' +
  '<input type="checkbox" aria-label="Remember me">' +
  '<div id="plain">x</div>' +
  '<div role="banner" style="display:none" aria-label="hidden banner">HB</div>' +
  '<div id="other"><button id="otherbtn" aria-label="Other save">Other</button><span>other text</span></div></body>';

function fail(message) {
  throw new Error(message);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (chunk) => {
    serverErr += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const match = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverErr}`));
    });
  });
  console.error(`[puppeteer-locate-nodes-accessibility-bidi] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const page = await browser.newPage();
    await page.goto(fixtureUrl);

    // 1. aria/ with role: the labelled button is first in
    // document order; both WPT divs by name alone; a name
    // that matches nothing is null (not an error).
    const save = await page.$('aria/Save it[role="button"]');
    if (!save) fail("page.$('aria/Save it[role=\"button\"]') returned null");
    const saveId = await save.evaluate((el) => el.id);
    if (saveId !== 'save') {
      fail(`aria/Save it[role="button"] id is ${JSON.stringify(saveId)}, expected "save" (the labelled button first)`);
    }
    const bars = await page.$$('aria/bar');
    if (bars.length !== 2) fail(`page.$$('aria/bar') returned ${bars.length} handles, expected 2`);
    const barTexts = [];
    for (const bar of bars) {
      barTexts.push(await page.evaluate((el) => el.textContent, bar));
    }
    if (barTexts.join(',') !== 'B1,B2') {
      fail(`page.$$('aria/bar') texts are ${JSON.stringify(barTexts)}, expected ["B1","B2"]`);
    }
    const none = await page.$('aria/Nonexistent');
    if (none !== null) fail(`page.$('aria/Nonexistent') is not null`);

    // 2. Implicit role through the client path: the header's
    // `banner` role comes from HTML-AAM, not an attribute.
    const header = await page.$('aria/Site header[role="banner"]');
    if (!header) fail("page.$('aria/Site header[role=\"banner\"]') returned null");
    const headerTag = await header.evaluate((el) => el.tagName);
    if (headerTag !== 'HEADER') {
      fail(`aria/Site header[role="banner"] tag is ${headerTag}, expected HEADER`);
    }

    console.log(JSON.stringify({ ok: true, steps: 2 }));
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {
        // Already closed by the server going away, or vice
        // versa — the kill below is belt-and-braces.
      }
    }
    server.kill('SIGKILL');
    fixture.close();
  }
}

main().catch((err) => {
  console.error(`[puppeteer-locate-nodes-accessibility-bidi] FAIL: ${err && err.stack ? err.stack : err}`);
  process.exit(1);
});
