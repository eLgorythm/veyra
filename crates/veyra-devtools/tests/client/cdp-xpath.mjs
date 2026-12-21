// Gate 1 (M103): Playwright over CDP — XPath 1.0 Tier 1 via
// `document.evaluate` + `XPathResult`, and Playwright's own
// `xpath=` selector engine (which calls `document.evaluate`
// with `ORDERED_NODE_ITERATOR_TYPE` + `iterateNext()` — the
// contract from the 2026-11-20 research, proven from
// playwright-core 1.65.0 `xpathSelectorEngine.ts`).
//
// Assertions:
//   (1) `xpath=` click / fill through the Playwright selector
//       engine;
//   (2) `//` shorthand + `>>` chaining + `$eval` with an xpath
//       selector + `waitForSelector` on a late-appearing node;
//   (3) direct `document.evaluate` matrix: Tier 1 patterns
//       (attribute/text equality, contains(), axes,
//       position()/last(), and/or, =/!=, normalize-space(),
//       starts-with()), iterator walk + null terminator,
//       snapshot + single-node results, scalar results
//       (string/count/boolean), ANY_TYPE result types;
//   (4) `XPathResult` surface: all 10 constants,
//       `invalidIteratorState` false, 5th-arg reuse;
//   (5) throws: malformed → SyntaxError, bad resultType →
//       TypeError, scalar+node-type → TypeError, wrong-type
//       accessor → TypeError, unbound prefix → NamespaceError,
//       `new XPathResult()` → Illegal constructor.
//
// Usage: node cdp-xpath.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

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
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () =>
      reject(
        new Error(
          `server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`,
        ),
      ),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[cdp-xpath] ${step} OK`);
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
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // (1) `xpath=` click / fill through Playwright's engine.
    await page.locator('xpath=//button[text()="Go now"]').click({ timeout: 30_000 });
    eq(await page.evaluate(() => window.__clicked === true), true, '1 xpath= click');
    await page.locator('xpath=//input[@id="name"]').fill('Elfan', { timeout: 30_000 });
    eq(await page.evaluate(() => document.getElementById('name').value), 'Elfan', '1 xpath= fill');

    // (2) `//` shorthand, `>>` chaining, `$eval`, `waitForSelector`.
    eq(await page.locator('//li[@class="item"]').count(), 3, '2 // shorthand count');
    eq(
      await page.locator('xpath=//ul[@id="list1"] >> xpath=./li[2]').textContent(),
      'two',
      '2 >> chaining',
    );
    eq(
      await page.$eval('xpath=//li[1]', (el) => el.textContent),
      'one',
      '2 $eval xpath',
    );
    const late = await page.waitForSelector('xpath=//div[@id="late"]', { timeout: 30_000 });
    eq(await late.textContent(), 'late', '2 waitForSelector late node');

    // (3) Direct `document.evaluate` matrix.
    const snapLen = async (expr) =>
      page.evaluate(
        (e) =>
          document.evaluate(e, document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null)
            .snapshotLength,
        expr,
      );
    eq(await snapLen("//div[@id='a']"), 1, "3 //div[@id='a']");
    eq(await snapLen("//*[@id='b']"), 1, "3 //*[@id='b']");
    eq(await snapLen("//*[text()='two']"), 1, "3 //*[text()='two']");
    eq(await snapLen("//button[contains(text(),'Go')]"), 1, "3 contains(text())");
    eq(await snapLen("//div[contains(@class,'wide')]"), 1, "3 contains(@class)");
    eq(await snapLen("//li/following-sibling::li"), 1, '3 following-sibling');
    eq(await snapLen('//li/ancestor::ul'), 2, '3 ancestor');
    eq(await snapLen('//li[position()=1]'), 2, '3 position()=1');
    eq(await snapLen('//li[position()=last()]'), 2, '3 position()=last()');
    eq(await snapLen("//li[@class='item' and text()='one']"), 1, '3 and');
    eq(await snapLen("//li[text()='one' or text()='three']"), 2, '3 or');
    eq(await snapLen("//input[@type!='text']"), 0, '3 !=');
    eq(await snapLen("//div[normalize-space()='Beta inner']"), 1, '3 normalize-space()');
    eq(await snapLen("//button[starts-with(text(),'Go')]"), 1, '3 starts-with()');
    eq(await snapLen('//table'), 0, '3 no match is empty');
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
      '3 iterator walk + null terminator',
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
      '3 singleNodeValue',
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
      '3 string() scalar',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate(
            'count(//li)',
            document,
            null,
            XPathResult.NUMBER_TYPE,
            null,
          ).numberValue,
      ),
      3,
      '3 count() scalar',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate(
            'boolean(//div)',
            document,
            null,
            XPathResult.BOOLEAN_TYPE,
            null,
          ).booleanValue,
      ),
      true,
      '3 boolean() scalar',
    );
    eq(
      await page.evaluate(
        () =>
          [
            document.evaluate("//li", document, null, XPathResult.ANY_TYPE, null).resultType,
            document.evaluate('count(//li)', document, null, XPathResult.ANY_TYPE, null)
              .resultType,
            document.evaluate("string(//div[@id='a'])", document, null, XPathResult.ANY_TYPE, null)
              .resultType,
            document.evaluate('boolean(//div)', document, null, XPathResult.ANY_TYPE, null)
              .resultType,
          ].join(','),
      ),
      '4,1,2,3',
      '3 ANY_TYPE natural types',
    );
    // Node-set + scalar type requested converts via the first
    // node in document order.
    eq(
      await page.evaluate(
        () =>
          document.evaluate(
            "//li[@class='item']",
            document,
            null,
            XPathResult.STRING_TYPE,
            null,
          ).stringValue,
      ),
      'one',
      '3 node-set to string conversion',
    );

    // (4) `XPathResult` surface.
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
      '4 all 10 constants',
    );
    eq(
      await page.evaluate(
        () =>
          document.evaluate("//li", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null)
            .invalidIteratorState,
      ),
      false,
      '4 invalidIteratorState false',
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
      '4 5th-arg reuse, same type',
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
        const r2 = document.evaluate(
          '//li',
          document,
          null,
          XPathResult.ORDERED_NODE_SNAPSHOT_TYPE,
          r,
        );
        return r2 !== r && r2.snapshotLength === 3;
      }),
      true,
      '4 5th-arg new object, different type',
    );
    // Namespace resolver: a function binding the svg prefix.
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
      '4 function resolver binds svg prefix',
    );

    // (5) Throws.
    eq(
      await errName(page, "document.evaluate('//div[', document, null, XPathResult.ANY_TYPE, null)"),
      'SyntaxError',
      '5 malformed expression throws SyntaxError',
    );
    eq(
      await errName(page, "document.evaluate('//div', document, null, 10, null)"),
      'TypeError',
      '5 bad resultType throws TypeError',
    );
    eq(
      await errName(
        page,
        "document.evaluate('count(//li)', document, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null)",
      ),
      'TypeError',
      '5 scalar + node type throws TypeError',
    );
    eq(
      await errName(
        page,
        "document.evaluate('count(//li)', document, null, XPathResult.NUMBER_TYPE, null).stringValue",
      ),
      'TypeError',
      '5 wrong-type accessor throws TypeError',
    );
    eq(
      await errName(page, "document.evaluate('//svg:svg', document, null, XPathResult.ANY_TYPE, null)"),
      'NamespaceError',
      '5 unbound prefix throws NamespaceError',
    );
    eq(await errName(page, 'new XPathResult()'), 'TypeError', '5 new XPathResult() throws');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-xpath] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
