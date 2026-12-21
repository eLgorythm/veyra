// M148 gate: `Target.attachToBrowserTarget`.
// Checks (numbered; see docs/M148_PLAN.md §3):
//  (1) browser.newBrowserCDPSession() returns a session
//  (2) Browser.getVersion through it
//  (3) Target.getTargets through it: browser target first + page target;
//      browser entry attached === true (M148 §1.4)
//  (4) context.newCDPSession(page) + Runtime.evaluate 1+1 → 2
//  (5) Runtime.enable through the page session, then a throwing
//      evaluate → Runtime.exceptionThrown arrives on that session
//  (6) a NEW page while the browser session is attached →
//      Target.targetCreated arrives on the browser session
//  (7) raw WS: detach a browser session → {} and NO following
//      Runtime.executionContextDestroyed (M148 §1.3)
//  (8) raw WS: a command with the dead sessionId → -32602
//      "Unknown session id"
//  (9) raw WS: detach a page session → {} AND the
//      Runtime.executionContextDestroyed event still arrives
//
// Checks 1–6 use Playwright; 7–9 use a raw WebSocket (the detach
// extras are plain connection-level messages, which Playwright's
// session objects cannot observe after disposal).
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node playwright-target-attach-browser.mjs
// Exit 0 = all 9 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';
import { createRequire } from 'node:module';

const require = createRequire(
  new URL('../../../../crates/veyra-bidi/tests/client/node_modules/ws/package.json', import.meta.url),
);
const WebSocket = require('ws');

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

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

