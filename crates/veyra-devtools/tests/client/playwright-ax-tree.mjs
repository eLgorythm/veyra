// M153 gate: CDP `Accessibility` domain (accessibility tree).
// Checks (numbered; see docs/M153_PLAN.md §3 + the eval §3):
//  Full tree, no `enable()` (getFullAXTree works without it):
//   (1) root role RootWebArea, name = document title
//   (2) h1 heading "Welcome" level 1
//   (3) h2 heading "Sub" level 2
//   (4) button name "Save it" (aria-label wins over content)
//   (5) textbox "Name" (label for=), value ""
//   (6) textbox "Email" (aria-label)
//   (7) link "Go"
//   (8) navigation present
//   (9) disabled button "Off" disabled:true
//  (10) checkbox "Remember me" checked:true (tristate)
//  (11) img "Logo"
//  (12) empty-alt img ignored with reason emptyAlt
//  (13) display:none button absent from the tree
//  (14) visibility:hidden button ignored notVisible
//  (15) aria-hidden div ignored ariaHiddenElement, its button
//       ignored ariaHiddenSubtree
//  (16) presentation div absent; its button promoted
//  (17) combobox value "Banana"; option selected flags
//  (18) slider value 42 (number)
//  (19) div role=button "Menu" expanded:true
//  (20) StaticText "Hello" under the generic <p>
//  (21) list + listitem present; listitem name "" (listitem is
//       NOT name-from-content, WAI-ARIA 1.2 §5.2.8.5)
//  (22) table name "Data" (caption)
//  (23) textarea required:true, multiline:true, name "Notes"
//       (placeholder, after title)
//  (24) tabindex div focusable:true
//  (25) textbox #req required:true
//  (26) generic div description "More info" (aria-describedby)
//  (27) getFullAXTree depth 0 → only the root
//  Partial tree (three id forms, same subtree —
//  fetchRelatives:false so the reply is exactly the subtree,
//  target first; the default true adds ancestors, which
//  sorts the RootWebArea first in document order):
//  (28) getPartialAXTree by nodeId → button "Save it" + child
//  (29) getPartialAXTree by backendNodeId → same
//  (30) getPartialAXTree by objectId → same
//  (31) fetchRelatives:false → button + its StaticText only
//  (32) fetchRelatives:true (default) → ancestors present
//  Enable-gated methods (live protocol text: these three
//  REQUIRE enable() first):
//  (33) getRootAXNode without enable → -32602; after enable →
//       root; after disable → -32602 again
//  (34) getChildAXNodes without enable → -32602; after enable
//       → children of the root; bogus id → error
//  (35) getAXNodeAndAncestors without enable → -32602; after
//       enable → target first, RootWebArea last
//  Query:
//  (36) queryAXTree role=button → 6 buttons (Save it, Off, Vis
//       btn, Shh btn, Inner btn, Menu — the visibility:hidden
//       one is in the tree as ignored; Hidden btn is omitted);
//       name="Save it" → 1 node; no filter → whole subtree
//  Independent oracle (Playwright computes it in-page; needs
//  NO engine work — the M153 audit's finding 1):
//  (37) page.ariaSnapshot() on the /oracle page (th-free — a
//       <th> crashes the distiller on Veyra, eval §5.2)
//       contains the heading, the button, the textbox and
//       the link
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-ax-tree.mjs
// Exit 0 = all 37 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';
import { createRequire } from 'node:module';

// Raw WebSocket for the -32602 assertions: Playwright's
// CDPSession.send drops the numeric protocol error code (M150
// rule — any gate asserting a CDP error code needs raw WS).
const require = createRequire(
  new URL('../../../../crates/veyra-bidi/tests/client/node_modules/ws/package.json', import.meta.url),
);
const WebSocket = require('ws');

