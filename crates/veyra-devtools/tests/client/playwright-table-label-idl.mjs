// M154 gate: table-structure IDL + label IDL (DOM follow-ups
// from M153 §5.2). CDP, Playwright 1.65.0.
// Checks (numbered; see docs/M154_PLAN.md §4):
//  Table (~15):
//   (1) rows length + order on a mixed thead/tbody/tfoot table
//       (interleaved per document order, NOT grouped by section)
//   (2) rows on a td-only table
//   (3) rows on a table with no rows (empty array, not undefined)
//   (4) caption (present) / absent → null
//   (5) tHead (present) / absent → null
//   (6) tFoot (present) / absent → null
//   (7) tBodies (both, tree order) / absent → empty array
//   (8) section rows per thead/tbody/tfoot
//   (9) row.cells (th+td order)
//  (10) rowIndex (incl. second tbody)
//  (11) sectionRowIndex (incl. per-section counting)
//  (12) cellIndex + detached cell/tr → -1
//  (13) tr directly under table (built via appendChild — the
//       parser would imply a tbody): sectionRowIndex -1,
//       rowIndex counts
//  (14) LIVE semantics (M158 follow-up): the held `rows` is a
//       live view, not a snapshot — appending a row grows the
//       held reference, and held === fresh `rows` ([SameObject]).
//  (15) nested-table rows (M154 fix-up — WHATWG filter):
//       a tr inside a nested table is excluded from the
//       outer table's rows; the inner table's rows are
//       only its own; rowIndex resolves against the
//       nearest table. Fixture puts the nested table in
//       the LAST outer row: the parser drops a <tr> that
//       follows a nested-table cell (open parser gap,
//       eval §5.3), so the nested case cannot sit mid-table.
//  Label (~12):
//  (16) htmlFor reflect (get; wrapping label → "")
//  (17) htmlFor set updates the `for` attribute + control
//  (18) control explicit (for=id)
//  (19) control implicit (wrapping)
//  (20) control null (no match / for points at a non-labelable)
//  (21) control prefers the first labelable descendant over the
//       `for` target
//  (22) labels explicit (one) + multiple labels, tree order
//  (23) labels implicit (wrapping)
//  (24) labels empty array for an unlabelled control
//  (25) hidden.labels === undefined (plan §3.1 shape (b))
//  (26) labels on button / select / textarea / meter / output /
//       progress
//  (27) instanceof HTMLLabelElement / HTMLMeterElement /
//       HTMLOutputElement / HTMLProgressElement; div.labels
//       stays undefined
//  Oracle (CDP only — the M153 audit's crash pin):
//  (28) page.ariaSnapshot() on a th-page: must NOT throw, must
//       contain a columnheader
//  (29) for-labelled + wrapping-labelled textboxes both named
//  (30) M153 /oracle regression pin (heading/button/textbox/link)
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-table-label-idl.mjs
// Exit 0 = all 30 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>Table Label Fixture</title></head><body>
<table id="t1">
  <caption>Cap</caption>
  <thead id="thd"><tr id="h1"><th>H1</th><th>H2</th></tr><tr id="h2"><td>H3</td></tr></thead>
  <tbody id="b1"><tr id="r1"><td>A</td><td>B</td></tr><tr id="r2"><th>C</th><td>D</td></tr></tbody>
  <tfoot id="tft"><tr id="f1"><td>F</td></tr></tfoot>
  <tbody id="b2"><tr id="r3"><td>E</td></tr></tbody>
