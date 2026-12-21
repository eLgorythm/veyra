// M158 gate: live HTMLCollection / NodeList (DOM §4.2.10).
// CDP, Playwright 1.65.0. Same 19 checks as
// puppeteer-live-collections-bidi.mjs, plus check 20
// (returnByValue, CDP-only — plan §4).
//
// Fixture: host div (3 element children + 1 text node),
// t1 table (thead 1 row + tbody 1 row + tfoot 1 row, no
// whitespace inside the table — the M157 §4.4 quirk),
// label+input, select with 1 option, form with a named
// input. Checks 1-19 mutate in order in one evaluate
// (state traced in the comments); every `take` is guarded
// so one throwing step cannot hide the rest, and every
// evaluate is total (the M157 §4.1 lesson).
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-live-collections.mjs
// Exit 0 = all 20 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>Live Collections Fixture</title></head><body>
<div id="host"><span id="s1" class="hot">A</span><span id="s2" class="hot cold">B</span>text<span id="s3">C</span></div>
<table id="t1"><thead><tr id="h1"><th>H</th></tr></thead><tbody id="b1"><tr id="r1"><td>A</td></tr></tbody><tfoot><tr id="f1"><td>F</td></tr></tfoot></table>
<label id="lab1" for="inp1">Name</label><input id="inp1">
<select id="sel1"><option id="o1">One</option></select>
<form id="frm1"><input id="fi1" name="field1"></form>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