function wsCall(ws, id, method, params = {}, sessionId) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('ws timeout')), 10_000);
    const onMsg = (data) => {
      let msg; try { msg = JSON.parse(data.toString()); } catch { return; }
      if (msg.id !== id) return;
      clearTimeout(timer);
      ws.off('message', onMsg);
      if (msg.error) reject(new Error(`code ${msg.error.code}: ${msg.error.message}`));
      else resolve(msg.result);
    };
    ws.on('message', onMsg);
    const req = { id, method, params };
    if (sessionId) req.sessionId = sessionId;
    ws.send(JSON.stringify(req));
  });
}

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>AX Fixture</title></head><body>
<h1>Welcome</h1>
<h2>Sub</h2>
<button aria-label="Save it">Save</button>
<label for="nm">Name</label><input id="nm" type="text">
<input id="em" type="text" aria-label="Email">
<a href="/x">Go</a>
<nav><a href="/y">Nav link</a></nav>
<button disabled>Off</button>
<label><input type="checkbox" checked> Remember me</label>
<img alt="Logo">
<img alt="">
<div style="display:none"><button>Hidden btn</button></div>
<div style="visibility:hidden"><button>Vis btn</button></div>
<div aria-hidden="true"><button>Shh btn</button></div>
<div role="presentation"><button>Inner btn</button></div>
<select id="sel"><option>Apple</option><option selected>Banana</option></select>
<input type="range" aria-valuenow="42">
<div role="button" aria-expanded="true">Menu</div>
<p>Hello</p>
<ul><li>One</li><li>Two</li></ul>
<table><caption>Data</caption><tr><th>Col</th></tr><tr><td>Cell</td></tr></table>
<textarea required placeholder="Notes"></textarea>
<div tabindex="0">Focusable div</div>
<input id="req" type="text" required>
<div aria-describedby="desc">Described</div><span id="desc">More info</span>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// --- AX-tree helpers (over the flat CDP node list) ---
const byRole = (nodes, role, name) =>
  nodes.filter((n) => !n.ignored || true)
    .filter((n) => n.role?.value === role && (name === undefined || n.name?.value === name));
const kept = (nodes) => nodes.filter((n) => !n.ignored);
const prop = (node, name) => node?.properties?.find((p) => p.name === name)?.value;
const propIs = (node, name, value) => {
  const v = prop(node, name);
  return v !== undefined && JSON.stringify(v.value) === JSON.stringify(value);
};

function findDomNode(node, pred) {
  if (pred(node)) return node;
  for (const c of node.children ?? []) {
    const found = findDomNode(c, pred);
    if (found) return found;
  }
  return null;
}