</table>
<table id="t2"><tr><td>only</td></tr></table>
<table id="t3"></table>
<table id="t4"><tbody><tr><td>1</td></tr></tbody></table>
<table id="t5"><tr id="o1"><td>1</td></tr><tr id="o2"><td><table id="t6"><tr id="i1"><td>inner</td></tr></table></td></tr></table>
<label for="nm">Name</label><input id="nm" type="text">
<label id="wrap"><input id="wp" type="checkbox"> Wrap</label>
<label for="ghost">Ghost</label>
<label for="dv">Div</label><div id="dv">x</div>
<label for="nm2">First</label><label for="nm2">Second</label><input id="nm2" type="text">
<input id="plain" type="text">
<input id="hid" type="hidden">
<button id="btn">B</button><label for="btn">Btn</label>
<select id="sel"><option>o</option></select><label for="sel">Sel</label>
<textarea id="ta"></textarea><label for="ta">Ta</label>
<meter id="m"></meter><label for="m">M</label>
<output id="o"></output><label for="o">O</label>
<progress id="p"></progress><label for="p">P</label>
<label id="pref" for="nm">Pref<input id="inner" type="text"></label>
</body></html>`;

const ORACLE = `<!doctype html><html><head><title>Oracle</title></head><body>
<h1>Welcome</h1><button aria-label="Save it">Save</button>
<input id="nm" type="text" aria-label="Name">
<a href="/x">Go</a>
<table><caption>Data</caption><tr><th>Col</th></tr><tr><td>Cell</td></tr></table>
<label for="em">Email</label><input id="em" type="text">
<label><input id="ph" type="text"> Phone</label>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

// One evaluate collects every observation; each is guarded so
// one throwing getter cannot hide the rest.
const COLLECT = () => {
  const obs = {};
  const take = (k, fn) => {
    try { obs[k] = { ok: true, v: fn() }; }
    catch (e) { obs[k] = { ok: false, err: String((e && e.message) || e) }; }
  };
  const byId = (id) => document.getElementById(id);
  const ids = (list) => [...list].map((n) => n.id).join(',');
  const tags = (list) => [...list].map((n) => n.tagName).join(',');

  const t1 = byId('t1');
  const t2 = byId('t2');
  const t3 = byId('t3');
  const t4 = byId('t4');
  take('rowsLen', () => t1.rows.length);
  take('rowsOrder', () => ids(t1.rows));
  take('rowsIsArray', () => Array.isArray(t1.rows));
  take('rowsTdOnly', () => t2.rows.length);
  take('rowsEmpty', () => t3.rows.length === 0);
  take('caption', () => (t1.caption ? t1.caption.textContent : null));
  take('captionNull', () => t2.caption === null);
  take('tHead', () => (t1.tHead ? t1.tHead.id : null));
  take('tHeadNull', () => t2.tHead === null);
  take('tFoot', () => (t1.tFoot ? t1.tFoot.id : null));
  take('tFootNull', () => t2.tFoot === null);
  take('tBodies', () => ids(t1.tBodies));
  take('tBodiesEmpty', () => t3.tBodies.length === 0);
  take('sectionRows', () => [
    byId('thd').rows.length, byId('b1').rows.length,
    byId('tft').rows.length, byId('b2').rows.length,
  ].join(','));
  take('cells', () => tags(byId('r2').cells));
  take('cellsLen', () => byId('r1').cells.length);
  take('rowIndex', () => ['h1', 'h2', 'r1', 'r2', 'f1', 'r3'].map((id) => byId(id).rowIndex).join(','));
  take('sectionRowIndex', () => ['h1', 'h2', 'r1', 'r2', 'f1', 'r3'].map((id) => byId(id).sectionRowIndex).join(','));
  take('cellIndex', () => [...byId('r2').cells].map((c) => c.cellIndex).join(','));
  take('detachedCell', () => document.createElement('td').cellIndex);
  take('detachedRow', () => {
    const tr = document.createElement('tr');
    return `${tr.rowIndex},${tr.sectionRowIndex}`;
  });
  take('directTr', () => {
    const t = document.createElement('table');
    const tr = document.createElement('tr');
    t.appendChild(tr);
    return `${tr.sectionRowIndex},${tr.rowIndex},${t.rows.length}`;
  });
  take('snapshot', () => {
    const held = t4.rows;
    const before = held.length;
    const nr = document.createElement('tr');
    t4.appendChild(nr);
    return `${before},${held.length},${held === t4.rows}`;
  });
  take('nestedRows', () => {
    const t5 = byId('t5');
    const t6 = byId('t6');
    return `${t5.rows.length},${ids(t5.rows)},${t6.rows.length},${ids(t6.rows)},${byId('i1').rowIndex},${byId('o1').rowIndex},${byId('o2').rowIndex}`;
  });
  take('htmlForGet', () => {
    const lab = document.querySelector('label[for="nm"]');
    return `${lab.htmlFor}|${byId('wrap').htmlFor}`;
  });
  take('htmlForSet', () => {
    const lab = document.querySelector('label[for="ghost"]');
    lab.htmlFor = 'plain';
    const attr = lab.getAttribute('for');
    const ctrl = lab.control ? lab.control.id : null;
    lab.htmlFor = 'ghost';
    return `${attr}|${ctrl}|${lab.htmlFor}`;
  });
  take('controlExplicit', () => document.querySelector('label[for="nm"]').control.id);
  take('controlImplicit', () => byId('wrap').control.id);
  take('controlNull', () => {
    const g = document.querySelector('label[for="ghost"]').control;
    const d = document.querySelector('label[for="dv"]').control;
    return `${g === null},${d === null}`;
  });
  take('controlPrefersDescendant', () => byId('pref').control.id);
  take('labelsExplicit', () => {
    const nm = byId('nm').labels;
    const nm2 = byId('nm2').labels;
    return `${nm.length}|${[...nm].map((l) => l.textContent).join(',')}|${nm2.length}|${[...nm2].map((l) => l.textContent).join(',')}`;
  });
  take('labelsImplicit', () => byId('wp').labels.length);
  take('labelsEmpty', () => {
    const l = byId('plain').labels;
    return `${l.length},${Array.isArray(l)}`;
  });
  take('hiddenLabels', () => byId('hid').labels === undefined);
  take('labelsOther', () => ['btn', 'sel', 'ta', 'm', 'o', 'p'].map((id) => byId(id).labels.length).join(','));
  take('instanceof', () => {
    const lab = document.querySelector('label');
    return [
      lab instanceof HTMLLabelElement,
      byId('m') instanceof HTMLMeterElement,
      byId('o') instanceof HTMLOutputElement,
      byId('p') instanceof HTMLProgressElement,
      t1 instanceof HTMLTableElement,
      byId('dv').labels === undefined,
    ].join(',');
  });
  return obs;
};

