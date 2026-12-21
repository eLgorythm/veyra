// M157 gate: table mutation methods (M154 out-of-scope item).
// CDP, Playwright 1.65.0. Same 25 checks as
// puppeteer-table-mutation-bidi.mjs, plus check 26 (outerHTML
// oracle, CDP-only — plan §4).
//
// Fixture: t1 = caption + colgroup + thead (1 row) + two tbody
// (2 rows each) + bare tr (parser wraps it in an implied tbody —
// M154 §7) + tfoot (1 row) = 7 rows in tree order
// h1,r1,r2,r3,r4,o1,f1; t3 = empty table; t4 = table with an
// empty tbody. Checks 1-12 mutate t1/t3/t4 in order (row counts
// traced in the comments); checks 14/18/21 use fresh DOM-built
// tables so their starting state is exact. Check 24
// (MutationObserver) is a separate async evaluate — delivery is
// async.
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-table-mutation.mjs
// Exit 0 = all 26 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>Table Mutation Fixture</title></head><body>
<table id="t1">
  <caption>Cap</caption>
  <colgroup><col></colgroup>
  <thead id="thd"><tr id="h1"><th>H1</th><th>H2</th></tr></thead>
  <tbody id="b1"><tr id="r1"><td>A</td><td>B</td></tr><tr id="r2"><th>C</th><td>D</td></tr></tbody>
  <tbody id="b2"><tr id="r3"><td>E</td></tr><tr id="r4"><td>F</td></tr></tbody>
  <tr id="o1"><td>bare</td></tr>
  <tfoot id="tft"><tr id="f1"><td>G</td></tr></tfoot>
</table>
<table id="t3"></table>
<table id="t4"><tbody id="b4"></tbody></table>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