// Checks 1-19 run in order in one evaluate; `var`
// throughout: one evaluate, one realm — no cross-evaluate
// const clash (M133/M134/M151 trap).
const COLLECT = () => {
  const obs = {};
  const take = (k, fn) => {
    try { obs[k] = { ok: true, v: fn() }; }
    catch (e) { obs[k] = { ok: false, err: String((e && e.message) || e) }; }
  };
  const byId = (id) => document.getElementById(id);
  const errName = (fn) => {
    try { fn(); return 'no-throw'; }
    catch (e) { return (e && e.name) || String(e); }
  };
  const host = byId('host');
  const t1 = byId('t1');
  const b1 = byId('b1');
  const r1 = byId('r1');
  const inp1 = byId('inp1');
  const sel1 = byId('sel1');
  const frm1 = byId('frm1');

  // 1: held `children` follows appendChild (live, not a
  // snapshot): len 3 → 4, last is the new node, first is s1.
  take('c1', () => {
    var c = host.children;
    var x = document.createElement('em');
    x.id = 'added';
    host.appendChild(x);
    return [c.length, c[c.length - 1] === x, c[0] === byId('s1')].join(',');
  });
  // 2: held `table.rows` follows insertRow() (the M157 demo):
  // len 3 → 4, new row in the tfoot (parent of the last row).
  take('c2', () => {
    var r = t1.rows;
    var tr = t1.insertRow();
    return [r.length, tr.parentElement === t1.tFoot].join(',');
  });
  // 3: held `childNodes` follows appendChild / removeChild:
  // len 5 → 6 → 5, first stays s1 throughout.
  take('c3', () => {
    var c = host.childNodes;
    var before = c.length;
    var y = document.createElement('b');
    host.appendChild(y);
    var mid = c.length;
    var first = c[0] === host.firstChild;
    host.removeChild(y);
    return [before, mid, first, c.length].join(',');
  });
  // 4: [SameObject] — same object per (node, accessor),
  // different objects per accessor, and method identity
  // holds per object but NOT across objects (the M132
  // per-target-methods deviation, plan §7).
  take('c4', () => {
    return [
      host.children === host.children,
      host.childNodes === host.childNodes,
      t1.rows === t1.rows,
      t1.tBodies === t1.tBodies,
      host.children !== host.childNodes,
      host.children.item === host.children.item,
      host.children.item !== t1.rows.item,
    ].join(',');
  });
  // 5: not arrays.
  take('c5', () => {
    return [Array.isArray(host.children), Array.isArray(host.childNodes)].join(',');
  });
  // 6: instanceof + abstract constructors throw
  // `Illegal constructor` (new AND plain call share the
  // native, the `Node` shape).
  take('c6', () => {
    return [
      host.children instanceof HTMLCollection,
      host.childNodes instanceof NodeList,
      t1.rows instanceof HTMLCollection,
      host.querySelectorAll('*') instanceof NodeList,
      typeof NodeList === 'function',
      typeof HTMLCollection === 'function',
      errName(() => new NodeList()),
      errName(() => new HTMLCollection()),
    ].join(',');
  });
  // 7: item() — in range, out of range → null, negative →
  // null, missing arg → TypeError (required-argument rule;
  // the plan §4 "→ 0" guess is wrong, see eval §4),
  // explicit undefined → 0, fraction truncates.
  take('c7', () => {
    var ch = host.children;
    return [
      ch.item(0) === byId('s1'),
      ch.item(ch.length - 1) === byId('added'),
      ch.item(99) === null,
      ch.item(-1) === null,
      errName(() => ch.item()),
      ch.item(undefined) === byId('s1'),
      ch.item(1.5) === byId('s2'),
    ].join(',');
  });
  // 8: indexed access — in range is the node, out of range
  // is undefined (not null).
  take('c8', () => {
    return [
      host.children[0] === host.firstElementChild,
      host.children[99] === undefined,
    ].join(',');
  });
  // 9: namedItem — by id, by property access, absent →
  // null, by `name`, and id beats an earlier `name`.
  take('c9', () => {
    var box = document.createElement('div');
    var a = document.createElement('span');
    a.id = 'saya';
    box.appendChild(a);
    var b1 = document.createElement('span');
    b1.setAttribute('name', 'dupe');
    box.appendChild(b1);
    var b2 = document.createElement('span');
    b2.id = 'dupe';
    box.appendChild(b2);
    return [
      box.children.namedItem('saya') === a,
      box.children['saya'] === a,
      box.children.namedItem('tidak-ada') === null,
      frm1.children.namedItem('field1') === byId('fi1'),
      frm1.children['field1'] === byId('fi1'),
      box.children.namedItem('dupe') === b2,
    ].join(',');
  });
  // 10: NodeList is iterable (live re-read on iteration),
  // and so is HTMLCollection (WebIDL §3.7.9 step 1.1 — the
  // M158 "not iterable" reading was wrong, corrected by the
  // M158 follow-up).
  take('c10', () => {
    var spread = [...host.childNodes];
    var first = spread[0] === byId('s1');
    host.appendChild(document.createElement('i'));
    var after = [...host.childNodes].length;
    return [spread.length, first, after, [...host.children].length].join(',');
  });
  // 11: querySelectorAll stays STATIC (regression guard):
  // len 5 → still 5 after an append; and it is a NodeList,
  // not an array.
  take('c11', () => {
    var q = host.querySelectorAll('*');
    var before = q.length;
    host.appendChild(document.createElement('u'));
    return [before, q.length, Array.isArray(q)].join(',');
  });
  // 12: getElementsByTagName liveness — held result follows
  // an append of a matching element; item() and indexed
  // access agree.
  take('c12', () => {
    var g = host.getElementsByTagName('span');
    var before = g.length;
    var ns = document.createElement('span');
    host.appendChild(ns);
    return [before, g.length, g.item(3).tagName, g[3].tagName].join(',');
  });
  // 13: getElementsByClassName liveness, same shape.
  take('c13', () => {
    var g = host.getElementsByClassName('hot');
    var before = g.length;
    var ns = document.createElement('span');
    ns.className = 'hot';
    host.appendChild(ns);
    return [before, g.length, g.item(2) === ns].join(',');
  });
  // 14: .labels liveness — held labels follow an append of
  // a label for the control.
  take('c14', () => {
    var l = inp1.labels;
    var before = l.length;
    var lab2 = document.createElement('label');
    lab2.setAttribute('for', 'inp1');
    lab2.textContent = 'Two';
    document.body.appendChild(lab2);
    return [before, l.length, l[1] === lab2].join(',');
  });
  // 15: section.rows / row.cells / tBodies liveness — held
  // references follow insertRow / insertCell / createTBody.
  take('c15', () => {
    var sr = b1.rows;
    var sc = r1.cells;
    var tb = t1.tBodies;
    var a = [sr.length, sc.length, tb.length];
    b1.insertRow();
    r1.insertCell();
    t1.createTBody();
    return [a[0], sr.length, a[1], sc.length, a[2], tb.length].join(',');
  });
  // 16: select.options liveness — held options follow an
  // append; options IS iterable (HTMLOptionsCollection).
  take('c16', () => {
    var o = sel1.options;
    var before = o.length;
    var o2 = document.createElement('option');
    o2.id = 'o2';
    sel1.appendChild(o2);
    return [before, o.length, o[1] === o2, [...sel1.options].length].join(',');
  });
  // 17: document.getElementsByTagName liveness (Document
  // root).
  take('c17', () => {
    var g = document.getElementsByTagName('option');
    var before = g.length;
    var o3 = document.createElement('option');
    sel1.appendChild(o3);
    return [before, g.length].join(',');
  });
  // 18: for...of over childNodes works (and counts the
  // live length); for...of over table.rows works too
  // (WebIDL §3.7.9 step 1.1).
  take('c18', () => {
    var n = 0;
    for (var el of host.childNodes) n++;
    var m = 0;
    var firstRow = null;
    for (var r of t1.rows) { if (m === 0) firstRow = r; m++; }
    return [n === host.childNodes.length, m === t1.rows.length, firstRow === byId('h1')].join(',');
  });
  // 19: Object.keys shape — indices only (named properties
  // are LegacyUnenumerableNamedProperties), `length` has no
  // own descriptor (the classList precedent).
  take('c19', () => {
    var keys = Object.keys(host.children);
    return [
      keys.length === host.children.length,
      keys[0],
      keys[keys.length - 1],
      Object.getOwnPropertyDescriptor(host.children, 'length') === undefined,
      Object.keys(frm1.children).join(','),
    ].join(',');
  });
  return obs;
};