async function main() {
  // Fixture server (loopback, ephemeral port).
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
    } else if (req.url === '/oracle') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(ORACLE);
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

    check('1-rows-length-order', ok('rowsLen') && v('rowsLen') === 6
      && v('rowsOrder') === 'h1,h2,r1,r2,f1,r3' && v('rowsIsArray') === false,
      `len=${v('rowsLen')} order=${v('rowsOrder')} isArray=${v('rowsIsArray')} err=${obs.rowsLen?.err}`);
    check('2-rows-td-only', ok('rowsTdOnly') && v('rowsTdOnly') === 1, `len=${v('rowsTdOnly')}`);
    check('3-rows-empty', ok('rowsEmpty') && v('rowsEmpty') === true, `v=${v('rowsEmpty')}`);
    check('4-caption', ok('caption') && v('caption') === 'Cap' && ok('captionNull') && v('captionNull') === true,
      `cap=${v('caption')} null=${v('captionNull')}`);
    check('5-thead', ok('tHead') && v('tHead') === 'thd' && ok('tHeadNull') && v('tHeadNull') === true,
      `head=${v('tHead')} null=${v('tHeadNull')}`);
    check('6-tfoot', ok('tFoot') && v('tFoot') === 'tft' && ok('tFootNull') && v('tFootNull') === true,
      `foot=${v('tFoot')} null=${v('tFootNull')}`);
    check('7-tbodies', ok('tBodies') && v('tBodies') === 'b1,b2' && ok('tBodiesEmpty') && v('tBodiesEmpty') === true,
      `bodies=${v('tBodies')} empty=${v('tBodiesEmpty')}`);
    check('8-section-rows', ok('sectionRows') && v('sectionRows') === '2,2,1,1',
      `sections=${v('sectionRows')}`);
    check('9-cells', ok('cells') && v('cells') === 'TH,TD' && ok('cellsLen') && v('cellsLen') === 2,
      `cells=${v('cells')} len=${v('cellsLen')}`);
    check('10-rowIndex', ok('rowIndex') && v('rowIndex') === '0,1,2,3,4,5',
      `idx=${v('rowIndex')}`);
    check('11-sectionRowIndex', ok('sectionRowIndex') && v('sectionRowIndex') === '0,1,0,1,0,0',
      `idx=${v('sectionRowIndex')}`);
    check('12-cellIndex-detached', ok('cellIndex') && v('cellIndex') === '0,1'
      && ok('detachedCell') && v('detachedCell') === -1
      && ok('detachedRow') && v('detachedRow') === '-1,-1',
      `cells=${v('cellIndex')} detachedCell=${v('detachedCell')} detachedRow=${v('detachedRow')}`);
    check('13-direct-tr', ok('directTr') && v('directTr') === '-1,0,1',
      `v=${v('directTr')}`);
    check('14-snapshot', ok('snapshot') && v('snapshot') === '1,2,true',
      `v=${v('snapshot')}`);
    check('15-nested-table-rows', ok('nestedRows') && v('nestedRows') === '2,o1,o2,1,i1,0,0,1',
      `v=${v('nestedRows')}`);
    check('16-htmlFor-get', ok('htmlForGet') && v('htmlForGet') === 'nm|',
      `v=${v('htmlForGet')}`);
    check('17-htmlFor-set', ok('htmlForSet') && v('htmlForSet') === 'plain|plain|ghost',
      `v=${v('htmlForSet')}`);
    check('18-control-explicit', ok('controlExplicit') && v('controlExplicit') === 'nm',
      `v=${v('controlExplicit')}`);
    check('19-control-implicit', ok('controlImplicit') && v('controlImplicit') === 'wp',
      `v=${v('controlImplicit')}`);
    check('20-control-null', ok('controlNull') && v('controlNull') === 'true,true',
      `v=${v('controlNull')}`);
    check('21-control-prefers-descendant', ok('controlPrefersDescendant') && v('controlPrefersDescendant') === 'inner',
      `v=${v('controlPrefersDescendant')}`);
    check('22-labels-explicit', ok('labelsExplicit') && v('labelsExplicit') === '1|Name|2|First,Second',
      `v=${v('labelsExplicit')}`);
    check('23-labels-implicit', ok('labelsImplicit') && v('labelsImplicit') === 1,
      `v=${v('labelsImplicit')}`);
    check('24-labels-empty', ok('labelsEmpty') && v('labelsEmpty') === '0,false',
      `v=${v('labelsEmpty')}`);
    check('25-hidden-labels-undefined', ok('hiddenLabels') && v('hiddenLabels') === true,
      `v=${v('hiddenLabels')}`);
    check('26-labels-other-tags', ok('labelsOther') && v('labelsOther') === '1,1,1,1,1,1',
      `v=${v('labelsOther')}`);
    check('27-instanceof', ok('instanceof') && v('instanceof') === 'true,true,true,true,true,true',
      `v=${v('instanceof')}`);

    // ---- Independent oracle: Playwright's own ariaSnapshot ----
    // The M153 crash pin: a <th> page used to throw inside the
    // distiller (it reads table.rows.length); the for-labelled
    // and wrapping-labelled textboxes used to snapshot unnamed.
    try {
      await page.goto(`http://127.0.0.1:${fixturePort}/oracle`);
      const snap = await page.ariaSnapshot();
      check('28-oracle-th-columnheader', snap.includes('columnheader "Col"'),
        snap.split('\n').slice(0, 12).join(' | '));
      check('29-oracle-labelled-textboxes',
        snap.includes('textbox "Email"') && snap.includes('textbox "Phone"'),
        snap.split('\n').slice(0, 12).join(' | '));
      check('30-oracle-m153-pin',
        snap.includes('heading "Welcome"') && snap.includes('button "Save it"')
        && snap.includes('textbox "Name"') && snap.includes('link "Go"'),
        snap.split('\n').slice(0, 12).join(' | '));
    } catch (e) { check('28-oracle-th-columnheader', false, e.message); check('29-oracle-labelled-textboxes', false, e.message); check('30-oracle-m153-pin', false, e.message); }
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