// Checks 1-23 + 25 + 26 run in order in one evaluate; each is
// guarded so one throwing step cannot hide the rest. `var`
// throughout: one evaluate, one realm — no cross-evaluate const
// clash (M133/M134/M151 trap).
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
  const t1 = byId('t1');
  const t3 = byId('t3');
  const t4 = byId('t4');

  // 1: insertRow() appends to the parent of the last row (tfoot).
  take('c1', () => {
    var a = t1.insertRow();
    return [a.tagName, a.rowIndex, a.parentElement === t1.tFoot, t1.rows.length].join(',');
  });
  // 2: insertRow(0) before the first row (thead).
  take('c2', () => {
    var a = t1.insertRow(0);
    return [a.tagName, a.rowIndex, a.parentElement === t1.tHead, t1.rows.length].join(',');
  });
  // 3: insertRow(rows.length) appends (parent of last row).
  take('c3', () => {
    var a = t1.insertRow(t1.rows.length);
    return [a.tagName, a.rowIndex, a.parentElement === t1.tFoot, t1.rows.length].join(',');
  });
  // 4: insertRow(1.5) truncates to 1 (no throw, lands at 1).
  take('c4', () => {
    var a = t1.insertRow(1.5);
    return [a.tagName, a.rowIndex, a.parentElement === t1.tHead, t1.rows.length].join(',');
  });
  // 5: insertRow(-2) throws IndexSizeError.
  take('c5', () => errName(() => t1.insertRow(-2)));
  // 6: insertRow(rows.length + 1) throws IndexSizeError.
  take('c6', () => errName(() => t1.insertRow(t1.rows.length + 1)));
  // 7: insertRow on the empty table creates tbody + tr.
  take('c7', () => {
    var a = t3.insertRow();
    return [t3.tBodies.length, t3.rows.length, a.parentElement === t3.tBodies[0], a.rowIndex].join(',');
  });
  // 8: insertRow on the table with an empty tbody appends to it.
  take('c8', () => {
    var a = t4.insertRow();
    return [t4.tBodies.length, t4.rows.length, a.parentElement.id, a.rowIndex].join(',');
  });
  // 9: deleteRow(-1) deletes the last row.
  take('c9', () => {
    var lastBefore = t1.rows[t1.rows.length - 1];
    t1.deleteRow(-1);
    return [t1.rows.length, t1.rows[t1.rows.length - 1] !== lastBefore].join(',');
  });
  // 10: deleteRow(0) deletes the first row.
  take('c10', () => {
    var firstBefore = t1.rows[0];
    t1.deleteRow(0);
    return [t1.rows.length, t1.rows[0] !== firstBefore].join(',');
  });
  // 11: deleteRow(-2) and deleteRow(rows.length) throw.
  take('c11', () => [errName(() => t1.deleteRow(-2)), errName(() => t1.deleteRow(t1.rows.length))].join(','));
  // 12: deleteRow(0) on an empty table throws; deleteRow(-1) no-ops.
  take('c12', () => {
    var te = document.createElement('table');
    var n = errName(() => te.deleteRow(0));
    te.deleteRow(-1);
    return [n, te.rows.length].join(',');
  });
  // 13: createTHead returns the EXISTING thead (identity).
  take('c13', () => t1.createTHead() === t1.tHead);
  // 14: createTHead on a table without one inserts before the
  // first non-caption/colgroup child (after caption + colgroup).
  // Fresh DOM-built table: the parsed fixture's colgroup quirk
  // (parser leaves <col> as a table child) would muddy the pin.
  take('c14', () => {
    var t = document.createElement('table');
    document.body.appendChild(t);
    t.appendChild(document.createElement('caption'));
    var cg = document.createElement('colgroup');
    cg.appendChild(document.createElement('col'));
    t.appendChild(cg);
    var b = document.createElement('tbody');
    b.appendChild(document.createElement('tr'));
    t.appendChild(b);
    var h = t.createTHead();
    return [[...t.children].map((e) => e.tagName).join(','), h === t.tHead].join('|');
  });
  // 15: deleteTHead removes it; second call no-ops.
  // Fresh table (the check-14 table is local to its own take).
  take('c15', () => {
    var t = document.createElement('table');
    document.body.appendChild(t);
    var h = t.createTHead();
    var had = t.tHead === h;
    t.deleteTHead();
    var gone = t.tHead === null;
    t.deleteTHead();
    return [had, gone, t.tHead === null].join(',');
  });
  // 16: createTFoot returns existing (identity); on a table
  // without one inserts at the end (last element child).
  take('c16', () => {
    var same = t1.createTFoot() === t1.tFoot;
    var t = document.createElement('table');
    document.body.appendChild(t);
    t.appendChild(document.createElement('caption'));
    var b = document.createElement('tbody');
    t.appendChild(b);
    var f = t.createTFoot();
    var last = [...t.children].pop().tagName;
    return [same, last, f === t.tFoot].join(',');
  });
  // 17: deleteTFoot removes it; second call no-ops.
  take('c17', () => {
    var t = document.createElement('table');
    document.body.appendChild(t);
    var f = t.createTFoot();
    var had = t.tFoot === f;
    t.deleteTFoot();
    var gone = t.tFoot === null;
    t.deleteTFoot();
    return [had, gone, t.tFoot === null].join(',');
  });
  // 18: createTBody ALWAYS creates new: two calls -> two tbodys,
  // second immediately after the first, both BEFORE the tfoot.
  take('c18', () => {
    var t = document.createElement('table');
    document.body.appendChild(t);
    var b0 = document.createElement('tbody');
    b0.setAttribute('id', 'bb');
    t.appendChild(b0);
    var f = document.createElement('tfoot');
    f.setAttribute('id', 'ff');
    t.appendChild(f);
    var nb1 = t.createTBody();
    var nb2 = t.createTBody();
    return [[...t.children].map((e) => e.tagName + '#' + e.id).join(','), nb1 !== nb2].join('|');
  });
  // 19: createCaption returns existing (identity); on a table
  // without one inserts as the FIRST node.
  take('c19', () => {
    var same = t1.createCaption() === t1.caption;
    var c = t3.createCaption();
    return [same, t3.firstChild === c, t3.caption === c].join(',');
  });
  // 20: deleteCaption removes it; second call no-ops.
  take('c20', () => {
    var had = t3.caption !== null;
    t3.deleteCaption();
    var gone = t3.caption === null;
    t3.deleteCaption();
    return [had, gone, t3.caption === null].join(',');
  });
  // 21: section insertRow/deleteRow — bounds are the SECTION's
  // rows, not the table's. Fresh table: thead 1 row, tbody 2 +
  // tbody 2, tfoot 1 = 6 rows; the section has 1 row.
  take('c21', () => {
    var t = document.createElement('table');
    document.body.appendChild(t);
    var th = document.createElement('thead');
    t.appendChild(th);
    var r0 = document.createElement('tr');
    th.appendChild(r0);
    for (var s = 0; s < 2; s++) {
      var b = document.createElement('tbody');
      t.appendChild(b);
      b.appendChild(document.createElement('tr'));
      b.appendChild(document.createElement('tr'));
    }
    var f = document.createElement('tfoot');
    f.appendChild(document.createElement('tr'));
    t.appendChild(f);
    var n1 = errName(() => th.insertRow(2));
    var ra = th.insertRow();
    var mid = [th.rows.length, t.rows.length, ra.sectionRowIndex, ra.rowIndex].join(',');
    var rb = th.insertRow(0);
    var mid2 = [th.rows.length, t.rows.length, rb.sectionRowIndex, rb.rowIndex].join(',');
    th.deleteRow(-1);
    var after = [th.rows.length, t.rows.length].join(',');
    var n2 = errName(() => th.deleteRow(2));
    var n3 = errName(() => th.deleteRow(-2));
    return [n1, mid, mid2, after, n2, n3].join('|');
  });
  // 22: row insertCell appends a TD (even when other cells are
  // TH); insertCell(0) before the first; -2 throws.
  take('c22', () => {
    var tr = document.createElement('tr');
    tr.appendChild(document.createElement('th'));
    tr.appendChild(document.createElement('td'));
    var a = tr.insertCell();
    var mid = [tr.cells.length, a.tagName, a.cellIndex].join(',');
    var b = tr.insertCell(0);
    var mid2 = [tr.cells.length, b.cellIndex, a.cellIndex].join(',');
    var n = errName(() => tr.insertCell(-2));
    return [mid, mid2, n].join('|');
  });
  // 23: row deleteCell(-1) / (0) / out-of-range / empty-row no-op.
  take('c23', () => {
    var tr = document.createElement('tr');
    tr.appendChild(document.createElement('th'));
    tr.appendChild(document.createElement('td'));
    tr.insertCell();
    tr.insertCell(0);
    tr.deleteCell(-1);
    var a = tr.cells.length;
    tr.deleteCell(0);
    var b = tr.cells.length;
    var n1 = errName(() => tr.deleteCell(2));
    var n2 = errName(() => tr.deleteCell(-2));
    var empty = document.createElement('tr');
    var noop = (() => { try { empty.deleteCell(-1); return empty.cells.length; } catch (e) { return 'throw:' + e.name; } })();
    var n3 = errName(() => empty.deleteCell(0));
    return [a, b, n1, n2, noop, n3].join(',');
  });
  // 25: getters track mutations (re-read after 1-23).
  take('c25', () => {
    return [
      t1.rows.length,
      t1.rows[0].sectionRowIndex,
      t1.rows[1].id,
      t1.tBodies.length,
      t1.tFoot.rows.length,
    ].join(',');
  });
  // 26 (CDP only): outerHTML oracle — a fresh table mutated by a
  // deterministic sequence; the expected serialization is built
  // by this script. (Not the accumulated t1: its expected string
  // would duplicate checks 1-25 without adding signal — see
  // eval §4.2.)
  take('c26', () => {
    var t = document.createElement('table');
    t.setAttribute('id', 'oracle');
    document.body.appendChild(t);
    var cap = t.createCaption(); cap.setAttribute('id', 'c1');
    var head = t.createTHead(); head.setAttribute('id', 'h');
    var r0 = head.insertRow(); r0.setAttribute('id', 'r0');
    var c0 = r0.insertCell(); c0.setAttribute('id', 'x0');
    var b = t.createTBody(); b.setAttribute('id', 'b');
    var r1 = b.insertRow(); r1.setAttribute('id', 'r1');
    var foot = t.createTFoot(); foot.setAttribute('id', 'f');
    var r2 = t.insertRow(); r2.setAttribute('id', 'r2');
    return t.outerHTML;
  });
  return obs;
};