async function main() {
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

    // (1) newBrowserCDPSession
    let browserSession = null;
    try {
      browserSession = await browser.newBrowserCDPSession();
      check('1-newBrowserCDPSession', !!browserSession, 'session obtained');
    } catch (e) {
      check('1-newBrowserCDPSession', false, e.message);
    }

    // (2) Browser.getVersion through the browser session
    if (browserSession) {
      try {
        const v = await browserSession.send('Browser.getVersion');
        check('2-getVersion-via-browser-session',
          typeof v?.protocolVersion === 'string' && v.protocolVersion.length > 0,
          JSON.stringify(v));
      } catch (e) { check('2-getVersion-via-browser-session', false, e.message); }
    } else { check('2-getVersion-via-browser-session', false, 'no browser session'); }

    // (3) Target.getTargets through the browser session
    if (browserSession) {
      try {
        const t = await browserSession.send('Target.getTargets');
        const infos = t?.targetInfos ?? [];
        const first = infos[0];
        const hasPage = infos.some((i) => i.type === 'page');
        check('3-getTargets-via-browser-session',
          first?.type === 'browser' && hasPage && first?.attached === true,
          `first=${JSON.stringify(first)} pages=${infos.filter((i) => i.type === 'page').length}`);
      } catch (e) { check('3-getTargets-via-browser-session', false, e.message); }
    } else { check('3-getTargets-via-browser-session', false, 'no browser session'); }

    // (4) newCDPSession(page) + evaluate
    let pageSession = null;
    try {
      pageSession = await ctx.newCDPSession(page);
      const r = await pageSession.send('Runtime.evaluate', { expression: '1+1', returnByValue: true });
      check('4-newCDPSession-evaluate', r?.result?.value === 2, JSON.stringify(r?.result));
    } catch (e) { check('4-newCDPSession-evaluate', false, e.message); }

    // (5) exceptionThrown on the page session
    if (pageSession) {
      try {
        const evP = new Promise((resolve) => {
          const t = setTimeout(() => resolve(null), 5_000);
          pageSession.on('Runtime.exceptionThrown', (ev) => { clearTimeout(t); resolve(ev); });
        });
        await pageSession.send('Runtime.enable');
        await pageSession.send('Runtime.evaluate', { expression: 'throw new Error("boom-gate")' }).catch(() => {});
        const ev = await evP;
        check('5-exceptionThrown-on-page-session', !!ev?.exceptionDetails,
          ev ? `text=${ev.exceptionDetails?.text ?? '?'}` : 'TIMEOUT-no-event');
      } catch (e) { check('5-exceptionThrown-on-page-session', false, e.message); }
    } else { check('5-exceptionThrown-on-page-session', false, 'no page session'); }

    // (6) targetCreated on the browser session for a NEW page
    if (browserSession) {
      try {
        await browserSession.send('Target.setDiscoverTargets', { discover: true });
        const evP = new Promise((resolve) => {
          const t = setTimeout(() => resolve(null), 5_000);
          browserSession.on('Target.targetCreated', (ev) => {
            if (ev?.targetInfo?.type === 'page') { clearTimeout(t); resolve(ev); }
          });
        });
        const page2 = await ctx.newPage();
        const ev = await evP;
        check('6-targetCreated-on-browser-session', !!ev?.targetInfo,
          ev ? `targetId=${ev.targetInfo.targetId}` : 'TIMEOUT-no-event');
        await page2.close();
      } catch (e) { check('6-targetCreated-on-browser-session', false, e.message); }
    } else { check('6-targetCreated-on-browser-session', false, 'no browser session'); }

    // (7–9) raw WS observations. /json/list for the ws URLs.
    const list = await new Promise((resolve, reject) => {
      http.get(`http://127.0.0.1:${port}/json/list`, (res) => {
        let b = ''; res.on('data', (d) => { b += d; }); res.on('end', () => resolve(JSON.parse(b)));
      }).on('error', reject);
    });
    const browserEntry = list.find((e) => e.type === 'browser');
    const pageEntry = list.find((e) => e.type === 'page');

    // (7)+(8) browser session over raw WS
    if (browserEntry) {
      const ws = new WebSocket(browserEntry.webSocketDebuggerUrl);
      await new Promise((resolve, reject) => { ws.on('open', resolve); ws.on('error', reject); });
      const seen = [];
      ws.on('message', (data) => {
        try { seen.push(JSON.parse(data.toString())); } catch {}
      });
      try {
        const att = await wsCall(ws, 1, 'Target.attachToBrowserTarget', {});
        const sid = att?.sessionId;
        if (typeof sid === 'string') {
          seen.length = 0;
          const det = await wsCall(ws, 2, 'Target.detachFromTarget', { sessionId: sid });
          const isEmpty = det && Object.keys(det).length === 0;
          await sleep(1500);
          const destroyed = seen.filter((m) => m.method === 'Runtime.executionContextDestroyed');
          check('7-detach-browser-session-no-destroyed-event',
            isEmpty && destroyed.length === 0,
            `detach=${JSON.stringify(det)} destroyedSeen=${destroyed.length}`);
          // (8) dead sessionId → -32602 Unknown session id
          try {
            await wsCall(ws, 3, 'Runtime.evaluate', { expression: '1+1' }, sid);
            check('8-dead-session-errors', false, 'evaluate unexpectedly succeeded');
          } catch (e) {
            check('8-dead-session-errors',
              e.message.includes('-32602') && e.message.includes('Unknown session id'),
              e.message);
          }
        } else {
          check('7-detach-browser-session-no-destroyed-event', false, `attach=${JSON.stringify(att)}`);
          check('8-dead-session-errors', false, 'no browser sessionId');
        }
      } catch (e) { check('7-detach-browser-session-no-destroyed-event', false, e.message); check('8-dead-session-errors', false, e.message); }
      ws.close();
    } else {
      check('7-detach-browser-session-no-destroyed-event', false, 'no browser entry in /json/list');
      check('8-dead-session-errors', false, 'no browser entry in /json/list');
    }

    // (9) page session over raw WS: detach MUST still emit destroyed
    if (pageEntry) {
      const ws = new WebSocket(pageEntry.webSocketDebuggerUrl);
      await new Promise((resolve, reject) => { ws.on('open', resolve); ws.on('error', reject); });
      const seen = [];
      ws.on('message', (data) => {
        try { seen.push(JSON.parse(data.toString())); } catch {}
      });
      try {
        const att = await wsCall(ws, 1, 'Target.attachToTarget', { targetId: pageEntry.id, flatten: true });
        const sid = att?.sessionId;
        if (typeof sid === 'string') {
          seen.length = 0;
          const det = await wsCall(ws, 2, 'Target.detachFromTarget', { sessionId: sid });
          const isEmpty = det && Object.keys(det).length === 0;
          await sleep(1500);
          const destroyed = seen.filter((m) => m.method === 'Runtime.executionContextDestroyed');
          check('9-detach-page-session-emits-destroyed',
            isEmpty && destroyed.length >= 1,
            `detach=${JSON.stringify(det)} destroyedSeen=${destroyed.length}`);
        } else { check('9-detach-page-session-emits-destroyed', false, `attach=${JSON.stringify(att)}`); }
      } catch (e) { check('9-detach-page-session-emits-destroyed', false, e.message); }
      ws.close();
    } else { check('9-detach-page-session-emits-destroyed', false, 'no page entry in /json/list'); }
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok).map((r) => r.name);
  console.log(JSON.stringify({ ok: failed.length === 0, passed, failed, total: results.length }));
  if (failed.length) process.exitCode = 1;
}

main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
