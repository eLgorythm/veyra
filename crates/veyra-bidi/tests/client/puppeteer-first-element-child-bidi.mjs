// M133 gate — ParentNode.firstElementChild, permanent regression.
// Finding: Testing #3 JS-compat DEFERRED `firstElementChild` — the
// engine had no such accessor at all (M132 closed `classList`,
// leaving this as the next DEFERRED item). M133 binds ONE
// getter-only accessor on the Node prototype, next to `firstChild`
// (M29): the first child whose kind is `NodeKind::Element`,
// wrapped via `wrap_node`, else `null`. A fresh read of `children`
// on every get (live, like `firstChild`); Document gets it too
// (Node proto covers Document — Document is a ParentNode per
// spec). No `lastElementChild` / `nextElementSibling` /
// `previousElementSibling` — same one-liner family, NOT this
// milestone (follow-up). Fixture: loopback `http` server only
// (no live network).
// Exit 0 = all 10 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node puppeteer-first-element-child-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!DOCTYPE html><html><head><title>FirstElementChild Page</title></head><body>' +
  '<div id="mixed">text<span id="s"></span>tail</div>' +
  '<p id="textonly">only text</p>' +
  '<div id="empty"></div>' +
  '<div id="outer"><div id="inner"><b id="deep">x</b></div></div>' +
  '<div id="live"><span id="l1"></span><span id="l2"></span></div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[first-element-child-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(t); resolve(m[1]); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  // On the unmodified tree every evaluate that touches
  // `firstElementChild` reads `undefined` (no accessor); a throwing
  // evaluate must fail its check, not abort the script — the
  // negative control needs per-check results. Every evaluate races
  // a 10 s watchdog so a hung engine fails the check instead of
  // hanging the gate. NOTE (negctl): every check below fails on the
  // unmodified tree WITHOUT a guard — `undefined === null` is false
  // (checks 3, 4, 10) and property reads on `undefined` throw
  // (checks 2, 5, 7), so no `present` guard is needed (unlike the
  // M132 identity/non-element checks).
  const evalSafe = async (fn) => {
    try {
      const value = await Promise.race([
        page.evaluate(fn),
        new Promise((_, rej) => setTimeout(() => rej(new Error('evaluate watchdog 10s')), 10_000)),
      ]);
      return { ok: true, value };
    } catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  await page.goto(fixtureUrl);

  // 1. Present, an object, non-null.
  const r1 = await evalSafe(() => {
    const f = document.getElementById('mixed').firstElementChild;
    return { type: typeof f, isNull: f === null, isUndef: f === undefined };
  });
  const v1 = r1.value || {};
  check('1 firstElementChild present object non-null',
    r1.ok && v1.type === 'object' && v1.isNull === false && v1.isUndef === false,
    r1.ok ? JSON.stringify(v1) : `threw: ${JSON.stringify(r1.error)}`);

  // 2. Mixed content: the text node is skipped, the <span> wins.
  const r2 = await evalSafe(() => {
    const f = document.getElementById('mixed').firstElementChild;
    return { id: f.id, tagName: f.tagName };
  });
  const v2 = r2.value || {};
  check('2 mixed content: text skipped, span wins',
    r2.ok && v2.id === 's' && v2.tagName === 'SPAN',
    r2.ok ? JSON.stringify(v2) : `threw: ${JSON.stringify(r2.error)}`);

  // 3. Text-only children → null.
  const r3 = await evalSafe(() =>
    document.getElementById('textonly').firstElementChild === null);
  check('3 text-only children → null',
    r3.ok && r3.value === true,
    r3.ok ? JSON.stringify(r3.value) : `threw: ${JSON.stringify(r3.error)}`);

  // 4. No children → null.
  const r4 = await evalSafe(() =>
    document.getElementById('empty').firstElementChild === null);
  check('4 no children → null',
    r4.ok && r4.value === true,
    r4.ok ? JSON.stringify(r4.value) : `threw: ${JSON.stringify(r4.error)}`);

  // 5. Nested: descends one level at a time.
  const r5 = await evalSafe(() => {
    const outer = document.getElementById('outer').firstElementChild;
    const inner = outer.firstElementChild;
    return { outerId: outer.id, innerId: inner.id, innerTag: inner.tagName };
  });
  const v5 = r5.value || {};
  check('5 nested: outer → inner → deep',
    r5.ok && v5.outerId === 'inner' && v5.innerId === 'deep' && v5.innerTag === 'B',
    r5.ok ? JSON.stringify(v5) : `threw: ${JSON.stringify(r5.error)}`);

  // 6. Identity with children[0].
  const r6 = await evalSafe(() => {
    const el = document.getElementById('mixed');
    return el.firstElementChild === el.children[0];
  });
  check('6 identity: === children[0]',
    r6.ok && r6.value === true,
    r6.ok ? JSON.stringify(r6.value) : `threw: ${JSON.stringify(r6.error)}`);

  // 7. document.firstElementChild is <html>.
  const r7 = await evalSafe(() => ({
    tagName: document.firstElementChild.tagName,
    isDocEl: document.firstElementChild === document.documentElement,
  }));
  const v7 = r7.value || {};
  check('7 document.firstElementChild is <html>',
    r7.ok && v7.tagName === 'HTML' && v7.isDocEl === true,
    r7.ok ? JSON.stringify(v7) : `threw: ${JSON.stringify(r7.error)}`);

  // 8. Liveness A: prepending an element moves firstElementChild.
  const r8 = await evalSafe(() => {
    const live = document.getElementById('live');
    const before = live.firstElementChild.id;
    const n = document.createElement('em');
    n.id = 'pre';
    live.insertBefore(n, live.firstChild);
    return { before, after: live.firstElementChild.id };
  });
  const v8 = r8.value || {};
  check('8 liveness A: prepend moves firstElementChild',
    r8.ok && v8.before === 'l1' && v8.after === 'pre',
    r8.ok ? JSON.stringify(v8) : `threw: ${JSON.stringify(r8.error)}`);

  // 9. Liveness B: removing the first moves to the next, then null.
  // Resets #live via innerHTML first (check 8 prepended #pre).
  const r9 = await evalSafe(() => {
    const live = document.getElementById('live');
    live.innerHTML = '<span id="l1"></span><span id="l2"></span>';
    const first = live.firstElementChild.id;
    live.removeChild(live.firstElementChild);
    const second = live.firstElementChild.id;
    live.removeChild(live.firstElementChild);
    const none = live.firstElementChild === null;
    return { first, second, none };
  });
  const v9 = r9.value || {};
  check('9 liveness B: remove falls through, then null',
    r9.ok && v9.first === 'l1' && v9.second === 'l2' && v9.none === true,
    r9.ok ? JSON.stringify(v9) : `threw: ${JSON.stringify(r9.error)}`);

  // 10. A text node has no children → null.
  const r10 = await evalSafe(() =>
    document.getElementById('textonly').firstChild.firstElementChild === null);
  check('10 text node → null',
    r10.ok && r10.value === true,
    r10.ok ? JSON.stringify(r10.value) : `threw: ${JSON.stringify(r10.error)}`);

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
if (passed !== results.length) code = 1;
process.exit(code);