// 24: MutationObserver — async delivery, separate evaluate.
// Part A: table WITH a tbody — insertRow fires ONE record with
// the new TR (target = the tbody). Part B: empty table (step-3
// path) — fires ONCE with the TBODY as the added node.
const OBS = async () => {
  // Total: on a binary without the methods this
  // returns { error } instead of throwing out of the
  // evaluate (negctl must print 0/N, not die mid-run).
  try {
  const out = {};
  const summarize = (recs) => recs.map((r) => [
    r.type,
    r.target.tagName,
    Array.from(r.addedNodes).map((n) => n.tagName).join('+'),
    Array.from(r.removedNodes).map((n) => n.tagName).join('+'),
  ].join('/')).join(';');
  var t = document.createElement('table');
  document.body.appendChild(t);
  var b = document.createElement('tbody');
  t.appendChild(b);
  var recsA = [];
  var oA = new MutationObserver((rs) => { recsA.push(...rs); });
  oA.observe(t, { childList: true, subtree: true });
  var tr = t.insertRow();
  await new Promise((r) => setTimeout(r, 100));
  out.a = summarize(recsA);
  var e = document.createElement('table');
  document.body.appendChild(e);
  var recsB = [];
  var oB = new MutationObserver((rs) => { recsB.push(...rs); });
  oB.observe(e, { childList: true, subtree: true });
  e.insertRow();
  await new Promise((r) => setTimeout(r, 100));
  out.b = summarize(recsB);
  return out;
  } catch (e) {
    return { error: String((e && e.message) || e) };
  }
};

