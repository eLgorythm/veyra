// Automation-compat audit, BiDi path (testing #2, §3.2).
// Puppeteer over WebDriver BiDi against `veyra bidi` (debug build).
// One server, one local fixture. Every step has an explicit timeout;
// the server is killed in `finally`. Exit 0 = all checks passed,
// exit 1 = one or more failed (summary JSON on stdout).
// Usage: node autocompat-bidi-path.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import net from 'node:net';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Audit Fixture</title></head>' +
  '<body><div id="t">AUDIT-FIXTURE</div>' +
  '<button id="btn" onclick="document.getElementById(\'out\').textContent=\'clicked\'">go</button>' +
  '<div id="out">unclicked</div></body></html>';
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[autocompat-bidi-path] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

// Minimal raw BiDi WS client (protocol-level checks).
function rawBidi(wsUrl) {
  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.onmessage = (msg) => {
    let value;
    try { value = JSON.parse(msg.data); } catch { return; }
    if (value.type === 'event') { events.push(value); return; }
    const entry = pending.get(value.id);
    if (entry) { pending.delete(value.id); entry(value); }
  };
  const open = new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error('BiDi WebSocket connect failed'));
    setTimeout(() => reject(new Error('BiDi WebSocket open timeout 10s')), 10_000);
  });
  const call = (method, params = {}) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`BiDi ${method} timed out after 10s`)), 10_000);
      pending.set(id, (reply) => { clearTimeout(timer); resolve(reply); });
      ws.send(JSON.stringify({ id, method, params }));
    });
  };
  const waitForEvent = async (pred, timeoutMs = 10_000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const hit = events.find(pred);
      if (hit) return hit;
      await sleep(50);
    }
    return null;
  };
  return { ws, open, call, events, waitForEvent };
}
const bidiOk = (reply, method) => {
  if (reply.type !== 'success') throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
  return reply.result;
};

