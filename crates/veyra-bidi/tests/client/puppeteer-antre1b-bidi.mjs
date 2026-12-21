// M202 sisa ANTRE-1 gate (Puppeteer BiDi). Twin: playwright-antre1b.mjs.
import http from 'node:http';
import net from 'node:net';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sriGood = 'sha256-' + crypto.createHash('sha256').update('window.__sri=1').digest('base64');
const hits = {};
const hit = (k) => { hits[k] = (hits[k] || 0) + 1; };

const srv = http.createServer((req, res) => {
  const u = req.url;
  const cors = { 'access-control-allow-origin': req.headers.origin || '*', 'access-control-allow-credentials': 'true' };
  if (u.startsWith('/eval-test.js')) { res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`try{window.__eval=eval('1+1')}catch(e){window.__eval=e.name}
      try{window.__fn=new Function('return 3')()}catch(e){window.__fn=e.name}
      try{setTimeout('window.__timer=1',10)}catch(e){window.__timer=e.name}`); }
  if (u === '/csp-eval') { res.writeHead(200, { 'content-type': 'text/html',
    'content-security-policy': "script-src 'self'" });
    return res.end('<body><script src="/eval-test.js"></script>hi</body>'); }
  if (u.startsWith('/csp-eval-ok')) { res.writeHead(200, { 'content-type': 'text/html',
    'content-security-policy': "script-src 'self' 'unsafe-eval'" });
    return res.end('<body><script src="/eval-test.js"></script>hi</body>'); }
  if (u === '/csp-style') { res.writeHead(200, { 'content-type': 'text/html',
    'content-security-policy': "style-src 'self'" });
    return res.end('<head><style>#p{display:none}</style></head><body><p id="p" style="display:none">x</p></body>'); }
  if (u.startsWith('/csp-style-nonce')) { res.writeHead(200, { 'content-type': 'text/html',
    'content-security-policy': "style-src 'nonce-abc'" });
    return res.end('<head><style nonce="abc">#p{display:none}</style></head><body><p id="p">x</p></body>'); }
  if (u.startsWith('/form-target')) { hit('form'); res.writeHead(200, { 'content-type': 'text/html' }); return res.end('<body>landed</body>'); }
  if (u.startsWith('/csp-form')) { res.writeHead(200, { 'content-type': 'text/html',
    'content-security-policy': "form-action 'none'" });
    return res.end('<body><form id="f" action="/form-target"><input name="a" value="1"></form></body>'); }
  if (u.startsWith('/sri.js')) { res.writeHead(200, { 'content-type': 'text/javascript' }); return res.end('window.__sri=1'); }
  if (u.startsWith('/sri-bad')) { res.writeHead(200, { 'content-type': 'text/html' });
    return res.end('<body><script src="/sri.js" integrity="sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="></script></body>'); }
  if (u.startsWith('/sri-good')) { res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(`<body><script src="/sri.js" integrity="${sriGood}"></script></body>`); }
  if (u.startsWith('/preload.js')) { hit('preload'); res.writeHead(200, { 'content-type': 'text/javascript' }); return res.end('window.__pre=1'); }
  if (u.startsWith('/meta-preload')) { res.writeHead(200, { 'content-type': 'text/html' });
    return res.end('<head><meta http-equiv="content-security-policy" content="script-src \'none\'"><link rel="preload" as="script" href="/preload.js"></head><body>x</body>'); }
  if (u.startsWith('/report')) { hit('report'); let b=''; req.on('data',d=>b+=d); req.on('end',()=>{ hits.reportBody=b; res.writeHead(204); res.end(); }); return; }
  if (u.startsWith('/csp-report')) { res.writeHead(200, { 'content-type': 'text/html',
    'content-security-policy': "script-src 'self'; report-uri /report" });
    return res.end('<body><script src="/eval-test.js"></script>hi</body>'); }
  if (u.startsWith('/ref-target')) { res.writeHead(200, { 'content-type': 'text/html' }); return res.end('<body>ref</body>'); }
  if (u.startsWith('/ref-host')) { res.writeHead(200, { 'content-type': 'text/html' });
    return res.end('<body><a id="a" href="/ref-target" referrerpolicy="no-referrer">go</a></body>'); }
  if (u.startsWith('/perm-child')) { res.writeHead(200, { 'content-type': 'text/html' }); return res.end('<body>child</body>'); }
  if (u.startsWith('/perm-host')) { const allow = new URL(u, 'http://x').searchParams.get('allow') || '';
    res.writeHead(200, { 'content-type': 'text/html', 'permissions-policy': 'clipboard-write=(self)' });
    return res.end(`<body><iframe src="/perm-child" ${allow}></iframe></body>`); }
  if (u.startsWith('/sandbox-form')) { const tok = new URL(u, 'http://x').searchParams.get('tok') || '';
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(`<body><iframe sandbox="${tok}" srcdoc="<body><form action='${origin}/form-target'><input name='a' value='1'></form><script>document.querySelector('form').submit()</script></body>"></iframe></body>`); }
  if (u.startsWith('/pna-echo')) {
    if (req.method === 'OPTIONS') { hit('pna-preflight');
      res.writeHead(204, { ...cors, 'access-control-allow-methods': 'GET',
        'access-control-allow-private-network': 'true' }); return res.end(); }
    hit('pna-main'); res.writeHead(200, { 'content-type': 'text/plain', ...cors }); return res.end('pna-ok'); }
  if (u.startsWith('/echo')) { if (req.method !== 'OPTIONS') hit('echo'); res.writeHead(200, { 'content-type': 'text/plain', ...cors }); return res.end('ok'); }
  if (u.startsWith('/keepalive')) { hit('keepalive'); let b=''; req.on('data',d=>b+=d); req.on('end',()=>{res.writeHead(200,{'content-type':'text/plain'});res.end('ok');}); return; }
  if (u.startsWith('/ka-host')) { res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(`<body><script>addEventListener('pagehide',()=>{fetch('/keepalive',{method:'POST',body:'bye',keepalive:true})})</script>ka</body>`); }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<body>main</body>');
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const port = srv.address().port;
const origin = `http://127.0.0.1:${port}`;
const localOrigin = `http://localhost:${port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws: ${err}`)), 10_000);
  const check = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:(\d+)\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50); };
  check();
});
const cdpPort = Number(bidiWs.match(/:(\d+)\//)[1]);
const results = [];
const record = (name, ok, detail = '') => { results.push({ name, ok: !!ok });
  console.error(`[antre1b] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
const runCheck = async (name, fn) => { try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); } };
const rawHttp = (request) => new Promise((resolve) => {
  const sock = net.connect(cdpPort, '127.0.0.1', () => sock.end(request));
  let data = ''; sock.on('data', (d) => { data += d; });
  sock.on('close', () => resolve(data)); sock.on('error', () => resolve(data));
  setTimeout(() => { sock.destroy(); resolve(data); }, 3000);
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const ctx = browser;
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 CSP eval/Function/string-timer blocked, automation evaluate works', async () => {
    await page.goto(origin + '/csp-eval');
    await sleep(300);
    const v = await ev(() => [String(window.__eval), String(window.__fn), String(window.__timer)].join('|'));
    return { ok: v === 'EvalError|EvalError|EvalError', v };
  });
  await runCheck('2 unsafe-eval allows eval/Function/timer', async () => {
    await page.goto(origin + '/csp-eval-ok');
    await sleep(300);
    const v = await ev(() => [String(window.__eval), String(window.__fn), String(window.__timer)].join('|'));
    return { ok: v === '2|3|1', v };
  });
  await runCheck('3 style-src blocks style element + attr, nonce allows', async () => {
    await page.goto(origin + '/csp-style');
    const blocked = await ev(() => document.getElementById('p').getBoundingClientRect().height);
    await page.goto(origin + '/csp-style-nonce');
    const nonce = await ev(() => document.getElementById('p').getBoundingClientRect().height);
    return { ok: blocked > 0 && nonce === 0, blocked, nonce };
  });
  await runCheck('4 form-action none blocks submit', async () => {
    const before = hits.form || 0;
    await page.goto(origin + '/csp-form');
    await ev(() => document.getElementById('f').submit());
    await sleep(400);
    return { ok: (hits.form || 0) === before && page.url().includes('/csp-form'), url: page.url(), hits };
  });
  await runCheck('5 SRI script mismatch blocked, match runs', async () => {
    await page.goto(origin + '/sri-bad');
    const bad = await ev(() => String(window.__sri));
    await page.goto(origin + '/sri-good');
    const good = await ev(() => String(window.__sri));
    return { ok: bad === 'undefined' && good === '1', bad, good };
  });
  await runCheck('6 meta CSP governs preload', async () => {
    const before = hits.preload || 0;
    await page.goto(origin + '/meta-preload');
    await sleep(300);
    return { ok: (hits.preload || 0) === before, before, after: hits.preload };
  });
  await runCheck('7 CSP report-uri receives violation', async () => {
    const before = hits.report || 0;
    await page.goto(origin + '/csp-report');
    await sleep(500);
    return { ok: (hits.report || 0) > before, before, after: hits.report, body: String(hits.reportBody || '').slice(0, 120) };
  });
  await runCheck('8 document.referrer + referrerpolicy=no-referrer', async () => {
    await page.goto(origin + '/ref-host');
    await Promise.all([page.waitForNavigation().catch(() => {}), page.click('#a')]);
    await sleep(200);
    const v = await ev(() => document.referrer);
    return { ok: v === '' && page.url().includes('/ref-target'), v, url: page.url() };
  });
  await runCheck('9 sandbox allow-forms submits end-to-end, without token blocked', async () => {
    const before = hits.form || 0;
    await page.goto(origin + '/sandbox-form?tok=' + encodeURIComponent('allow-scripts'));
    await sleep(500);
    const blockedHits = (hits.form || 0) - before;
    await page.goto(origin + '/sandbox-form?tok=' + encodeURIComponent('allow-scripts allow-forms'));
    await sleep(500);
    const allowedHits = (hits.form || 0) - before - blockedHits;
    return { ok: blockedHits === 0 && allowedHits >= 1, blockedHits, allowedHits };
  });
  await runCheck('10 PNA preflight opt-in allows public->loopback', async () => {
    const p2 = await ctx.newPage();
    await p2.setRequestInterception(true);
    p2.on('request', (req) => { if (req.url().startsWith('http://public.example/'))
      req.respond({ status: 200, contentType: 'text/html', body: '<body>pub</body>' }).catch(() => {});
      else req.continue().catch(() => {}); });
    await p2.goto('http://public.example/');
    const v = await p2.evaluate(async (o) => { try {
      return await (await fetch(o + '/pna-echo')).text();
    } catch (e) { return 'blocked:' + e.message; } }, origin);
    await p2.close().catch(() => {});
    return { ok: v === 'pna-ok' && (hits['pna-preflight'] || 0) >= 1, v, hits };
  });
  await runCheck('11 DNS rebinding hostname localhost from public page blocked', async () => {
    const p2 = await ctx.newPage();
    await p2.setRequestInterception(true);
    p2.on('request', (req) => { if (req.url().startsWith('http://public.example/'))
      req.respond({ status: 200, contentType: 'text/html', body: '<body>pub</body>' }).catch(() => {});
      else req.continue().catch(() => {}); });
    await p2.goto('http://public.example/');
    const before = hits.echo || 0;
    const v = await p2.evaluate(async (o) => { try {
      return await (await fetch(o + '/echo')).text();
    } catch { return 'blocked'; } }, localOrigin);
    await p2.close().catch(() => {});
    return { ok: v === 'blocked' && (hits.echo || 0) === before, v };
  });
  await runCheck('12 keepalive pagehide POST delivered', async () => {
    const before = hits.keepalive || 0;
    await page.goto(origin + '/ka-host');
    await page.goto(origin + '/');
    await sleep(400);
    return { ok: (hits.keepalive || 0) > before, before, after: hits.keepalive };
  });
  await runCheck('13 token auth: bare/wrong BiDi upgrade 403, token URL shape', async () => {
    const upgrade = (path) => rawHttp(`GET ${path} HTTP/1.1
Host: 127.0.0.1:${cdpPort}
Upgrade: websocket
Connection: Upgrade
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==
Sec-WebSocket-Version: 13

`);
    const bare = await upgrade('/');
    const wrong = await upgrade('/session/00000000000000000000000000000000');
    return { ok: bare.includes('403') && wrong.includes('403')
      && /\/session\/[0-9a-f]{32}$/.test(bidiWs),
      bare: bare.slice(0, 40), wrong: wrong.slice(0, 40), bidiWs };
  });
  await runCheck('14 history traversal restores CSP policy', async () => {
    await page.goto(origin + '/csp-eval');
    await page.goto(origin + '/');
    await page.goBack();
    await sleep(300);
    const v = await ev(() => String(window.__eval));
    return { ok: v === 'EvalError', v, url: page.url() };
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
