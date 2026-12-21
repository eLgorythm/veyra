// Gate 1 (M86): Playwright over CDP — SVG `document.createElementNS`,
// DOM-level Tier 1 ONLY (no rendering / layout / paint).
//
// connectOverCDP -> newPage -> goto(local fixture) -> evaluate.
// The fixture server (127.0.0.1, no live sites) serves one page
// with inline `<svg>` + `<math>`; the creation / error groups
// build their own elements in `evaluate` so they cannot
// contaminate each other.
//
// Expectations are the DOM Standard + WPT
// `dom/nodes/Document-createElementNS.html` (read directly
// 2026-11-16), NOT the M86 plan's §2 group 2, which was wrong
// in two places (recorded in `docs/SVG_EVALUATION.md` §2):
//   * `createElementNS(svgNS, 'svg').tagName` is `'svg'`, not
//     `'SVG'` — `tagName` returns the HTML-uppercased qualified
//     name, which uppercases only for the HTML namespace.
//   * a null / undefined / `""` namespace is the DOM null
//     namespace (`namespaceURI` null, plain `Element`), not the
//     HTML namespace.
// And `createElementNS` does NOT lowercase:
// `createElementNS(HTMLNS, "SPAN")` is an `HTMLUnknownElement`,
// while `createElementNS(HTMLNS, "html:span")` IS an
// `HTMLSpanElement` (interface lookup is by local name).
//
// Assertions (plan §2 as corrected, 39 total):
//   (1) presence (3);
//   (2) creation (10);
//   (3) qualified names (6);
//   (4) errors (7);
//   (5) parsed SVG fixture (6);
//   (6) M71 payoff (1);
//   (7) Other namespace (3);
//   (8) MathML (3).
//
// Usage: node cdp-svg.mjs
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

