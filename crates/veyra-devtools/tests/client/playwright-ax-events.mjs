// M163 gate: CDP `Accessibility.loadComplete` / `Accessibility.nodesUpdated`
// events (chain item 7; see docs/M163_PLAN.md §3 + the eval §3).
//
// Checks (numbered; one `evaluate` helper, TOTAL — every evaluate and
// every session.send is try/catch, the M157 gate-totality lesson):
//   (1) no `loadComplete` without `enable` (VACUOUS on the old binary)
//   (2) after `enable` + goto: exactly one `loadComplete`,
//       root.role RootWebArea, root.name = page title
//   (3) `loadComplete` root nodeId === `getFullAXTree` root nodeId (D1)
//   (4) second navigation (different title): `loadComplete` again
//       with the NEW root (new title; root nodeId === the new
//       document's `getFullAXTree` root — ids are document-scoped,
//       the registry re-mints from 1 per load, so cross-document
//       id INEQUALITY is not asserted; see the eval §4)
//   (5) `getFullAXTree`, then button textContent change:
//       `nodesUpdated` containing the button (new name)
//   (6) `getPartialAXTree` on `#box` ONLY (fetchRelatives:false,
//       fresh document so nothing else is recorded), then mutate a
//       node in `#other`: NO `nodesUpdated` in 500 ms — then the
//       positive control: mutate the button (requested) and a
//       `nodesUpdated` DOES arrive (so the negative half is not
//       vacuous; without the control this check would pass 4/13
//       on the old binary — see the eval §4)
//   (7) no-op evaluate: NO `nodesUpdated` in 500 ms (VACUOUS old)
//   (8) `setAttribute("aria-label", ...)` on the requested button:
//       `nodesUpdated` with the new name
//   (9) append a new element inside requested `#box`: `nodesUpdated`
//       contains the `#box` parent and does NOT contain the new node
//  (10) stable ids (D1): button nodeId before an insert-before ===
//       after (the insert shifts per-build counters on the old
//       binary, so this FAILS there)
//  (11) remove a requested node: no crash; the parent is emitted
//       with the updated children list; no removal entry
//  (12) `disable`, then mutate: NO `nodesUpdated` (VACUOUS old)
//  (13) `page.setContent` (fresh content): `loadComplete` with the
//       new root
//
// All mutations go through THIS session's `Runtime.evaluate` —
// NOT `page.evaluate`. The `nodesUpdated` post-step is
// per-issuing-session by design (plan D3: the extras ride the
// dispatching session's response): a mutation made through
// Playwright's own session is picked up on the AX session's NEXT
// command (the AX cursor only advances when an AX-state session
// drains), so a `page.evaluate` mutation would not produce an
// event in this check's window. `page.goto` / `page.setContent`
// stay Playwright-level: `loadComplete` is a broadcast and
// reaches every `ax_enabled` session regardless of who
// navigated (checks 1-4 prove it).
//
// Negctl vs the M162 binary: expect 3/13 — checks 1, 7, 12 pass
// vacuously there; the other 10 fail (no such event exists, or —
// check 10 — the counter ids shift).
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency
// except check 13, which IS the setContent check).
//
// Usage: node playwright-ax-events.mjs
// Exit 0 = all 13 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const PAGE = (title) => `<!doctype html><html><head><title>${title}</title></head><body>
<h1>Welcome</h1>
<div id="box"><button id="save">Save</button><label for="nm">Name</label><input id="nm" type="text"><span id="inner">Inner</span></div>
<div id="other"><p id="other-p">Other text</p><span>Other span</span></div>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function main() {
  // Fixture server (loopback, ephemeral port).
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(PAGE('AX Events'));
    } else if (req.url === '/two') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(PAGE('AX Events Two'));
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
    const session = await ctx.newCDPSession(page);

    // Event collectors (markers delimit each check's window).
    const loadCompletes = [];
    const nodesUpdateds = [];
    session.on('Accessibility.loadComplete', (e) => loadCompletes.push(e));
    session.on('Accessibility.nodesUpdated', (e) => nodesUpdateds.push(e));

    // TOTAL session.send: never throws out of the harness.
    const send = async (method, params = {}) => {
      try {
        return { ok: true, v: await session.send(method, params) };
      } catch (e) {
        return { ok: false, err: String(e?.message ?? e) };
      }
    };
    // TOTAL evaluate, over THIS session's Runtime.evaluate
    // (see the header: mutations must ride the AX session).
    // A JS throw is a FAILED evaluate (exceptionDetails), not
    // a silent ok — a throwing mutation must fail fast with a
    // clear message instead of timing out the event wait.
    // An "Execution context was destroyed" rejection is
    // RETRIED (up to 3x, 200 ms apart): the navigate burst
    // recreates the main world after `goto` resolves, and an
    // evaluate issued into that replacement window fails
    // spuriously (the M161 gate's known race — the `loadComplete`
    // tree build in the `LoadFired` arm widens the window
    // slightly, so the retry matters here).
    const ev = async (expr) => {
      for (let attempt = 0; attempt < 3; attempt++) {
        try {
          const v = await session.send('Runtime.evaluate', { expression: expr });
          const ex = v?.result?.exceptionDetails ?? v?.exceptionDetails;
          if (ex) return { ok: false, err: `JS threw: ${JSON.stringify(ex.exception?.description ?? ex.text ?? ex)}` };
          return { ok: true, v };
        } catch (e) {
          const msg = String(e?.message ?? e);
          if (msg.includes('Execution context was destroyed') && attempt < 2) {
            await sleep(200);
            continue;
          }
          return { ok: false, err: msg };
        }
      }
      return { ok: false, err: 'evaluate retries exhausted' };
    };
    // Wait until pred() is true (poll 50 ms) or timeoutMs elapses.
    const waitFor = async (pred, timeoutMs = 5000) => {
      const end = Date.now() + timeoutMs;
      for (;;) {
        if (pred()) return true;
        if (Date.now() >= end) return false;
        await sleep(50);
      }
    };
    const nodesWith = (events, role, name) =>
      events.flatMap((e) => e.nodes ?? []).filter((n) => n.role?.value === role
        && (name === undefined || n.name?.value === name));
    const byBackend = (events, backendId) =>
      events.flatMap((e) => e.nodes ?? []).filter((n) => n.backendDOMNodeId === backendId);

    // ---- (1) no loadComplete without enable ----
    await page.goto(`http://127.0.0.1:${fixturePort}/`);
    await sleep(500);
    check('1-no-loadComplete-without-enable', loadCompletes.length === 0,
      `got=${loadCompletes.length}`);

    // ---- (2) enable + goto: exactly one loadComplete ----
    const en = await send('Accessibility.enable');
    const lcMark2 = loadCompletes.length;
    await page.goto(`http://127.0.0.1:${fixturePort}/`);
    const got2 = await waitFor(() => loadCompletes.length === lcMark2 + 1);
    const root2 = got2 ? loadCompletes[lcMark2].root : null;
    check('2-loadComplete-after-enable', en.ok && got2 && loadCompletes.length === lcMark2 + 1
      && root2?.role?.value === 'RootWebArea' && root2?.name?.value === 'AX Events',
      `enableOk=${en.ok} events=${loadCompletes.length - lcMark2} root=${JSON.stringify(root2)}`);

    // ---- (3) loadComplete root nodeId === getFullAXTree root ----
    const full3 = await send('Accessibility.getFullAXTree');
    check('3-loadComplete-root-matches-full-tree',
      full3.ok && !!root2 && full3.v?.nodes?.[0]?.nodeId === root2.nodeId,
      `fullRoot=${full3.v?.nodes?.[0]?.nodeId} eventRoot=${root2?.nodeId}`);

    // ---- (4) second navigation: loadComplete again, new root ----
    const lcMark4 = loadCompletes.length;
    await page.goto(`http://127.0.0.1:${fixturePort}/two`);
    const got4 = await waitFor(() => loadCompletes.length === lcMark4 + 1);
    const root4 = got4 ? loadCompletes[lcMark4].root : null;
    const full4 = await send('Accessibility.getFullAXTree');
    check('4-loadComplete-second-navigation',
      got4 && loadCompletes.length === lcMark4 + 1
        && root4?.role?.value === 'RootWebArea' && root4?.name?.value === 'AX Events Two'
        && full4.ok && full4.v?.nodes?.[0]?.nodeId === root4?.nodeId,
      `events=${loadCompletes.length - lcMark4} root=${JSON.stringify(root4)} fullRoot=${full4.v?.nodes?.[0]?.nodeId}`);

    // ---- (5) full tree, then button text change -> nodesUpdated ----
    const full5 = await send('Accessibility.getFullAXTree');
    const nuMark5 = nodesUpdateds.length;
    const mut5 = await ev(`document.getElementById('save').textContent = 'Saved!'`);
    const got5 = await waitFor(() => nodesUpdateds.length > nuMark5);
    const btn5 = got5 ? nodesWith(nodesUpdateds.slice(nuMark5), 'button', 'Saved!') : [];
    check('5-nodesUpdated-button-text-change',
      full5.ok && mut5.ok && got5 && btn5.length >= 1,
      `events=${nodesUpdateds.length - nuMark5} buttons=${JSON.stringify(btn5.map((b) => b.name?.value))}`);

    // ---- (6) partial tree on #box ONLY, mutate #other: nothing ----
    // Fresh navigation first: it clears the recorded set (the
    // full tree from check 5 recorded everything, including
    // #other — without the fresh document this check could not
    // test the never-requested clause at all).
    await page.goto(`http://127.0.0.1:${fixturePort}/`);
    const boxObj = await send('Runtime.evaluate', { expression: `document.getElementById('box')` });
    const boxObjectId = boxObj.ok ? boxObj.v?.result?.objectId : undefined;
    const part6 = await send('Accessibility.getPartialAXTree', { objectId: boxObjectId, fetchRelatives: false });
    const boxNode6 = part6.ok ? (part6.v?.nodes ?? []).find((n) => n.parentId === undefined) : null;
    const boxBackend6 = boxNode6?.backendDOMNodeId;
    const nuMark6 = nodesUpdateds.length;
    const mut6 = await ev(`document.getElementById('other-p').textContent = 'Changed other'`);
    await sleep(500);
    const quiet6 = nodesUpdateds.length === nuMark6;
    // Positive control: the button IS requested — mutating it
    // must produce a nodesUpdated (else the negative half above
    // proves nothing about the machinery).
    const mut6b = await ev(`document.getElementById('save').textContent = 'Save6'`);
    const got6b = await waitFor(() => nodesUpdateds.length > nuMark6);
    const btn6b = got6b ? nodesWith(nodesUpdateds.slice(nuMark6), 'button', 'Save6') : [];
    check('6-never-requested-no-event',
      !!boxObjectId && part6.ok && !!boxNode6 && mut6.ok && quiet6 && mut6b.ok && got6b && btn6b.length >= 1,
      `boxBackend=${boxBackend6} quiet=${quiet6} controlButtons=${btn6b.length}`);

    // ---- (7) no-op evaluate: nothing ----
    const nuMark7 = nodesUpdateds.length;
    const mut7 = await ev(`1 + 1`);
    await sleep(500);
    check('7-noop-evaluate-no-event', mut7.ok && nodesUpdateds.length === nuMark7,
      `events=${nodesUpdateds.length - nuMark7}`);

    // ---- (8) aria-label on the requested button ----
    const nuMark8 = nodesUpdateds.length;
    const mut8 = await ev(`document.getElementById('save').setAttribute('aria-label', 'Save now')`);
    const got8 = await waitFor(() => nodesUpdateds.length > nuMark8);
    const btn8 = got8 ? nodesWith(nodesUpdateds.slice(nuMark8), 'button', 'Save now') : [];
    check('8-nodesUpdated-aria-label', mut8.ok && got8 && btn8.length >= 1,
      `events=${nodesUpdateds.length - nuMark8} buttons=${JSON.stringify(btn8.map((b) => b.name?.value))}`);

    // ---- (9) append inside #box: parent emitted, new node not ----
    const nuMark9 = nodesUpdateds.length;
    const mut9 = await ev(`(() => { const s = document.createElement('span'); s.textContent = 'Brand new'; document.getElementById('box').appendChild(s); return 'ok'; })()`);
    const got9 = await waitFor(() => nodesUpdateds.length > nuMark9);
    const ev9 = nodesUpdateds.slice(nuMark9);
    const box9 = got9 ? byBackend(ev9, boxBackend6) : [];
    const new9 = nodesWith(ev9, 'StaticText', 'Brand new');
    check('9-append-parent-emitted-new-node-not',
      mut9.ok && got9 && box9.length >= 1 && new9.length === 0,
      `boxEmitted=${box9.length} newNodeEmitted=${new9.length}`);

    // ---- (10) stable ids across an insert-before ----
    const full10a = await send('Accessibility.getFullAXTree');
    const btn10a = (full10a.v?.nodes ?? []).find((n) => n.role?.value === 'button');
    const id10a = btn10a?.nodeId;
    const mut10 = await ev(`(() => { const pre = document.createElement('em'); pre.textContent = 'pre'; const box = document.getElementById('box'); box.insertBefore(pre, document.getElementById('save')); return 'ok'; })()`);
    const full10b = await send('Accessibility.getFullAXTree');
    const btn10b = (full10b.v?.nodes ?? []).find((n) => n.role?.value === 'button');
    check('10-stable-ids-across-insert',
      full10a.ok && mut10.ok && full10b.ok && !!id10a && btn10b?.nodeId === id10a,
      `before=${id10a} after=${btn10b?.nodeId}`);

    // ---- (11) remove a requested node: parent emitted, no removal entry ----
    // NOTE: `ChildNode.remove()` does NOT exist in Veyra (pre-existing
    // DOM gap — no `remove()` binding, only `removeChild`), so the
    // removal goes through `removeChild`; the oracle is about the
    // EVENT, not the removal API.
    const full11 = await send('Accessibility.getFullAXTree');
    const innerText11 = (full11.v?.nodes ?? []).find((n) => n.role?.value === 'StaticText' && n.name?.value === 'Inner');
    const innerNode11 = innerText11
      ? (full11.v?.nodes ?? []).find((n) => n.nodeId === innerText11.parentId)
      : null;
    const innerBackend11 = innerNode11?.backendDOMNodeId;
    const nuMark11 = nodesUpdateds.length;
    const mut11 = await ev(`document.getElementById('box').removeChild(document.getElementById('inner'))`);
    const got11 = await waitFor(() => nodesUpdateds.length > nuMark11);
    const ev11 = nodesUpdateds.slice(nuMark11);
    const box11 = got11 ? byBackend(ev11, boxBackend6) : [];
    const removed11 = innerBackend11 === undefined ? [] : byBackend(ev11, innerBackend11);
    check('11-remove-parent-emitted-no-removal-entry',
      full11.ok && !!innerNode11 && mut11.ok && got11 && box11.length >= 1 && removed11.length === 0,
      `boxEmitted=${box11.length} removedEmitted=${removed11.length}`);

    // ---- (12) disable, then mutate: nothing ----
    const dis = await send('Accessibility.disable');
    const nuMark12 = nodesUpdateds.length;
    const mut12 = await ev(`document.getElementById('save').textContent = 'After disable'`);
    await sleep(500);
    check('12-no-event-after-disable', dis.ok && mut12.ok && nodesUpdateds.length === nuMark12,
      `events=${nodesUpdateds.length - nuMark12}`);

    // ---- (13) setContent: loadComplete with the new root ----
    // Check 13: setContent emits loadComplete — re-enable first
    // (check 12 disabled AX; no loadComplete can arrive while
    // disabled).
    await session.send('Accessibility.enable');
    const lcMark13 = loadCompletes.length;
    await page.setContent(`<!doctype html><html><head><title>Fresh Content</title></head><body><h1>Fresh</h1></body></html>`);
    const got13 = await waitFor(() => loadCompletes.length === lcMark13 + 1);
    const root13 = got13 ? loadCompletes[lcMark13].root : null;
    check('13-loadComplete-after-setContent',
      got13 && loadCompletes.length === lcMark13 + 1
        && root13?.role?.value === 'RootWebArea' && root13?.name?.value === 'Fresh Content',
      `events=${loadCompletes.length - lcMark13} root=${JSON.stringify(root13)}`);
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixtureServer.close();
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok).map((r) => r.name);
  console.log(JSON.stringify({ ok: failed.length === 0, passed, failed, total: results.length }));
  process.exit(failed.length === 0 ? 0 : 1);
}

main().catch((e) => {
  console.error(`[FAIL] harness: ${e?.stack ?? e}`);
  console.log(JSON.stringify({ ok: false, passed: 0, failed: ['harness'], total: 13 }));
  process.exit(1);
});
