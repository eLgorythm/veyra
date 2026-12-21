// Gate 1 (M48): Playwright over CDP — `Element.innerText`
// (getter + setter) + `Node.namespaceURI`.
// connectOverCDP -> newPage -> goto(local fixture) ->
// locator.innerText() / page.innerText('body') / setter
// round-trip.
//
// The REAL driver path is used throughout: `locator.innerText()`
// evaluates `element.innerText` through the injected script, but
// FIRST throws "Node is not an HTMLElement" unless
// `element.namespaceURI === "http://www.w3.org/1999/xhtml"` —
// so this gate exercises `namespaceURI` too. All expected
// strings are hand-computed from the §1 rules in
// `docs/M48_PLAN.md` (the same fixture as the Rust bindings
// test `crates/veyra-js/tests/inner_text.rs`).
//
// Usage: node playwright-innertext.mjs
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

// Same fixture as the Rust bindings test (exact strings already
// proven there through the real cascade). `#ed` starts as
// "old"; the setter step rewrites it.
const fixtureHtml =
  '<!doctype html><title>Veyra innerText Fixture</title>' +
  '<style>#hidden { display: none; } #vis { visibility: hidden; } ' +
  '#pre { white-space: pre; } #preline { white-space: pre-line; }</style>' +
  '<body style="margin:0">' +
  '<h1 id="h">Example Domain</h1>' +
  '<p id="p1">Hello world</p>' +
  '<div id="paras"><p>a</p><p>b</p></div>' +
  '<div id="nested"><div>one<div>two</div></div><span>three</span></div>' +
  '<div id="inline">Hello <b>bold</b> and <span>span</span> world</div>' +
  '<div id="brs">a<br>b<br><br>c</div>' +
  '<div id="hidden">Hidden text</div>' +
  '<div id="vis">Invisible text</div>' +
  '<div id="pre">  a\n  b  </div>' +
  '<div id="preline">a   b\nc   d</div>' +
  '<div id="collapse">a   b\n  c</div>' +
  '<div id="imgwrap">see <img alt="hello"> now</div>' +
  '<textarea id="ta">line1\nline2</textarea>' +
  '<div id="ed">old</div>' +
  "<script>var x = 'script text';</script>" +
  '<style>#ed { color: red; }</style>' +
  '<svg id="svg1"><circle id="circ" /></svg>' +
  '</body>';

const fixture = http.createServer((req, res) => {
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

const check = async (page, step, selector, expected) => {
  const got = await page.locator(selector).innerText();
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-innertext] ${step} OK`);
};

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });
  const title = await page.evaluate(() => document.title);
  if (title !== 'Veyra innerText Fixture') {
    fail('evaluate title', `expected "Veyra innerText Fixture", got ${JSON.stringify(title)}`);
  }

  // 1. Plain text + paragraphs (block boundaries).
  await check(page, 'h', '#h', 'Example Domain');
  await check(page, 'p1', '#p1', 'Hello world');
  await check(page, 'paras', '#paras', 'a\nb');

  // 2. Nested blocks + inline elements (no break).
  await check(page, 'nested', '#nested', 'one\ntwo\nthree');
  await check(page, 'inline', '#inline', 'Hello bold and span world');

  // 3. <br>, including a double break.
  await check(page, 'brs', '#brs', 'a\nb\n\nc');

  // 4. display:none / visibility:hidden subtrees are empty.
  // (`_waitForFunctionOnSelector` resolves attached elements —
  // no visibility requirement — so these read "" instead of
  // timing out.)
  await check(page, 'hidden', '#hidden', '');
  await check(page, 'vis', '#vis', '');

  // 5. white-space modes.
  await check(page, 'pre', '#pre', '  a\n  b  ');
  await check(page, 'preline', '#preline', 'a b\nc d');
  await check(page, 'collapse', '#collapse', 'a b c');

  // 6. <img alt> + <textarea> default value.
  await check(page, 'imgwrap', '#imgwrap', 'see hello now');
  await check(page, 'ta', '#ta', 'line1\nline2');

  // 7. Whole body through the real `page.innerText('body')`
  // path (script/style subtrees excluded via the UA sheet).
  const body = await page.innerText('body');
  const expectedBody =
    'Example Domain\nHello world\na\nb\none\ntwo\nthree\n' +
    'Hello bold and span world\na\nb\n\nc\n  a\n  b  \n' +
    'a b\nc d\na b c\nsee hello now\nline1\nline2\nold';
  if (body !== expectedBody) {
    fail('body', `expected ${JSON.stringify(expectedBody)}, got ${JSON.stringify(body)}`);
  }
  console.error('[playwright-innertext] body OK');

  // 8. namespaceURI (the driver's innerText precondition) +
  // Document null.
  const ns = await page.evaluate(
    () => document.getElementById('h').namespaceURI,
  );
  if (ns !== 'http://www.w3.org/1999/xhtml') {
    fail('namespaceURI', `expected the XHTML URI, got ${JSON.stringify(ns)}`);
  }
  const docNs = await page.evaluate(() => document.namespaceURI);
  if (docNs !== null) {
    fail('namespaceURI document', `expected null, got ${JSON.stringify(docNs)}`);
  }
  console.error('[playwright-innertext] namespaceURI OK');

  // 9. Setter round-trip: `innerText = 'x\ny'` writes
  // `x<br>y` (exact innerHTML) and reads back `"x\ny"`.
  const afterSet = await page.locator('#ed').evaluate((el) => {
    el.innerText = 'x\ny';
    return el.innerHTML;
  });
  if (afterSet !== 'x<br>y') {
    fail('setter innerHTML', `expected "x<br>y", got ${JSON.stringify(afterSet)}`);
  }
  await check(page, 'setter read-back', '#ed', 'x\ny');

  console.log(
    JSON.stringify({ ok: true, bodyChars: body.length, setterHtml: afterSet }),
  );
  await browser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail('exception', String(e && e.message ? e.message : e));
}
