// M129 gate — page.content(), permanent regression.
// Finding A3 (Testing #2) / N4 (Testing #3): `page.content()`
// failed on both drivers because the engine had no `outerHTML`
// accessor and no `XMLSerializer` — while the serializer itself
// already existed (`veyra-dom/src/serialize.rs`). Playwright
// (CDP) `documentContent()` serializes the doctype via
// `XMLSerializer` and appends `root.outerHTML`; Puppeteer
// (BiDi) `Frame.content()` iterates `document.childNodes`,
// appending `documentElement.outerHTML` and
// `new XMLSerializer().serializeToString(node)` for the rest.
// M129 binds `outerHTML` (getter-only, on the Node prototype,
// same shape as `innerHTML`), implements the global
// `XMLSerializer` constructor + `serializeToString(node)`, and
// adds `document.doctype`. Fixture: loopback `http` server only
// (no live network).
// Exit 0 = all 7 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node playwright-page-content.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!DOCTYPE html><html><head><title>Content Page</title></head><body>' +
  '<p id="para" data-note="a&amp;b &quot;q&quot;">Hello <b>world</b></p>' +
  '<!-- a comment -->' +
  '</body></html>';

const noDoctypeHtml =
  '<html><head><title>No Doctype</title></head><body><p>Plain</p></body></html>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/nodoctype') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(noDoctypeHtml);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[page-content-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const port = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(t); resolve(Number(m[1])); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const ctx = browser.contexts()[0] ?? (await browser.newContext());
  const page = await ctx.newPage();
  // On the unmodified tree several evaluates THROW (no XMLSerializer /
  // no outerHTML); a throwing evaluate must fail its check, not abort
  // the script — the negative control needs per-check results.
  const evalSafe = async (fn) => {
    try { return { ok: true, value: await page.evaluate(fn) }; }
    catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  const contentSafe = async () => {
    try { return { ok: true, value: await page.content() }; }
    catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  await page.goto(fixtureUrl);

  // 1. page.content() is the full serialized document.
  const c1 = await contentSafe();
  const content = c1.value;
  check('1 content() is full document',
    c1.ok &&
    typeof content === 'string' &&
    content.startsWith('<!DOCTYPE html>') &&
    content.includes('Content Page') &&
    content.includes('Hello') && content.includes('world') &&
    content.includes('<!-- a comment -->') &&
    content.includes('data-note="a&amp;b &quot;q&quot;"'),
    c1.ok ? JSON.stringify(content) : `threw: ${JSON.stringify(c1.error)}`);

  // 2. Direct outerHTML on the document element.
  const o2 = await evalSafe(() => document.documentElement.outerHTML);
  const outer = o2.value;
  check('2 documentElement.outerHTML',
    o2.ok && typeof outer === 'string' && outer !== 'undefined' &&
    outer.startsWith('<html') && outer.includes('Hello') && outer.includes('world'),
    o2.ok ? JSON.stringify(outer) : `threw: ${JSON.stringify(o2.error)}`);

  // 3. serializeToString(document) === page.content().
  const s3 = await evalSafe(() => new XMLSerializer().serializeToString(document));
  const serDoc = s3.value;
  check('3 serializeToString(document) === content()',
    s3.ok && serDoc === content, s3.ok ? `ser=${JSON.stringify(serDoc)} content=${JSON.stringify(content)}` : `threw: ${JSON.stringify(s3.error)}`);

  // 4. serializeToString(document.body).
  const s4 = await evalSafe(() => new XMLSerializer().serializeToString(document.body));
  const serBody = s4.value;
  check('4 serializeToString(document.body)',
    s4.ok && typeof serBody === 'string' && serBody.startsWith('<body') &&
    serBody.includes('Hello') && serBody.includes('world'),
    s4.ok ? JSON.stringify(serBody) : `threw: ${JSON.stringify(s4.error)}`);

  // 5. serializeToString(document.doctype) + doctype.nodeName.
  const d5 = await evalSafe(() => ({
    ser: new XMLSerializer().serializeToString(document.doctype),
    isNull: document.doctype === null,
    nodeName: document.doctype && document.doctype.nodeName,
    nodeType: document.doctype && document.doctype.nodeType,
  }));
  const dt = d5.value || {};
  check('5 doctype serializes + nodeName html',
    d5.ok && dt.ser === '<!DOCTYPE html>' && dt.isNull === false &&
    dt.nodeName === 'html' && dt.nodeType === 10,
    d5.ok ? JSON.stringify(dt) : `threw: ${JSON.stringify(d5.error)}`);

  // 6. Text / Comment nodes + non-node argument throws TypeError.
  const n6 = await evalSafe(() => {
    const para = document.querySelector('#para');
    const text = para.firstChild;
    let comment = null;
    for (const n of document.body.childNodes) if (n.nodeType === 8) comment = n;
    let nonNodeErr = null;
    try { new XMLSerializer().serializeToString(42); } catch (e) { nonNodeErr = e.name; }
    let nullErr = null;
    try { new XMLSerializer().serializeToString(null); } catch (e) { nullErr = e.name; }
    return {
      textSer: new XMLSerializer().serializeToString(text),
      commentSer: comment ? new XMLSerializer().serializeToString(comment) : null,
      nonNodeErr, nullErr,
    };
  });
  const nodes = n6.value || {};
  check('6 text/comment serialize + non-node TypeError',
    n6.ok &&
    nodes.textSer === 'Hello ' &&
    nodes.commentSer === '<!-- a comment -->' &&
    nodes.nonNodeErr === 'TypeError' && nodes.nullErr === 'TypeError',
    n6.ok ? JSON.stringify(nodes) : `threw: ${JSON.stringify(n6.error)}`);

  // 7. A page WITHOUT a doctype: doctype is null, content() still works.
  await page.goto(`${fixtureUrl}nodoctype`);
  const nd = await page.evaluate(() => ({
    isNull: document.doctype === null,
  }));
  const c7 = await contentSafe();
  const ndContent = c7.value;
  check('7 no-doctype page: doctype null, content() works',
    nd.isNull === true &&
    c7.ok &&
    typeof ndContent === 'string' &&
    !ndContent.startsWith('<!DOCTYPE') &&
    ndContent.includes('No Doctype') && ndContent.includes('Plain'),
    c7.ok ? JSON.stringify({ isNull: nd.isNull, content: ndContent }) : `threw: ${JSON.stringify(c7.error)}`);

  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
process.exit(code === 0 && passed === results.length ? 0 : 1);