async function main() {
  // Fixture server (loopback, ephemeral port).
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
    } else if (req.url === '/oracle') {
      // The ariaSnapshot oracle page: same shapes as the
      // parent audit's probe fixture, WITHOUT any <th> — a
      // <th> crashes Playwright's in-page distiller on Veyra
      // (it reads table-structure IDL Veyra lacks;
      // pre-existing DOM gap, NOT an AX-tree bug — see the
      // eval §5.2). The textbox uses aria-label, not a
      // <label>: the distiller resolves labels through
      // `input.labels` / `label.control`, which Veyra does not
      // implement (eval §5.2) — the CDP tree resolves labels
      // by DOM traversal instead, and gate checks 5/10 prove
      // that path. The oracle therefore runs on this page.
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(`<!doctype html><html><head><title>AX Oracle</title></head><body>
<h1>Welcome</h1><button aria-label="Save it">Save</button>
<input id="nm" type="text" aria-label="Name">
<a href="/x">Go</a><nav><a href="/y">Nav link</a></nav>
<button disabled>Off</button></body></html>`);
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
    const session = await ctx.newCDPSession(page);
    const send = async (method, params = {}) => session.send(method, params);

    // ---- Full tree (no enable) ----
    let full;
    try {
      full = await send('Accessibility.getFullAXTree');
      check('1-root', full?.nodes?.[0]?.role?.value === 'RootWebArea' && full.nodes[0].name?.value === 'AX Fixture',
        `root=${JSON.stringify(full?.nodes?.[0])}`);
    } catch (e) { check('1-root', false, e.message); }
    const nodes = full?.nodes ?? [];
    const N = (role, name) => byRole(nodes, role, name);

    check('2-h1-level-1', N('heading', 'Welcome').length === 1 && propIs(N('heading', 'Welcome')[0], 'level', 1),
      JSON.stringify(N('heading', 'Welcome')[0]?.properties));
    check('3-h2-level-2', N('heading', 'Sub').length === 1 && propIs(N('heading', 'Sub')[0], 'level', 2),
      JSON.stringify(N('heading', 'Sub')[0]?.properties));
    check('4-button-aria-label', N('button', 'Save it').length === 1,
      `buttons=${N('button').map((b) => b.name?.value).join(',')}`);
    check('5-textbox-for-label', N('textbox', 'Name').length === 1 && N('textbox', 'Name')[0].value?.value === '',
      JSON.stringify(N('textbox', 'Name')[0]?.value));
    check('6-textbox-aria-label', N('textbox', 'Email').length === 1,
      `textboxes=${N('textbox').map((b) => b.name?.value).join(',')}`);
    check('7-link', N('link', 'Go').length === 1, `links=${N('link').map((b) => b.name?.value).join(',')}`);
    check('8-navigation', N('navigation').length === 1, `nav=${N('navigation').length}`);
    const off = N('button', 'Off')[0];
    check('9-disabled-button', !!off && propIs(off, 'disabled', true), JSON.stringify(off?.properties));
    const cb = N('checkbox', 'Remember me')[0];
    check('10-checkbox-checked', !!cb && prop(cb, 'checked')?.value === 'true',
      JSON.stringify(cb?.properties));
    check('11-img-alt', N('img', 'Logo').length === 1, `imgs=${N('img').map((b) => b.name?.value).join(',')}`);
    const emptyAlt = nodes.find((n) => (n.ignoredReasons ?? []).some((r) => r.name === 'emptyAlt'));
    check('12-empty-alt-ignored', !!emptyAlt && emptyAlt.ignored === true && emptyAlt.role?.value === 'img',
      JSON.stringify(emptyAlt));
    check('13-display-none-omitted', N('button', 'Hidden btn').length === 0,
      `found=${N('button', 'Hidden btn').length}`);
    const visBtn = N('button', 'Vis btn')[0];
    check('14-visibility-hidden-ignored', !!visBtn && visBtn.ignored === true
      && (visBtn.ignoredReasons ?? []).some((r) => r.name === 'notVisible'),
      JSON.stringify(visBtn));
    const shh = N('button', 'Shh btn')[0];
    check('15-aria-hidden-subtree', !!shh && shh.ignored === true
      && (shh.ignoredReasons ?? []).some((r) => r.name === 'ariaHiddenSubtree')
      && nodes.some((n) => (n.ignoredReasons ?? []).some((r) => r.name === 'ariaHiddenElement')),
      JSON.stringify(shh));
    check('16-presentation-promotes', N('button', 'Inner btn').length === 1
      && !nodes.some((n) => n.role?.value === 'presentation'),
      `inner=${N('button', 'Inner btn').length}`);
    const combo = N('combobox')[0];
    const optB = N('option', 'Banana')[0];
    const optA = N('option', 'Apple')[0];
    check('17-combobox-value', !!combo && combo.value?.value === 'Banana'
      && propIs(optB, 'selected', true) && propIs(optA, 'selected', false),
      `comboValue=${JSON.stringify(combo?.value)} optB=${JSON.stringify(optB?.properties)}`);
    const slider = N('slider')[0];
    check('18-slider-value-42', !!slider && slider.value?.type === 'number' && slider.value?.value === 42,
      JSON.stringify(slider?.value));
    const menu = N('button', 'Menu')[0];
    check('19-expanded-button', !!menu && propIs(menu, 'expanded', true),
      JSON.stringify(menu?.properties));
    const hello = N('StaticText', 'Hello')[0];
    const helloParent = hello ? nodes.find((n) => n.nodeId === hello.parentId) : null;
    check('20-static-text', !!hello && helloParent?.role?.value === 'generic',
      `parent=${helloParent?.role?.value}`);
    check('21-list-listitem', N('list').length === 1 && N('listitem').length === 2
      && N('listitem').every((li) => li.name?.value === ''),
      `lists=${N('list').length} items=${N('listitem').length}`);
    check('22-table-caption', N('table', 'Data').length === 1, `tables=${N('table').map((b) => b.name?.value).join(',')}`);
    const ta = N('textbox', 'Notes')[0];
    check('23-textarea-required-multiline', !!ta && propIs(ta, 'required', true) && propIs(ta, 'multiline', true),
      JSON.stringify(ta?.properties));
    const focusDiv = nodes.find((n) => n.role?.value === 'generic' && propIs(n, 'focusable', true));
    check('24-tabindex-focusable', !!focusDiv, `focusables=${nodes.filter((n) => propIs(n, 'focusable', true)).length}`);
    check('25-required-textbox', N('textbox').some((t) => propIs(t, 'required', true)),
      `textboxes=${N('textbox').map((b) => `${b.name?.value}:${JSON.stringify(prop(b, 'required'))}`).join(',')}`);
    const described = nodes.find((n) => n.description?.value === 'More info');
    check('26-aria-describedby', !!described, `described=${JSON.stringify(described?.description)}`);
    try {
      const d0 = await send('Accessibility.getFullAXTree', { depth: 0 });
      check('27-depth-0-root-only', d0?.nodes?.length === 1 && d0.nodes[0].role?.value === 'RootWebArea',
        `count=${d0?.nodes?.length}`);
    } catch (e) { check('27-depth-0-root-only', false, e.message); }

    // ---- Partial tree (three id forms) ----
    let buttonNodeId;
    let buttonBackendId;
    try {
      const doc = await send('DOM.getDocument', { depth: -1 });
      const btn = findDomNode(doc.root, (n) => n.nodeName === 'BUTTON');
      buttonNodeId = btn?.nodeId;
      buttonBackendId = btn?.backendNodeId;
    } catch (e) { check('28-partial-by-nodeId', false, e.message); }
    const partialOk = (tree, label) => {
      const first = tree?.nodes?.[0];
      return first?.role?.value === 'button' && first?.name?.value === 'Save it';
    };
    try {
      const t = await send('Accessibility.getPartialAXTree', { nodeId: buttonNodeId, fetchRelatives: false });
      check('28-partial-by-nodeId', partialOk(t), `nodes=${t?.nodes?.length} first=${JSON.stringify(t?.nodes?.[0])}`);
    } catch (e) { check('28-partial-by-nodeId', false, e.message); }
    try {
      const t = await send('Accessibility.getPartialAXTree', { backendNodeId: buttonBackendId, fetchRelatives: false });
      check('29-partial-by-backendNodeId', partialOk(t), `nodes=${t?.nodes?.length}`);
    } catch (e) { check('29-partial-by-backendNodeId', false, e.message); }
    try {
      const ev = await send('Runtime.evaluate', { expression: "document.querySelector('button')" });
      const objectId = ev?.result?.objectId;
      const t = await send('Accessibility.getPartialAXTree', { objectId, fetchRelatives: false });
      check('30-partial-by-objectId', !!objectId && partialOk(t), `objectId=${objectId} nodes=${t?.nodes?.length}`);
    } catch (e) { check('30-partial-by-objectId', false, e.message); }
    try {
      const t = await send('Accessibility.getPartialAXTree', { nodeId: buttonNodeId, fetchRelatives: false });
      check('31-partial-no-relatives', t?.nodes?.length === 2
        && t.nodes[0].role?.value === 'button' && t.nodes[1].role?.value === 'StaticText',
        `nodes=${t?.nodes?.map((n) => n.role?.value).join(',')}`);
    } catch (e) { check('31-partial-no-relatives', false, e.message); }
    try {
      const t = await send('Accessibility.getPartialAXTree', { nodeId: buttonNodeId });
      const hasRoot = t?.nodes?.some((n) => n.role?.value === 'RootWebArea');
      const hasButton = t?.nodes?.some((n) => n.role?.value === 'button' && n.name?.value === 'Save it');
      check('32-partial-relatives-default', !!hasRoot && !!hasButton, `nodes=${t?.nodes?.length}`);
    } catch (e) { check('32-partial-relatives-default', false, e.message); }

    // ---- Enable-gated methods ----
    // Two probes per check: Playwright for the success paths
    // (it drops the numeric error code, so the "without
    // enable" error is asserted on the message there), raw WS
    // for the -32602 code itself (M150 rule).
    const errMsg = (e) => String(e?.message ?? e);
    try {
      await send('Accessibility.getRootAXNode');
      check('33-root-requires-enable', false, 'getRootAXNode succeeded without enable');
    } catch (e) {
      check('33-root-requires-enable', errMsg(e).includes('not enabled'), errMsg(e));
    }
    try {
      await send('Accessibility.enable');
      const r = await send('Accessibility.getRootAXNode');
      const okRoot = r?.node?.role?.value === 'RootWebArea';
      await send('Accessibility.disable');
      let errAfter = false;
      try { await send('Accessibility.getRootAXNode'); } catch (e) { errAfter = errMsg(e).includes('not enabled'); }
      check('33-root-requires-enable', okRoot && errAfter,
        `root=${okRoot} afterDisableErr=${errAfter}`);
    } catch (e) { check('33-root-requires-enable', false, e.message); }

    try {
      await send('Accessibility.getChildAXNodes', { axNodeId: '1' });
      check('34-child-requires-enable', false, 'getChildAXNodes succeeded without enable');
    } catch (e) {
      check('34-child-requires-enable', errMsg(e).includes('not enabled'), errMsg(e));
    }
    try {
      await send('Accessibility.enable');
      const kids = await send('Accessibility.getChildAXNodes', { axNodeId: full.nodes[0].nodeId });
      const hasBody = (kids?.nodes ?? []).some((n) => n.role?.value === 'generic');
      check('34-child-requires-enable', hasBody, `kids=${kids?.nodes?.length}`);
      await send('Accessibility.disable');
    } catch (e) { check('34-child-requires-enable', false, e.message); }

    try {
      await send('Accessibility.getAXNodeAndAncestors', { nodeId: buttonNodeId });
      check('35-ancestors-requires-enable', false, 'getAXNodeAndAncestors succeeded without enable');
    } catch (e) {
      check('35-ancestors-requires-enable', errMsg(e).includes('not enabled'), errMsg(e));
    }
    try {
      await send('Accessibility.enable');
      const chain = await send('Accessibility.getAXNodeAndAncestors', { nodeId: buttonNodeId });
      const first = chain?.nodes?.[0];
      const last = chain?.nodes?.[chain.nodes.length - 1];
      check('35-ancestors-requires-enable',
        first?.role?.value === 'button' && first?.name?.value === 'Save it'
        && last?.role?.value === 'RootWebArea',
        `chain=${chain?.nodes?.map((n) => n.role?.value).join('>')}`);
      await send('Accessibility.disable');
    } catch (e) { check('35-ancestors-requires-enable', false, e.message); }

    // ---- Raw WS: the -32602 codes (M150 rule) ----
    try {
      const list = await new Promise((resolve, reject) => {
        http.get(`http://127.0.0.1:${port}/json/list`, (res) => {
          let b = ''; res.on('data', (d) => { b += d; }); res.on('end', () => resolve(JSON.parse(b)));
        }).on('error', reject);
      });
      const pageEntry = list.find((e) => e.type === 'page');
      const ws = new WebSocket(pageEntry.webSocketDebuggerUrl);
      await new Promise((resolve, reject) => { ws.on('open', resolve); ws.on('error', reject); });
      const att = await wsCall(ws, 1, 'Target.attachToTarget', { targetId: pageEntry.id, flatten: true });
      const sid = att?.sessionId;
      if (typeof sid !== 'string') {
        check('33-root-requires-enable', false, `attach=${JSON.stringify(att)}`);
        check('34-child-requires-enable', false, `attach=${JSON.stringify(att)}`);
        check('35-ancestors-requires-enable', false, `attach=${JSON.stringify(att)}`);
      } else {
        const codeOf = async (id, method, params = {}) => {
          try { await wsCall(ws, id, method, params, sid); return null; }
          catch (e) {
            const m = String(e.message).match(/code (-?\d+)/);
            return m ? Number(m[1]) : null;
          }
        };
        const c33 = await codeOf(2, 'Accessibility.getRootAXNode');
        check('33-root-requires-enable', c33 === -32602, `code=${c33}`);
        const c34 = await codeOf(3, 'Accessibility.getChildAXNodes', { axNodeId: '1' });
        check('34-child-requires-enable', c34 === -32602, `code=${c34}`);
        const c35 = await codeOf(4, 'Accessibility.getAXNodeAndAncestors', { nodeId: buttonNodeId });
        check('35-ancestors-requires-enable', c35 === -32602, `code=${c35}`);
        // After enable on THIS session, a bogus axNodeId is
        // still -32602 (engine error, not the enable error).
        // The enable call itself is guarded so a missing
        // domain (negctl) records only this one check, not
        // the section's catch-all three.
        let enabledRaw = await wsCall(ws, 5, 'Accessibility.enable', {}, sid).then(() => true, () => false);
        if (enabledRaw) {
          const cBogus = await codeOf(6, 'Accessibility.getChildAXNodes', { axNodeId: '999999' });
          check('34-child-requires-enable', cBogus === -32602, `bogusCode=${cBogus}`);
        } else {
          check('34-child-requires-enable', false, 'Accessibility.enable failed on raw session');
        }
      }
      ws.close();
    } catch (e) {
      check('33-root-requires-enable', false, e.message);
      check('34-child-requires-enable', false, e.message);
      check('35-ancestors-requires-enable', false, e.message);
    }

    // ---- Query ----
    try {
      const doc = await send('DOM.getDocument', { depth: -1 });
      const docNodeId = doc?.root?.nodeId;
      const byRole = await send('Accessibility.queryAXTree', { nodeId: docNodeId, role: 'button' });
      const byName = await send('Accessibility.queryAXTree', { nodeId: docNodeId, accessibleName: 'Save it' });
      const all = await send('Accessibility.queryAXTree', { nodeId: docNodeId });
      check('36-queryAXTree',
        byRole?.nodes?.length === 6 && byName?.nodes?.length === 1
        && all?.nodes?.length === nodes.length,
        `role=${byRole?.nodes?.length} name=${byName?.nodes?.length} all=${all?.nodes?.length} full=${nodes.length}`);
    } catch (e) { check('36-queryAXTree', false, e.message); }

    // ---- Independent oracle: Playwright's own ariaSnapshot ----
    // Runs on /oracle (th-free — see the server comment above).
    try {
      await page.goto(`http://127.0.0.1:${fixturePort}/oracle`);
      const snap = await page.ariaSnapshot();
      check('37-ariaSnapshot-oracle',
        snap.includes('heading "Welcome"') && snap.includes('button "Save it"')
        && snap.includes('textbox "Name"') && snap.includes('link "Go"'),
        snap.split('\n').slice(0, 8).join(' | '));
    } catch (e) { check('37-ariaSnapshot-oracle', false, e.message); }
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