async function main() {
  // Fixture server (loopback, ephemeral port).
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
    const obs24 = await page.evaluate(OBS);
    const v = (k) => obs[k]?.v;
    const ok = (k) => obs[k]?.ok === true;

    check('1-insertRow-append', ok('c1') && v('c1') === 'TR,7,true,8', `v=${v('c1')} err=${obs.c1?.err}`);
    check('2-insertRow-0', ok('c2') && v('c2') === 'TR,0,true,9', `v=${v('c2')} err=${obs.c2?.err}`);
    check('3-insertRow-len', ok('c3') && v('c3') === 'TR,9,true,10', `v=${v('c3')} err=${obs.c3?.err}`);
    check('4-insertRow-frac', ok('c4') && v('c4') === 'TR,1,true,11', `v=${v('c4')} err=${obs.c4?.err}`);
    check('5-insertRow-neg2', ok('c5') && v('c5') === 'IndexSizeError', `v=${v('c5')}`);
    check('6-insertRow-len+1', ok('c6') && v('c6') === 'IndexSizeError', `v=${v('c6')}`);
    check('7-insertRow-empty-table', ok('c7') && v('c7') === '1,1,true,0', `v=${v('c7')} err=${obs.c7?.err}`);
    check('8-insertRow-empty-tbody', ok('c8') && v('c8') === '1,1,b4,0', `v=${v('c8')} err=${obs.c8?.err}`);
    check('9-deleteRow-neg1', ok('c9') && v('c9') === '10,true', `v=${v('c9')} err=${obs.c9?.err}`);
    check('10-deleteRow-0', ok('c10') && v('c10') === '9,true', `v=${v('c10')} err=${obs.c10?.err}`);
    check('11-deleteRow-range', ok('c11') && v('c11') === 'IndexSizeError,IndexSizeError', `v=${v('c11')}`);
    check('12-deleteRow-empty', ok('c12') && v('c12') === 'IndexSizeError,0', `v=${v('c12')} err=${obs.c12?.err}`);
    check('13-createTHead-existing', ok('c13') && v('c13') === true, `v=${v('c13')} err=${obs.c13?.err}`);
    check('14-createTHead-position', ok('c14') && v('c14') === 'CAPTION,COLGROUP,THEAD,TBODY|true', `v=${v('c14')} err=${obs.c14?.err}`);
    check('15-deleteTHead', ok('c15') && v('c15') === 'true,true,true', `v=${v('c15')} err=${obs.c15?.err}`);
    check('16-createTFoot', ok('c16') && v('c16') === 'true,TFOOT,true', `v=${v('c16')} err=${obs.c16?.err}`);
    check('17-deleteTFoot', ok('c17') && v('c17') === 'true,true,true', `v=${v('c17')} err=${obs.c17?.err}`);
    check('18-createTBody-always-new', ok('c18') && v('c18') === 'TBODY#bb,TBODY#,TBODY#,TFOOT#ff|true', `v=${v('c18')} err=${obs.c18?.err}`);
    check('19-createCaption', ok('c19') && v('c19') === 'true,true,true', `v=${v('c19')} err=${obs.c19?.err}`);
    check('20-deleteCaption', ok('c20') && v('c20') === 'true,true,true', `v=${v('c20')} err=${obs.c20?.err}`);
    check('21-section-rows-scoped', ok('c21') && v('c21') === 'IndexSizeError|2,7,1,1|3,8,0,0|2,7|IndexSizeError|IndexSizeError', `v=${v('c21')} err=${obs.c21?.err}`);
    check('22-insertCell-td', ok('c22') && v('c22') === '3,TD,2|4,0,3|IndexSizeError', `v=${v('c22')} err=${obs.c22?.err}`);
    check('23-deleteCell', ok('c23') && v('c23') === '3,2,IndexSizeError,IndexSizeError,0,IndexSizeError', `v=${v('c23')} err=${obs.c23?.err}`);
    check('24-mutation-observer', obs24.a === 'childList/TBODY/TR/' && obs24.b === 'childList/TABLE/TBODY/', `a=${obs24.a} b=${obs24.b} err=${obs24.error}`);
    check('25-getters-track', ok('c25') && v('c25') === '9,0,h1,3,2', `v=${v('c25')} err=${obs.c25?.err}`);
    check('26-outerHTML-oracle', ok('c26') && v('c26') === '<table id="oracle"><caption id="c1"></caption><thead id="h"><tr id="r0"><td id="x0"></td></tr></thead><tbody id="b"><tr id="r1"></tr><tr id="r2"></tr></tbody><tfoot id="f"></tfoot></table>', `v=${v('c26')} err=${obs.c26?.err}`);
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
