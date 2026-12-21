// Gate 1 (M103): Puppeteer over BiDi — XPath 1.0 Tier 1 via
// `document.evaluate` + `XPathResult`, and Puppeteer's
// `::-p-xpath()` selector (which uses the native
// `Document.evaluate` — `page.$x` / `waitForXPath` were
// removed in Puppeteer 22).
//
// Assertions:
//   (1) `::-p-xpath()` in `$` / `$$` / `$eval` /
//       `waitForSelector` / locator click + fill;
//   (2) the same direct `document.evaluate` matrix as the CDP
//       gate (Tier 1 patterns, iterator walk, snapshot +
//       single-node + scalar results, ANY_TYPE natural types,
//       all 10 constants, 5th-arg reuse, function resolver);
//   (3) the same throws (SyntaxError / TypeError /
//       NamespaceError).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-xpath-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra XPath Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="a" class="box">Alpha</div>' +
  '<div id="b" class="box wide">Beta <span>inner</span></div>' +
  '<ul id="list1"><li class="item">one</li><li class="item">two</li></ul>' +
  '<ul id="list2"><li class="item">three</li></ul>' +
  '<button id="go" type="button">Go now</button>' +
  '<input id="name" type="text" value="">' +
  '<div id="done">done</div>' +
  '<svg id="pic" xmlns="http://www.w3.org/2000/svg"><circle id="dot" r="5"/></svg>' +
  // The click target's handler is registered with
  // addEventListener: inline `onclick="..."` attributes are
  // not wired in Veyra (pre-existing gap, not an XPath issue —
  // proven by a diag: real click on an inline-onclick button
  // leaves window.__clicked undefined, addEventListener fires).
  '<script>document.getElementById("go").addEventListener("click", () => { window.__clicked = true; });</script>' +
  '<script>setTimeout(() => { const d = document.createElement("div"); d.id = "late"; d.textContent = "late"; document.body.appendChild(d); }, 300);</script>' +
  '</body></html>';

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
  console.error(`[puppeteer-xpath-bidi] ${step} OK`);
};

