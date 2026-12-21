// Gate 1 (M53): the REAL puppeteer-core client against the
// REAL BiDi server — the DOM selector flow over BiDi, tested
// for the FIRST time (`page.$`/`$$` go through `#document()`
// = `mainRealm().evaluateHandle(() => document)` + in-page
// `querySelector` via `script.callFunction` with `{handle}`
// args). Steps:
//   1. `page.$('#x')` -> ElementHandle -> `evaluate(el =>
//      el.textContent)`.
//   2. `page.$$('li')` -> 3 handles in document order.
//   3. `page.$eval` / `page.$$eval`.
//   4. `page.$` with `::-p-text(...)` — M54 (was BLOCKED on
//      the global `Element`; now `typeof Element` is
//      `"function"`): Puppeteer's injected
//      `textQuerySelectorAll` does `node instanceof Element`,
//      and the innerText locator finds the paragraph.
//   5. `page.mainFrame().frameElement()` -> `null` (no parent
//      frame — returns null WITHOUT calling locateNodes).
//   6. `elementHandle.evaluate` on a `page.$` result.
//   7. queryAXTree WORKS now (M164 — the accessibility
//      locator is implemented): a non-matching query resolves
//      to an empty iterable without throwing, and a matching
//      query yields the element itself (start-node self-match
//      through the client path).
//
// Strict: ANY step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line
// JSON summary, which the Rust integration test
// (`puppeteer_locate_nodes_flow`) parses and asserts on.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-locate-nodes-bidi.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Locate</title>' +
  '<body><div id="x" class="box">Hello <span>World</span></div>' +
  '<ul><li>one</li><li>two</li><li>three</li></ul>' +
  '<div id="nested"><p>Para One</p><p>Para Two</p></div></body>';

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
  console.error(`[puppeteer-locate-nodes-bidi] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const page = await browser.newPage();
    await page.goto(fixtureUrl);

    // 1. page.$('#x') -> handle -> evaluate textContent.
    const x = await page.$('#x');
    if (!x) fail('page.$(\'#x\') returned null');
    const xText = await page.evaluate((el) => el.textContent, x);
    if (xText !== 'Hello World') fail(`page.$('#x') textContent is ${JSON.stringify(xText)}, expected "Hello World"`);

    // 2. page.$$('li') -> 3 handles in document order.
    const items = await page.$$('li');
    if (items.length !== 3) fail(`page.$$('li') returned ${items.length} handles, expected 3`);
    const itemTexts = [];
    for (const item of items) {
      itemTexts.push(await page.evaluate((el) => el.textContent, item));
    }
    if (itemTexts.join(',') !== 'one,two,three') {
      fail(`page.$$('li') texts are ${JSON.stringify(itemTexts)}, expected ["one","two","three"]`);
    }

    // 3. $eval / $$eval.
    const xEval = await page.$eval('#x', (el) => el.textContent);
    if (xEval !== 'Hello World') fail(`$eval('#x') is ${JSON.stringify(xEval)}`);
    const allEval = await page.$$eval('li', (els) => els.map((e) => e.textContent).join(','));
    if (allEval !== 'one,two,three') fail(`$$eval('li') is ${JSON.stringify(allEval)}`);

    // 4. ::-p-text(...) — M54: the global `Element` exists
    // now, so Puppeteer's injected `textQuerySelectorAll`
    // (`node instanceof Element`) runs and the innerText
    // locator finds the paragraph.
    const pText = await page.$('::-p-text(Para One)');
    if (!pText) fail("page.$('::-p-text(Para One)') returned null");
    const pTextContent = await page.evaluate((el) => el.textContent, pText);
    if (pTextContent !== 'Para One') {
      fail(`::-p-text handle textContent is ${JSON.stringify(pTextContent)}, expected "Para One"`);
    }

    // 5. frameElement() on the top frame -> null (no
    // locateNodes call at all — no parent frame).
    const frameEl = await page.mainFrame().frameElement();
    if (frameEl !== null) fail(`frameElement() is not null: ${JSON.stringify(frameEl)}`);

    // 6. elementHandle.evaluate on a page.$ result.
    const xId = await x.evaluate((el) => el.id);
    if (xId !== 'x') fail(`elementHandle.evaluate id is ${JSON.stringify(xId)}, expected "x"`);
    const xClass = await x.evaluate((el) => el.className);
    if (xClass !== 'box') fail(`elementHandle.evaluate className is ${JSON.stringify(xClass)}, expected "box"`);

    // 7. queryAXTree WORKS now (M164): a non-matching query
    // resolves to an empty iterable — no throw — and a
    // matching query yields the element itself.
    const axNone = [];
    for await (const node of x.queryAXTree('x', 'button')) {
      axNone.push(node);
    }
    if (axNone.length !== 0) {
      fail(`queryAXTree('x', 'button') yielded ${axNone.length} nodes, expected 0`);
    }
    // #x is a div: role `generic`, name `` (`generic` is
    // name-prohibited). The query starts AT #x, so #x itself
    // matches — and so does its `<span>` child (also generic
    // and nameless), which comes second in document order.
    const axSelf = [];
    for await (const node of x.queryAXTree('', 'generic')) {
      axSelf.push(node);
    }
    if (axSelf.length !== 2) {
      fail(`queryAXTree('', 'generic') yielded ${axSelf.length} nodes, expected 2 (#x + its span)`);
    }
    const axSelfId = await axSelf[0].evaluate((el) => el.id);
    if (axSelfId !== 'x') fail(`queryAXTree self-match first node id is ${JSON.stringify(axSelfId)}, expected "x"`);
    const axSelfTag = await axSelf[1].evaluate((el) => el.tagName);
    if (axSelfTag !== 'SPAN') fail(`queryAXTree self-match second node is ${axSelfTag}, expected SPAN`);

    console.log(JSON.stringify({ ok: true, steps: 7 }));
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
  console.error(`[puppeteer-locate-nodes-bidi] FAIL: ${err && err.stack ? err.stack : err}`);
  process.exit(1);
});