async function portRefused(port) {
  return new Promise((resolve) => {
    const s = net.connect(port, '127.0.0.1');
    const timer = setTimeout(() => { s.destroy(); resolve(false); }, 2000);
    s.on('connect', () => { clearTimeout(timer); s.destroy(); resolve(false); });
    s.on('error', () => { clearTimeout(timer); resolve(true); });
  });
}
async function waitForExit(child, timeoutMs = 10_000) {
  if (child.exitCode !== null) return true;
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), timeoutMs);
    child.once('exit', () => { clearTimeout(timer); resolve(true); });
  });
}

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
try {
  const bidiWs = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`server did not print ws URL in 10s: ${serverErr}`)), 10_000);
    const onData = () => {
      const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/)
        || serverOut.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) { clearTimeout(timer); resolve(m[1]); }
    };
    server.stdout.on('data', onData);
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited early with code ${c}: ${serverErr}`)); });
    onData();
  });
  const bidiPort = Number(new URL(bidiWs).port);
  check('(ws-connect) BiDi WebSocket endpoint printed', !!bidiWs, bidiWs);

  // Protocol-level session: session.new + subscribe + getTree.
  const raw = rawBidi(bidiWs);
  await raw.open;
  check('(ws-connect) raw BiDi WebSocket opens', true);
  const session = bidiOk(await raw.call('session.new', { capabilities: {} }), 'session.new');
  check('(session) session.new succeeds', !!session.sessionId, JSON.stringify(session).slice(0, 120));
  bidiOk(await raw.call('session.subscribe', { events: ['browsingContext'] }), 'session.subscribe');
  check('(session) session.subscribe browsingContext succeeds', true);
  const tree0 = bidiOk(await raw.call('browsingContext.getTree', {}), 'getTree');
  check('(session) getTree shows one blank context at startup',
    (tree0.contexts ?? []).length === 1 && tree0.contexts[0].url === 'about:blank',
    JSON.stringify(tree0.contexts ?? []));

  // Puppeteer-level: connect, navigate, title, content, DOM, evaluate, screenshot.
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  check('(session) puppeteer.connect over BiDi succeeds', true);
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  let loadSeen = false;
  page.on('load', () => { loadSeen = true; });
  const t0 = Date.now();
  await page.goto(fixtureUrl, { timeout: 30_000 });
  const gotoMs = Date.now() - t0;
  check('(navigation) page.goto fixture resolves', gotoMs < 30_000, `gotoMs=${gotoMs}`);
  const title = await page.title();
  check('(title) page.title reads the fixture title', title === 'Audit Fixture', JSON.stringify(title));
  // page.content() is expected to FAIL: puppeteer evaluates a function
  // that calls `new XMLSerializer().serializeToString(doctype)` and
  // `document.documentElement.outerHTML` — XMLSerializer does not exist
  // in Veyra (0 occurrences in crates/) and outerHTML is undefined.
  // The throw surfaces as an "Uncaught" error with an empty message.
  // Record the outcome honestly and continue; do not abort the run.
  let contentOutcome = '';
  try {
    const content = await page.content();
    contentOutcome = content.includes('AUDIT-FIXTURE') ? 'ok' : `unexpected: ${content.slice(0, 120)}`;
    check('(content) page.content contains the fixture marker', content.includes('AUDIT-FIXTURE'), contentOutcome);
  } catch (e) {
    contentOutcome = `threw name=${JSON.stringify(e?.name)} message=${JSON.stringify(e?.message)}`;
    check('(content) page.content contains the fixture marker', false, contentOutcome);
  }
  // Workaround observation (not a pass for page.content): the same
  // markup is readable via evaluate + innerHTML, which IS bound.
  const inner = await page.evaluate(() => document.body.innerHTML);
  check('(content-observation) markup readable via evaluate + innerHTML', inner.includes('AUDIT-FIXTURE'), inner.slice(0, 120));
  const text = await page.evaluate(() => document.getElementById('t').textContent);
  check('(dom) evaluate reads DOM text', text === 'AUDIT-FIXTURE', JSON.stringify(text));
  await page.click('#btn');
  const out = await page.evaluate(() => document.getElementById('out').textContent);
  check('(dom) click updates the DOM', out === 'clicked', JSON.stringify(out));
  const sum = await page.evaluate(() => 1 + 1);
  check('(evaluate) script.evaluate returns values', sum === 2, JSON.stringify(sum));
  const shot = await page.screenshot({ encoding: 'binary' });
  check('(screenshot) page.screenshot returns bytes', Buffer.isBuffer(shot) && shot.length > 1000, `bytes=${shot?.length}`);

  // Protocol-level DOM + screenshot on the same context.
  const tree1 = bidiOk(await raw.call('browsingContext.getTree', {}), 'getTree');
  const ctx = (tree1.contexts ?? []).find((c) => c.url === fixtureUrl);
  check('(dom) getTree finds the navigated context', !!ctx, JSON.stringify(tree1.contexts ?? []));
  if (ctx) {
    const nodes = bidiOk(await raw.call('browsingContext.locateNodes', {
      context: ctx.context, locator: { type: 'css', value: { value: '#t' } },
    }), 'locateNodes');
    check('(dom) browsingContext.locateNodes finds #t', (nodes.nodes ?? []).length >= 1, JSON.stringify(nodes).slice(0, 200));
    const shotReply = bidiOk(await raw.call('browsingContext.captureScreenshot', { context: ctx.context }), 'captureScreenshot');
    check('(screenshot) browsingContext.captureScreenshot returns data',
      typeof shotReply.data === 'string' && shotReply.data.length > 1000,
      `data len=${shotReply.data?.length}`);
  }

  // Lifecycle: load event + history.
  await sleep(500);
  check('(lifecycle) load event fired after goto', loadSeen, 'no load event seen');
  await page.evaluate(() => { history.pushState({}, '', '/pushed'); });
  await page.goBack();
  check('(lifecycle) goBack after pushState works', true);

  // Second tab + close, then disconnect stops the server.
  const page2 = await browser.newPage();
  await page2.goto(fixtureUrl, { timeout: 30_000 });
  // Startup blank tab (1) + page (2) + page2 (3): newPage creates a
  // tab, it does NOT reuse the blank one.
  const tree2 = bidiOk(await raw.call('browsingContext.getTree', {}), 'getTree');
  check('(lifecycle) second tab appears in getTree', (tree2.contexts ?? []).length === 3, `contexts=${(tree2.contexts ?? []).length}`);
  await page2.close();
  const tree3 = bidiOk(await raw.call('browsingContext.getTree', {}), 'getTree');
  check('(lifecycle) closed tab leaves getTree', (tree3.contexts ?? []).length === 2, `contexts=${(tree3.contexts ?? []).length}`);
  raw.ws.close();
  try { await Promise.race([browser.close(), sleep(5000)]); } catch { /* socket dies with server */ }
  const exited = await waitForExit(server, 10_000);
  const refused = exited && (await portRefused(bidiPort));
  check('(disconnect) browser.close stops the server process', exited && refused, `exited=${exited} refused=${refused}`);
  if (!exited) server.kill('SIGTERM');
} catch (error) {
  console.error(`[autocompat-bidi-path] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  await waitForExit(server, 5000);
  fixture.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