// Run `src` in the page and return the thrown error's name
// (`'no-throw'` when nothing threw).
const errName = async (page, src) =>
  page.evaluate((s) => {
    try {
      new Function(s)();
      return 'no-throw';
    } catch (e) {
      return e.name;
    }
  }, src);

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

    // (1) `::-p-xpath()` in $ / $$ / $eval / waitForSelector /
    // locator click + fill.
    const go = await page.$('::-p-xpath(//button[text()="Go now"])');
    if (!go) fail('1 $ xpath', 'button not found');
    await go.click();
    eq(await page.evaluate(() => window.__clicked === true), true, '1 $ xpath click');
    const items = await page.$$('::-p-xpath(//li[@class="item"])');
    eq(items.length, 3, '1 $$ xpath count');
    eq(
      await page.$eval('::-p-xpath(//li[1])', (el) => el.textContent),
      'one',
      '1 $eval xpath',
    );
    const done = await page.waitForSelector('::-p-xpath(//div[@id="done"])', {
      timeout: 30_000,
    });
    eq(await done.evaluate((el) => el.textContent), 'done', '1 waitForSelector existing node');
    // NOTE (pre-existing BiDi gap, NOT an XPath gap — proven by
    // a diag: the same failure hits a CSS `#late` selector):
    // `waitForSelector` on a node that does NOT exist yet fails
    // over BiDi with "promise did not settle after draining
    // jobs" — Puppeteer's WaitTask poller returns a promise
    // that only settles on a later frame/mutation, and Veyra's
    // `script.callFunction` gives up after one drain. The CDP
    // gate covers the late-node wait (it works over CDP).
    await page.locator('::-p-xpath(//input[@id="name"])').fill('Elfan');
    eq(await page.evaluate(() => document.getElementById('name').value), 'Elfan', '1 locator fill');

    // (2) Direct `document.evaluate` matrix (same as the CDP gate).
    const snapLen = async (expr) =>
      page.evaluate(
        (e) =>
          document.evaluate(e, document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null)
            .snapshotLength,
        expr,
      );
    eq(await snapLen("//div[@id='a']"), 1, "2 //div[@id='a']");
    eq(await snapLen("//*[@id='b']"), 1, "2 //*[@id='b']");
    eq(await snapLen("//*[text()='two']"), 1, "2 //*[text()='two']");
    eq(await snapLen("//button[contains(text(),'Go')]"), 1, '2 contains(text())');
    eq(await snapLen("//div[contains(@class,'wide')]"), 1, '2 contains(@class)');
    eq(await snapLen('//li/following-sibling::li'), 1, '2 following-sibling');
    eq(await snapLen('//li/ancestor::ul'), 2, '2 ancestor');
    eq(await snapLen('//li[position()=1]'), 2, '2 position()=1');
    eq(await snapLen('//li[position()=last()]'), 2, '2 position()=last()');
    eq(await snapLen("//li[@class='item' and text()='one']"), 1, '2 and');
    eq(await snapLen("//li[text()='one' or text()='three']"), 2, '2 or');
    eq(await snapLen("//input[@type!='text']"), 0, '2 !=');
    eq(await snapLen("//div[normalize-space()='Beta inner']"), 1, '2 normalize-space()');
    eq(await snapLen("//button[starts-with(text(),'Go')]"), 1, '2 starts-with()');
    eq(await snapLen('//table'), 0, '2 no match is empty');
    eq(
      await page.evaluate(() => {
        const r = document.evaluate(
          "//li[@class='item']",
          document,
          null,
          XPathResult.ORDERED_NODE_ITERATOR_TYPE,
          null,
        );
        const out = [];
        let n;
        while ((n = r.iterateNext())) out.push(n.textContent);
        return out.join('|') + '/' + String(r.iterateNext());
      }),
      'one|two|three/null',
      '2 iterator walk + null terminator',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate(
            "//li[@class='item']",
            document,
            null,
            XPathResult.FIRST_ORDERED_NODE_TYPE,
            null,
          ).singleNodeValue.textContent,
      ),
      'one',
      '2 singleNodeValue',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate(
            "string(//div[@id='a'])",
            document,
            null,
            XPathResult.STRING_TYPE,
            null,
          ).stringValue,
      ),
      'Alpha',
      '2 string() scalar',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate('count(//li)', document, null, XPathResult.NUMBER_TYPE, null)
            .numberValue,
      ),
      3,
      '2 count() scalar',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate('boolean(//div)', document, null, XPathResult.BOOLEAN_TYPE, null)
            .booleanValue,
      ),
      true,
      '2 boolean() scalar',
    );
    eq(
      await page.evaluate(
        () =>
          [
            document.evaluate('//li', document, null, XPathResult.ANY_TYPE, null).resultType,
            document.evaluate('count(//li)', document, null, XPathResult.ANY_TYPE, null)
              .resultType,
            document.evaluate("string(//div[@id='a'])", document, null, XPathResult.ANY_TYPE, null)
              .resultType,
            document.evaluate('boolean(//div)', document, null, XPathResult.ANY_TYPE, null)
              .resultType,
          ].join(','),
      ),
      '4,1,2,3',
      '2 ANY_TYPE natural types',
    );
    eq(
      await page.evaluate(
        () =>
          [
            XPathResult.ANY_TYPE,
            XPathResult.NUMBER_TYPE,
            XPathResult.STRING_TYPE,
            XPathResult.BOOLEAN_TYPE,
            XPathResult.UNORDERED_NODE_ITERATOR_TYPE,
            XPathResult.ORDERED_NODE_ITERATOR_TYPE,
            XPathResult.UNORDERED_NODE_SNAPSHOT_TYPE,
            XPathResult.ORDERED_NODE_SNAPSHOT_TYPE,
            XPathResult.ANY_UNORDERED_NODE_TYPE,
            XPathResult.FIRST_ORDERED_NODE_TYPE,
          ].join(','),
      ),
      '0,1,2,3,4,5,6,7,8,9',
      '2 all 10 constants',
    );
    eq(
      await page.evaluate(() => {
        const r = document.evaluate(
          '//li',
          document,
          null,
          XPathResult.ORDERED_NODE_ITERATOR_TYPE,
          null,
        );
        r.iterateNext();
        const r2 = document.evaluate(
          '//li',
          document,
          null,
          XPathResult.ORDERED_NODE_ITERATOR_TYPE,
          r,
        );
        return r2 === r && r2.iterateNext().textContent === 'one';
      }),
      true,
      '2 5th-arg reuse, same type',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate(
            '//svg:svg',
            document,
            (p) => (p === 'svg' ? 'http://www.w3.org/2000/svg' : null),
            XPathResult.ORDERED_NODE_SNAPSHOT_TYPE,
            null,
          ).snapshotLength,
      ),
      1,
      '2 function resolver binds svg prefix',
    );

    // (3) Throws.
    eq(
      await errName(page, "document.evaluate('//div[', document, null, XPathResult.ANY_TYPE, null)"),
      'SyntaxError',
      '3 malformed expression throws SyntaxError',
    );
    eq(
      await errName(page, "document.evaluate('//div', document, null, 10, null)"),
      'TypeError',
      '3 bad resultType throws TypeError',
    );
    eq(
      await errName(
        page,
        "document.evaluate('count(//li)', document, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null)",
      ),
      'TypeError',
      '3 scalar + node type throws TypeError',
    );
    eq(
      await errName(
        page,
        "document.evaluate('count(//li)', document, null, XPathResult.NUMBER_TYPE, null).stringValue",
      ),
      'TypeError',
      '3 wrong-type accessor throws TypeError',
    );
    eq(
      await errName(page, "document.evaluate('//svg:svg', document, null, XPathResult.ANY_TYPE, null)"),
      'NamespaceError',
      '3 unbound prefix throws NamespaceError',
    );
    eq(await errName(page, 'new XPathResult()'), 'TypeError', '3 new XPathResult() throws');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-xpath-bidi] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
