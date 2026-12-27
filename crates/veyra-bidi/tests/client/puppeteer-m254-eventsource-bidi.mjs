// Gate M254 (Puppeteer BiDi): EventSource Tier 1. Twin: playwright-m254-eventsource.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body>x</body>`;
const hits = { reconnect: 0, s204: 0, lastEventId: null };
const sseHead = (res, extra = {}) => res.writeHead(200, {
  'content-type': 'text/event-stream', 'cache-control': 'no-store', ...extra });
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    return res.end(pageHtml);
  }
  if (u.pathname === '/sse/basic') {
    sseHead(res); res.write('retry: 100\ndata: hello\n\n');
    const t = setInterval(() => res.write(': ping\n\n'), 200);
    req.on('close', () => clearInterval(t)); return;
  }
  if (u.pathname === '/sse/named') {
    sseHead(res);
    res.write('event: tick\nid: 42\ndata: x\n\nid: 43\ndata: y\n\n');
    const t = setInterval(() => res.write(': ping\n\n'), 200);
    req.on('close', () => clearInterval(t)); return;
  }
  if (u.pathname === '/sse/multi') {
    sseHead(res);
    res.write(': comment line\nretry: 100\ndata: line1\ndata: line2\n\n');
    const t = setInterval(() => res.write(': ping\n\n'), 200);
    req.on('close', () => clearInterval(t)); return;
  }
  if (u.pathname === '/sse/reconnect') {
    hits.reconnect++;
    sseHead(res);
    if (hits.reconnect === 1) {
      res.write('retry: 100\nid: 5\ndata: first\n\n');
      setTimeout(() => res.end(), 50);
    } else {
      hits.lastEventId = req.headers['last-event-id'] ?? null;
      res.write(`data: second:${hits.lastEventId}\n\n`);
      const t = setInterval(() => res.write(': ping\n\n'), 200);
      req.on('close', () => clearInterval(t));
    }
    return;
  }
  if (u.pathname === '/sse/204') { hits.s204++; res.writeHead(204); return res.end(); }
  if (u.pathname === '/sse/ticks') {
    sseHead(res); let n = 0;
    res.write('data: tick0\n\n');
    const t = setInterval(() => res.write(`data: tick${++n}\n\n`), 60);
    req.on('close', () => clearInterval(t)); return;
  }
  res.writeHead(404); res.end();
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const srv2 = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/sse/cors-ok') {
    sseHead(res, { 'access-control-allow-origin': '*' });
    res.write('data: cross\n\n');
    const t = setInterval(() => res.write(': ping\n\n'), 200);
    req.on('close', () => clearInterval(t)); return;
  }
  if (u.pathname === '/sse/cors-cred') {
    sseHead(res, {
      'access-control-allow-origin': req.headers.origin ?? '',
      'access-control-allow-credentials': 'true',
    });
    res.write('data: cred\n\n');
    const t = setInterval(() => res.write(': ping\n\n'), 200);
    req.on('close', () => clearInterval(t)); return;
  }
  if (u.pathname === '/sse/cors-denied') {
    sseHead(res); res.write('data: nope\n\n');
    const t = setInterval(() => res.write(': ping\n\n'), 200);
    req.on('close', () => clearInterval(t)); return;
  }
  res.writeHead(404); res.end();
});
await new Promise(r => srv2.listen(0, '127.0.0.1', r));
const cross = `http://127.0.0.1:${srv2.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m254] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await ev(() => {
    window.__wait = (pred, ms = 8000) => new Promise((resolve, reject) => {
      const t0 = Date.now();
      const tick = () => {
        let v; try { v = pred(); } catch { v = false; }
        if (v) return resolve(v);
        if (Date.now() - t0 > ms) return reject(new Error('wait timeout'));
        setTimeout(tick, 20);
      };
      tick();
    });
  });

  await runCheck('1 open + message + constants + url', async () => ev(async (origin) => {
    const o = { events: [] };
    o.consts = [EventSource.CONNECTING, EventSource.OPEN, EventSource.CLOSED].join(',');
    const es = new EventSource('/sse/basic');
    o.initial = es.readyState;
    o.url = es.url;
    o.withCred = es.withCredentials;
    o.instanceConsts = [es.CONNECTING, es.OPEN, es.CLOSED].join(',');
    es.onopen = () => o.events.push('open:' + es.readyState);
    es.onmessage = (e) => o.events.push('msg:' + e.data);
    await window.__wait(() => o.events.length >= 2);
    o.ready = es.readyState;
    es.close();
    o.afterClose = es.readyState;
    const ok = o.consts === '0,1,2' && o.instanceConsts === '0,1,2'
      && o.initial === 0 && o.url === origin + '/sse/basic'
      && o.withCred === false && o.events[0] === 'open:1'
      && o.events[1] === 'msg:hello' && o.ready === 1 && o.afterClose === 2;
    return { ok, o };
  }, origin));

  await runCheck('2 named event + lastEventId + MessageEvent', async () => ev(async (origin) => {
    const o = {};
    const es = new EventSource('/sse/named');
    const got = [];
    es.addEventListener('tick', (e) => got.push(['tick', e.data, e.lastEventId,
      e instanceof MessageEvent, e.origin, e.target === es, e.currentTarget === es]));
    es.onmessage = (e) => got.push(['message', e.data, e.lastEventId]);
    await window.__wait(() => got.length >= 2);
    es.close();
    o.got = got;
    const ok = got[0][0] === 'tick' && got[0][1] === 'x' && got[0][2] === '42'
      && got[0][3] === true && got[0][4] === origin && got[0][5] === true
      && got[0][6] === true
      && got[1][0] === 'message' && got[1][1] === 'y' && got[1][2] === '43';
    return { ok, o };
  }, origin));

  await runCheck('3 comment + retry + multiline data', async () => ev(async () => {
    const o = {};
    const es = new EventSource('/sse/multi');
    const got = [];
    es.onmessage = (e) => got.push(e.data);
    await window.__wait(() => got.length >= 1);
    await new Promise(r => setTimeout(r, 300));
    es.close();
    o.got = got;
    const ok = got.length === 1 && got[0] === 'line1\nline2';
    return { ok, o };
  }));

  await runCheck('4 reconnect on idle page + Last-Event-ID', async () => {
    const r = await ev(async () => {
      const o = { events: [] };
      const es = new EventSource('/sse/reconnect');
      es.onopen = () => o.events.push('open');
      es.onerror = () => o.events.push('error:' + es.readyState);
      es.onmessage = (e) => o.events.push('msg:' + e.data);
      // Page does nothing but wait: reconnect must happen
      // without any page activity (plan stop clause).
      await window.__wait(() => o.events.includes('msg:second:5'), 10000);
      o.ready = es.readyState;
      es.close();
      const ok = o.events[0] === 'open' && o.events[1] === 'msg:first'
        && o.events.some(e => e === 'error:0')
        && o.events.filter(e => e === 'open').length === 2
        && o.ready === 1;
      return { ok, o };
    });
    r.ok = r.ok && hits.reconnect === 2 && hits.lastEventId === '5';
    r.hits = hits;
    return r;
  });

  await runCheck('5 204 permanent stop', async () => {
    const r = await ev(async () => {
      const o = { events: [] };
      const es = new EventSource('/sse/204');
      es.onopen = () => o.events.push('open');
      es.onerror = () => o.events.push('error:' + es.readyState);
      await window.__wait(() => o.events.length >= 1);
      await new Promise(r => setTimeout(r, 700));
      o.ready = es.readyState;
      const ok = o.events.length === 1 && o.events[0] === 'error:2' && o.ready === 2;
      return { ok, o };
    });
    r.ok = r.ok && hits.s204 === 1;
    r.s204hits = hits.s204;
    return r;
  });

  await runCheck('6 close() stops events', async () => ev(async () => {
    const o = { got: [] };
    const es = new EventSource('/sse/ticks');
    es.onmessage = (e) => o.got.push(e.data);
    await window.__wait(() => o.got.length >= 2);
    es.close();
    const atClose = o.got.length;
    await new Promise(r => setTimeout(r, 450));
    o.atClose = atClose; o.after = o.got.length; o.ready = es.readyState;
    const ok = o.after === atClose && o.ready === 2;
    return { ok, o };
  }));

  await runCheck('7 cross-origin CORS + withCredentials', async () => ev(async (cross) => {
    const o = {};
    const collect = (url, init) => new Promise((resolve) => {
      const es = new EventSource(url, init);
      const done = (v) => { es.close(); resolve(v); };
      es.onmessage = (e) => done('msg:' + e.data);
      es.onerror = () => done('error:' + es.readyState);
      setTimeout(() => done('timeout:' + es.readyState), 6000);
    });
    o.okStar = await collect(cross + '/sse/cors-ok');
    o.denied = await collect(cross + '/sse/cors-denied');
    o.cred = await collect(cross + '/sse/cors-cred', { withCredentials: true });
    o.credStar = await collect(cross + '/sse/cors-ok', { withCredentials: true });
    const ok = o.okStar === 'msg:cross' && o.denied === 'error:2'
      && o.cred === 'msg:cred' && o.credStar === 'error:2';
    return { ok, o };
  }, cross));

  await runCheck('8 tab isolation + old surface', async () => {
    const page2 = await browser.newPage(); page2.setDefaultTimeout(30000);
    await page2.goto(origin + '/'); await sleep(200);
    const start = async (p) => p.evaluate(async () => {
      window.__got = [];
      window.__es = new EventSource('/sse/ticks');
      window.__es.onmessage = (e) => window.__got.push(e.data);
      await new Promise(r => setTimeout(r, 400));
      return window.__got.length;
    });
    const a1 = await start(page);
    const b1 = await start(page2);
    await page.evaluate(() => window.__es.close());
    await sleep(500);
    const b2 = await page2.evaluate(() => window.__got.length);
    const old = await page.evaluate(() => [typeof ReadableStream, document.title,
      typeof WebSocket].join(','));
    await page2.evaluate(() => window.__es.close());
    await page2.close();
    const ok = a1 >= 2 && b1 >= 2 && b2 > b1 && old === 'function,Gate,function';
    return { ok, a1, b1, b2, old };
  });

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close(); srv2.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m254] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
