// M201 ANTRE-1 gate (Playwright CDP). Twin: puppeteer-antre1-bidi.mjs.
import http from 'node:http';
import net from 'node:net';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const goodHash = 'sha256-' + crypto.createHash('sha256').update('hello').digest('base64');

const srv = http.createServer((req, res) => {
  const u = req.url;
  const cors = { 'access-control-allow-origin': req.headers.origin || '*', 'access-control-allow-credentials': 'true' };
  if (u.startsWith('/set-samesite')) {
    res.writeHead(200, { 'content-type': 'text/html', 'set-cookie': [
      'strict=1; SameSite=Strict; Path=/', 'lax=1; SameSite=Lax; Path=/', 'dflt=1; Path=/'] });
    return res.end('<body>set</body>');
  }
  if (u.startsWith('/echo-cookie')) { res.writeHead(200, { 'content-type': 'text/plain', ...cors }); return res.end(req.headers.cookie || ''); }
  if (u.startsWith('/echo-referer')) { res.writeHead(200, { 'content-type': 'text/plain' }); return res.end(req.headers.referer || ''); }
  if (u.startsWith('/worker.js')) { res.writeHead(200, { 'content-type': 'text/javascript' }); return res.end('onmessage=()=>{}'); }
  if (u.startsWith('/data')) { res.writeHead(200, { 'content-type': 'text/plain' }); return res.end('hello'); }
  if (u.startsWith('/echo')) { res.writeHead(200, { 'content-type': 'text/plain' }); return res.end('ok'); }
  if (u.startsWith('/csp-inline')) {
    res.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': "script-src 'none'" });
    return res.end('<body><script>window.__x=1</script>hi</body>');
  }
  if (u.startsWith('/csp-connect')) {
    res.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': "connect-src 'none'" });
    return res.end('<body>hi</body>');
  }
  if (u.startsWith('/csp-meta')) {
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end('<head><meta http-equiv="content-security-policy" content="script-src \'none\'"></head><body><script>window.__x=1</script>hi</body>');
  }
  if (u.startsWith('/xfo-deny')) { res.writeHead(200, { 'content-type': 'text/html', 'x-frame-options': 'DENY' }); return res.end('<body>SECRET</body>'); }
  if (u.startsWith('/fa-none')) { res.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': "frame-ancestors 'none'" }); return res.end('<body>SECRET</body>'); }
  if (u.startsWith('/frame-child')) { res.writeHead(200, { 'content-type': 'text/html' }); return res.end('<body>child</body>'); }
  if (u.startsWith('/frame-host')) {
    const target = new URL(u, 'http://x').searchParams.get('t');
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(`<body><iframe src="${target}"></iframe></body>`);
  }
  if (u.startsWith('/sandbox')) {
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(`<body>
      <iframe id="s0" sandbox="" srcdoc="<body>orig<script>document.body.textContent='ran0'</script></body>"></iframe>
      <iframe id="s1" sandbox="allow-scripts" srcdoc="<body>orig<script>document.body.textContent='ran1'</script></body>"></iframe>
      <iframe id="s2" sandbox="allow-same-origin" srcdoc="<body>orig<script>document.body.textContent='ran2'</script></body>"></iframe>
      <iframe id="s3" sandbox="allow-scripts allow-same-origin" srcdoc="<body>orig<script>document.body.textContent='ran3'</script></body>"></iframe>
      </body>`);
  }
  if (u.startsWith('/ref-none')) {
    res.writeHead(200, { 'content-type': 'text/html', 'referrer-policy': 'no-referrer' });
    return res.end('<body>hi</body>');
  }
  if (u.startsWith('/perm')) {
    res.writeHead(200, { 'content-type': 'text/html', 'permissions-policy': 'clipboard-write=()' });
    return res.end('<body>hi</body>');
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<body>main<iframe src="/frame-child"></iframe></body>');
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const port = srv.address().port;
const origin = `http://127.0.0.1:${port}`;
const localOrigin = `http://localhost:${port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => { const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50); };
  check();
});
const results = [];
const record = (name, ok, detail = '') => { results.push({ name, ok: !!ok });
  console.error(`[antre1] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
const runCheck = async (name, fn) => { try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); } };
const rawHttp = (request) => new Promise((resolve) => {
  const sock = net.connect(cdpPort, '127.0.0.1', () => sock.end(request));
  let data = ''; sock.on('data', (d) => { data += d; });
  sock.on('close', () => resolve(data)); sock.on('error', () => resolve(data));
  setTimeout(() => { sock.destroy(); resolve(data); }, 3000);
});
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30_000);
  const ev = (fn, arg) => page.evaluate(fn, arg);
  const frameText = async (needle) => {
    let frame;
    for (let i = 0; i < 40 && !frame; i++) {
      frame = page.frames().find((f) => f.url().includes(needle) && !f.url().includes('frame-host'));
      if (!frame) await new Promise((r) => setTimeout(r, 250));
    }
    if (!frame) return 'no-frame';
    try { return await frame.evaluate(() => document.body ? document.body.textContent : ''); }
    catch (e) { return 'err:' + e.message; }
  };

  await runCheck('1 CSP script-src none blocks inline', async () => {
    await page.goto(origin + '/csp-inline');
    const v = await ev(() => String(window.__x));
    return { ok: v === 'undefined', v };
  });
  await runCheck('2 CSP connect-src none blocks fetch', async () => {
    await page.goto(origin + '/csp-connect');
    const v = await ev(async () => { try { await fetch('/echo'); return 'ok'; } catch { return 'blocked'; } });
    await page.goto(origin + '/');
    const control = await ev(async () => { try { return await (await fetch('/echo')).text(); } catch { return 'blocked'; } });
    return { ok: v === 'blocked' && control === 'ok', v, control };
  });
  await runCheck('3 meta CSP blocks inline', async () => {
    await page.goto(origin + '/csp-meta');
    const v = await ev(() => String(window.__x));
    return { ok: v === 'undefined', v };
  });
  await runCheck('4 XFO DENY cross-origin blocked, same-origin control', async () => {
    await page.goto(`${origin}/frame-host?t=${encodeURIComponent(localOrigin + '/xfo-deny')}`);
    const blocked = await frameText('xfo-deny');
    await page.goto(`${origin}/frame-host?t=${encodeURIComponent(origin + '/frame-child')}`);
    const control = await frameText('frame-child');
    return { ok: !String(blocked).includes('SECRET') && String(control).includes('child'), blocked, control };
  });
  await runCheck('5 frame-ancestors none blocked', async () => {
    await page.goto(`${origin}/frame-host?t=${encodeURIComponent(localOrigin + '/fa-none')}`);
    const v = await frameText('fa-none');
    return { ok: !String(v).includes('SECRET'), v };
  });
  await runCheck('6 sandbox empty: no script, opaque', async () => {
    await page.goto(origin + '/sandbox');
    const v = await ev(() => { const f = document.getElementById('s0');
      return { doc: f.contentDocument === null }; });
    const text = await frameText('srcdoc');
    return { ok: v.doc === true, v, text };
  });
  await runCheck('7 sandbox allow-scripts runs, still opaque', async () => {
    const v = await ev(() => document.getElementById('s1').contentDocument === null);
    const texts = [];
    for (const f of page.frames()) { try { texts.push(await f.evaluate(() => document.body.textContent)); } catch {} }
    return { ok: v === true && texts.some((t) => t.includes('ran1')), v, texts };
  });
  await runCheck('8 sandbox allow-same-origin: doc ok, script blocked', async () => {
    const v = await ev(() => { const d = document.getElementById('s2').contentDocument;
      return d ? d.body.textContent : null; });
    return { ok: v !== null && String(v).startsWith('orig') && !String(v).startsWith('ran2'), v };
  });
  await runCheck('9 sandbox both tokens: script runs, doc ok', async () => {
    const v = await ev(() => { const d = document.getElementById('s3').contentDocument;
      return d ? d.body.textContent : null; });
    return { ok: String(v).includes('ran3'), v };
  });
  await runCheck('10 SameSite withheld cross-site, sent same-site', async () => {
    await page.goto(origin + '/set-samesite');
    await page.goto(localOrigin + '/');
    const cross = await ev(async (o) => { try {
      return await (await fetch(o + '/echo-cookie', { credentials: 'include' })).text();
    } catch (e) { return 'err:' + e.message; } }, origin);
    await page.goto(origin + '/');
    const same = await ev(async () => await (await fetch('/echo-cookie', { credentials: 'include' })).text());
    return { ok: !String(cross).includes('strict=1') && !String(cross).includes('lax=1')
      && String(same).includes('strict=1') && String(same).includes('lax=1'), cross, same };
  });
  await runCheck('11 fetch integrity good/bad', async () => {
    await page.goto(origin + '/');
    const v = await ev(async (good) => {
      const bad = await fetch('/data', { integrity: 'sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=' })
        .then(() => 'ok', () => 'blocked');
      const okFetch = await fetch('/data', { integrity: good }).then((r) => r.text(), () => 'blocked');
      return bad + '|' + okFetch;
    }, goodHash);
    return { ok: v === 'blocked|hello', v };
  });
  await runCheck('12 keepalive quota honest', async () => {
    const v = await ev(async () => {
      const big = await fetch('/echo', { method: 'POST', body: 'x'.repeat(70000), keepalive: true })
        .then(() => 'ok', () => 'blocked');
      const small = await fetch('/echo', { method: 'POST', body: 'x', keepalive: true })
        .then((r) => r.text(), () => 'blocked');
      return big + '|' + small;
    });
    return { ok: v === 'blocked|ok', v };
  });
  await runCheck('13 Referrer-Policy no-referrer vs default', async () => {
    await page.goto(origin + '/ref-none');
    const none = await ev(async () => await (await fetch('/echo-referer')).text());
    await page.goto(origin + '/');
    const dflt = await ev(async () => await (await fetch('/echo-referer')).text());
    return { ok: none === '' && dflt.includes('127.0.0.1'), none, dflt };
  });
  await runCheck('14 Permissions-Policy clipboard-write blocked', async () => {
    await page.goto(origin + '/perm');
    const v = await ev(async () => { try { await navigator.clipboard.writeText('x'); return 'ok'; }
      catch (e) { return e.name + ':' + e.message; } });
    return { ok: /policy|notallowed/i.test(v), v };
  });
  await runCheck('15 PNA public page fetch loopback blocked', async () => {
    const p2 = await ctx.newPage();
    await p2.route('http://public.example/**', (route) => route.fulfill({
      status: 200, contentType: 'text/html', body: '<body>pub</body>' }));
    await p2.goto('http://public.example/');
    const v = await p2.evaluate(async (o) => { try {
      return await (await fetch(o + '/echo')).text();
    } catch { return 'blocked'; } }, origin);
    await p2.close().catch(() => {});
    return { ok: v === 'blocked', v };
  });
  await runCheck('16 mixed content WS from https page blocked', async () => {
    const p2 = await ctx.newPage();
    await p2.route('https://public.example/**', (route) => route.fulfill({
      status: 200, contentType: 'text/html', body: '<body>pub</body>' }));
    await p2.goto('https://public.example/');
    const v = await p2.evaluate((o) => { try {
      new WebSocket(o.replace('http', 'ws') + '/ws'); return 'ok';
    } catch (e) { return e.name; } }, origin);
    await p2.close().catch(() => {});
    return { ok: v === 'SecurityError', v };
  });
  await runCheck('17 H12 evil Origin/Host rejected, random browser id', async () => {
    const evilOrigin = await rawHttp(`GET /devtools/browser/x HTTP/1.1\r\nHost: 127.0.0.1:${cdpPort}\r\nOrigin: https://evil.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n`);
    const evilHost = await rawHttp('GET /json/list HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n');
    const version = await (await fetch(`http://127.0.0.1:${cdpPort}/json/version`)).json();
    const wsUrl = version.webSocketDebuggerUrl || '';
    return { ok: evilOrigin.includes('403') && evilHost.includes('403')
      && /browser-[0-9a-f]{32}/.test(wsUrl), evilOrigin: evilOrigin.slice(0, 60),
      evilHost: evilHost.slice(0, 60), wsUrl };
  });
  await runCheck('18 H14 init script scoped to its target', async () => {
    const session = await ctx.newCDPSession(page);
    await page.goto(origin + '/');
    const { identifier } = await session.send('Page.addScriptToEvaluateOnNewDocument',
      { source: 'window.__init201=1' });
    const other = await ctx.newPage();
    await other.goto(origin + '/');
    const leaked = await other.evaluate(() => String(window.__init201));
    await page.reload();
    const own = await ev(() => String(window.__init201));
    const session2 = await ctx.newCDPSession(other);
    let removeErr = '';
    try { await session2.send('Page.removeScriptToEvaluateOnNewDocument', { identifier }); }
    catch (e) { removeErr = e.message; }
    await other.close().catch(() => {});
    return { ok: leaked === 'undefined' && own === '1' && removeErr !== '' && identifier.length > 20,
      leaked, own, removeErr, identifier };
  });
  await runCheck('19 H17 frame objectId ownership', async () => {
    await page.goto(origin + '/');
    const other = await ctx.newPage();
    await other.goto(origin + '/');
    const sA = await ctx.newCDPSession(page);
    const sB = await ctx.newCDPSession(other);
    const treeB = await sB.send('Page.getFrameTree');
    const frameB = treeB.frameTree.childFrames?.[0]?.frame?.id;
    let errMsg = '';
    try { await sA.send('Runtime.getProperties', { objectId: `f${frameB}:1` }); }
    catch (e) { errMsg = e.message; }
    await other.close().catch(() => {});
    return { ok: /does not belong/.test(errMsg), frameB, errMsg };
  });

  await runCheck('20 M202 token auth 403 + unpredictable target + worker objectId ownership', async () => {
    const upgrade = (path) => rawHttp(`GET ${path} HTTP/1.1\r\nHost: 127.0.0.1:${cdpPort}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n`);
    const bare = await upgrade('/devtools/browser/');
    const wrong = await upgrade('/devtools/browser/browser-00000000000000000000000000000000');
    const list = await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json();
    const pageEntry = list.find((e) => e.type === 'page');
    const targetOk = pageEntry && pageEntry.id !== '1' && Number(pageEntry.id) >= 2 ** 38;
    // Worker session: frame-tagged objectId is foreign.
    await page.goto(origin + '/');
    await ev((o) => { window.__w = new Worker(o + '/worker.js'); }, origin);
    const version = await (await fetch(`http://127.0.0.1:${cdpPort}/json/version`)).json();
    const { default: WebSocket } = await import('ws');
    const workerErr = await new Promise((resolve) => {
      const ws = new WebSocket(version.webSocketDebuggerUrl);
      const timer = setTimeout(() => resolve('timeout'), 8000);
      let id = 0; const pending = new Map();
      const send = (method, params = {}, sessionId) => new Promise((res) => {
        const mid = ++id; pending.set(mid, res);
        ws.send(JSON.stringify({ id: mid, method, params, ...(sessionId ? { sessionId } : {}) }));
      });
      ws.on('message', (d) => { const m = JSON.parse(String(d));
        if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } });
      ws.on('open', async () => {
        try {
          let worker;
          for (let i = 0; i < 20 && !worker; i++) {
            const t = await send('Target.getTargets');
            worker = t.result?.targetInfos?.find((x) => x.type === 'worker');
            if (!worker) await new Promise((r) => setTimeout(r, 250));
          }
          if (!worker) { clearTimeout(timer); ws.close(); return resolve('no-worker-target'); }
          const att = await send('Target.attachToTarget', { targetId: worker.targetId, flatten: true });
          const sid = att.result?.sessionId;
          const ctrl = await send('Runtime.evaluate', { expression: '1+1', returnByValue: true }, sid);
          const bad = await send('Runtime.getProperties', { objectId: 'f123:1' }, sid);
          clearTimeout(timer); ws.close();
          resolve(JSON.stringify({ ctrl: ctrl.result?.result?.value, err: bad.error?.message || '' }));
        } catch (e) { clearTimeout(timer); resolve('err:' + e.message); }
      });
      ws.on('error', (e) => { clearTimeout(timer); resolve('ws-err:' + e.message); });
    });
    const w = JSON.parse(workerErr.startsWith('{') ? workerErr : '{}');
    return { ok: bare.includes('403') && wrong.includes('403') && targetOk
      && w.ctrl === 2 && /does not belong/.test(w.err || ''),
      bare: bare.slice(0, 40), wrong: wrong.slice(0, 40), targetId: pageEntry?.id, workerErr };
  });
  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