const SVG_NS = 'http://www.w3.org/2000/svg';
const XHTML_NS = 'http://www.w3.org/1999/xhtml';
const MATHML_NS = 'http://www.w3.org/1998/Math/MathML';
const XML_NS = 'http://www.w3.org/XML/1998/namespace';
const XMLNS_NS = 'http://www.w3.org/2000/xmlns/';

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra SVG Fixture</title></head>' +
  '<body style="margin:0">' +
  '<svg id="s" viewBox="0 0 10 10"><rect id="r" width="5" height="5"/>' +
  '<foreignObject id="f"></foreignObject></svg>' +
  '<math id="m"><mi id="i">x</mi></math>' +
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
  console.error(`[cdp-svg] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(fixtureUrl, { timeout: 30_000 });

    // (1) presence.
    const presence = await page.evaluate(() => [
      typeof document.createElementNS,
      typeof SVGElement,
      typeof MathMLElement,
    ]);
    eq(presence[0], 'function', 'typeof document.createElementNS');
    eq(presence[1], 'function', 'typeof SVGElement');
    eq(presence[2], 'undefined', 'typeof MathMLElement (not in M86)');

    // (2) creation. Namespace URIs are inlined as literals:
    // Puppeteer's BiDi `evaluate(fn, arg)` passes the arg as a
    // `script.callFunction` object argument, which Veyra's BiDi
    // server rejects ("invalid argument object value needs a
    // value") — a pre-existing BiDi gap, recorded in the eval
    // §6, NOT an SVG gap. Inlining keeps the two gates'
    // assertion bodies identical.
    const creation = await page.evaluate(() => {
      const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
      const rect = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
      const nullDiv = document.createElementNS(null, 'div');
      const emptySpan = document.createElementNS('', 'span');
      const htmlDiv = document.createElementNS('http://www.w3.org/1999/xhtml', 'div');
      return [
        svg.tagName,
        svg.namespaceURI,
        svg instanceof SVGElement,
        svg instanceof HTMLElement,
        svg instanceof Element,
        rect.tagName,
        nullDiv.namespaceURI,
        nullDiv instanceof HTMLElement,
        emptySpan.namespaceURI,
        htmlDiv instanceof HTMLDivElement,
      ];
    });
    eq(creation[0], 'svg', "svg tagName is 'svg' (not 'SVG')");
    eq(creation[1], SVG_NS, 'svg namespaceURI');
    eq(creation[2], true, 'svg instanceof SVGElement');
    eq(creation[3], false, 'svg NOT instanceof HTMLElement');
    eq(creation[4], true, 'svg instanceof Element');
    eq(creation[5], 'rect', "rect tagName is 'rect'");
    eq(creation[6], null, 'null-ns div namespaceURI is null');
    eq(creation[7], false, 'null-ns div NOT instanceof HTMLElement');
    eq(creation[8], null, "''-ns span namespaceURI is null");
    eq(creation[9], true, 'xhtml-ns div instanceof HTMLDivElement');

    // (3) qualified names.
    const qnames = await page.evaluate(() => {
      const prefixed = document.createElementNS('http://www.w3.org/2000/svg', 'x:rect');
      const foreign = document.createElementNS('http://www.w3.org/2000/svg', 'foreignObject');
      return [
        prefixed.tagName,
        prefixed.localName,
        prefixed.prefix,
        foreign.tagName,
        foreign.localName,
        foreign.prefix,
      ];
    });
    eq(qnames[0], 'x:rect', "x:rect tagName keeps the prefix");
    eq(qnames[1], 'rect', 'x:rect localName');
    eq(qnames[2], 'x', 'x:rect prefix');
    eq(qnames[3], 'foreignObject', 'foreignObject tagName keeps its case');
    eq(qnames[4], 'foreignObject', 'foreignObject localName');
    eq(qnames[5], null, 'foreignObject prefix is null');

    // (4) errors (each entry is the thrown error's `name`, or
    // 'no-throw').
    const errors = await page.evaluate(() => {
      const cases = [
        [null, ''],
        [null, 'a b'],
        [null, 'x:rect'],
        ['http://www.w3.org/2000/svg', 'xmlns'],
        ['http://www.w3.org/2000/svg', 'xml:foo'],
        ['http://www.w3.org/2000/xmlns/', 'xmlns'],
        ['http://www.w3.org/XML/1998/namespace', 'xml:foo'],
      ];
      return cases.map(([ns, qn]) => {
        try {
          document.createElementNS(ns, qn);
          return 'no-throw';
        } catch (e) {
          return e.name;
        }
      });
    });
    eq(errors[0], 'InvalidCharacterError', "'' throws InvalidCharacterError");
    eq(errors[1], 'InvalidCharacterError', "'a b' throws InvalidCharacterError");
    eq(errors[2], 'NamespaceError', "'x:rect' with null ns throws NamespaceError");
    eq(errors[3], 'NamespaceError', "'xmlns' with svg ns throws NamespaceError");
    eq(errors[4], 'NamespaceError', "'xml:foo' with svg ns throws NamespaceError");
    eq(errors[5], 'no-throw', "'xmlns' with xmlns ns is valid");
    eq(errors[6], 'no-throw', "'xml:foo' with xml ns is valid");

    // (5) parsed SVG fixture.
    const parsed = await page.evaluate(() => {
      const s = document.getElementById('s');
      const r = document.getElementById('r');
      const f = document.getElementById('f');
      const m = document.getElementById('m');
      return [
        s instanceof SVGElement,
        r instanceof SVGElement,
        f.tagName,
        m instanceof Element,
        m instanceof HTMLElement,
        s.namespaceURI,
      ];
    });
    eq(parsed[0], true, 'parsed <svg> instanceof SVGElement');
    eq(parsed[1], true, 'parsed <rect> instanceof SVGElement');
    eq(parsed[2], 'foreignObject', 'parsed foreignObject tagName keeps its case');
    eq(parsed[3], true, 'parsed <math> instanceof Element');
    eq(parsed[4], false, 'parsed <math> NOT instanceof HTMLElement');
    eq(parsed[5], SVG_NS, 'parsed <svg> namespaceURI');

    // (6) M71 payoff: the probe's exact check.
    eq(
      await page.evaluate(() => {
        const el = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        return 'created:' + (el.tagName || el.nodeName);
      }),
      'created:svg',
      'M71 checklist: svg element created',
    );

    // (7) Other namespace.
    const other = await page.evaluate(() => {
      const el = document.createElementNS('urn:example:foo', 'bar');
      return [
        el.namespaceURI,
        el.tagName,
        el instanceof HTMLElement,
      ];
    });
    eq(other[0], 'urn:example:foo', 'Other namespaceURI kept verbatim');
    eq(other[1], 'bar', 'Other tagName');
    eq(other[2], false, 'Other NOT instanceof HTMLElement');

    // (8) MathML.
    const mathml = await page.evaluate(() => {
      const el = document.createElementNS('http://www.w3.org/1998/Math/MathML', 'math');
      return [
        el.namespaceURI,
        el instanceof Element,
        el instanceof HTMLElement,
      ];
    });
    eq(mathml[0], MATHML_NS, 'MathML namespaceURI');
    eq(mathml[1], true, 'MathML instanceof Element');
    eq(mathml[2], false, 'MathML NOT instanceof HTMLElement');

    console.error('[cdp-svg] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-svg] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