async function main() {
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
    } else {
      res.writeHead(404);
      res.end();
    }
  });
  const fixturePort = await new Promise((resolve) => {
    fixtureServer.listen(0, '127.0.0.1', () => resolve(fixtureServer.address().port));
  });

  const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  let serverOut = '';
  server.stdout.on('data', (d) => { serverOut += d.toString(); });
  const port = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
    const poll = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    };
    server.stdout.on('data', poll);
    server.on('exit', (c) => { clearTimeout(t); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    poll();
  });

  let browser;
  try {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const ctx = browser.contexts()[0] ?? (await browser.newContext());
    const page = await ctx.newPage();
    await page.goto(`http://127.0.0.1:${fixturePort}/`);

    const obs = await page.evaluate(COLLECT);
    const v = (k) => obs[k]?.v;
    const ok = (k) => obs[k]?.ok === true;

    check('1-held-children', ok('c1') && v('c1') === '4,true,true', `v=${v('c1')} err=${obs.c1?.err}`);
    check('2-held-rows-insertRow', ok('c2') && v('c2') === '4,true', `v=${v('c2')} err=${obs.c2?.err}`);
    check('3-held-childNodes', ok('c3') && v('c3') === '5,6,true,5', `v=${v('c3')} err=${obs.c3?.err}`);
    check('4-same-object', ok('c4') && v('c4') === 'true,true,true,true,true,true,true', `v=${v('c4')} err=${obs.c4?.err}`);
    check('5-not-array', ok('c5') && v('c5') === 'false,false', `v=${v('c5')} err=${obs.c5?.err}`);
    check('6-instanceof-ctor', ok('c6') && v('c6') === 'true,true,true,true,true,true,TypeError,TypeError', `v=${v('c6')} err=${obs.c6?.err}`);
    check('7-item', ok('c7') && v('c7') === 'true,true,true,true,TypeError,true,true', `v=${v('c7')} err=${obs.c7?.err}`);
    check('8-indexed-access', ok('c8') && v('c8') === 'true,true', `v=${v('c8')} err=${obs.c8?.err}`);
    check('9-namedItem', ok('c9') && v('c9') === 'true,true,true,true,true,true', `v=${v('c9')} err=${obs.c9?.err}`);
    check('10-iterable', ok('c10') && v('c10') === '5,true,6,5', `v=${v('c10')} err=${obs.c10?.err}`);
    check('11-qsa-static', ok('c11') && v('c11') === '5,5,false', `v=${v('c11')} err=${obs.c11?.err}`);
    check('12-getElementsByTagName', ok('c12') && v('c12') === '3,4,SPAN,SPAN', `v=${v('c12')} err=${obs.c12?.err}`);
    check('13-getElementsByClassName', ok('c13') && v('c13') === '2,3,true', `v=${v('c13')} err=${obs.c13?.err}`);
    check('14-labels', ok('c14') && v('c14') === '1,2,true', `v=${v('c14')} err=${obs.c14?.err}`);
    check('15-section-cells-tBodies', ok('c15') && v('c15') === '1,2,1,2,1,2', `v=${v('c15')} err=${obs.c15?.err}`);
    check('16-options', ok('c16') && v('c16') === '1,2,true,2', `v=${v('c16')} err=${obs.c16?.err}`);
    check('17-document-getElementsByTagName', ok('c17') && v('c17') === '2,3', `v=${v('c17')} err=${obs.c17?.err}`);
    check('18-for-of', ok('c18') && v('c18') === 'true,true,true', `v=${v('c18')} err=${obs.c18?.err}`);
    check('19-object-keys', ok('c19') && v('c19') === 'true,0,7,true,0', `v=${v('c19')} err=${obs.c19?.err}`);

    // 20 (CDP only): returnByValue on a collection — the
    // serializer walk only accepts arrays and plain
    // objects, so the result is handle-only: no `value`
    // field, no exception, no crash, no hang. Pinned as
    // the documented M158 behavior; Chrome-faithful
    // indexed serialization is a follow-up.
    const session = await ctx.newCDPSession(page);
    let rbv;
    try {
      rbv = await session.send('Runtime.evaluate', {
        expression: 'document.body.children',
        returnByValue: true,
      });
    } catch (e) {
      rbv = { __error: String((e && e.message) || e) };
    }
    check('20-returnByValue', rbv && !rbv.__error && !rbv.exceptionDetails && !('value' in (rbv.result ?? {})),
      `result=${JSON.stringify(rbv?.result)} exc=${JSON.stringify(rbv?.exceptionDetails)} err=${rbv?.__error}`);
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixtureServer.close();
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok).map((r) => r.name);
  console.log(JSON.stringify({ ok: failed.length === 0, passed, failed, total: results.length }));
  if (failed.length) process.exitCode = 1;
}

main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
