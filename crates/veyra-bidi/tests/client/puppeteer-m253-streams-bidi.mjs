// Gate M253 (Puppeteer BiDi): streams Tier 1. Twin: playwright-m253-streams.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body>x</body>`;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m253] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 constructors + reader + locked + brand', async () => ev(async () => {
    const o = {};
    o.types = [ReadableStream, WritableStream, TransformStream, TextEncoderStream,
      TextDecoderStream, CountQueuingStrategy, ByteLengthQueuingStrategy]
      .map(c => typeof c).join(',');
    const rs = new ReadableStream({ start(c) { c.enqueue('a'); c.enqueue('b'); c.close(); } });
    o.instance = rs instanceof ReadableStream;
    o.tag = Object.prototype.toString.call(rs);
    const reader = rs.getReader();
    o.locked = rs.locked;
    o.r1 = (await reader.read()).value;
    o.r2 = (await reader.read()).value;
    o.done = (await reader.read()).done;
    await reader.closed;
    reader.releaseLock();
    o.unlocked = rs.locked;
    try { rs.getReader.call({}); o.brand = 'no-throw'; } catch (e) { o.brand = e.name; }
    try { new ReadableStreamDefaultReader(); o.illegal = 'no-throw'; } catch (e) { o.illegal = e.name; }
    try { rs.getReader({ mode: 'byob' }); o.byob = 'no-throw'; } catch (e) { o.byob = e.name; }
    const ok = o.types === 'function,function,function,function,function,function,function'
      && o.instance && o.tag === '[object ReadableStream]' && o.locked === true
      && o.r1 === 'a' && o.r2 === 'b' && o.done === true && o.unlocked === false
      && o.brand === 'TypeError' && o.illegal === 'TypeError' && o.byob === 'TypeError';
    return { ok, o };
  }));

  await runCheck('2 pull backpressure + desiredSize + strategy', async () => ev(async () => {
    const o = { pulls: 0 };
    let controller;
    const rs = new ReadableStream({
      start(c) { controller = c; },
      pull(c) { o.pulls++; c.enqueue(o.pulls); },
    }, new CountQueuingStrategy({ highWaterMark: 2 }));
    await new Promise(r => setTimeout(r, 50));
    o.desired = controller.desiredSize;
    const reader = rs.getReader();
    o.first = (await reader.read()).value;
    await new Promise(r => setTimeout(r, 50));
    o.pullsAfter = o.pulls;
    await reader.cancel('stop');
    o.cancelled = true;
    const ok = o.desired === 0 && o.first === 1 && o.pullsAfter >= 2 && o.pullsAfter <= 4;
    return { ok, o };
  }));

  await runCheck('3 tee + async iterator', async () => ev(async () => {
    const o = {};
    const rs = new ReadableStream({ start(c) { c.enqueue(1); c.enqueue(2); c.close(); } });
    const [a, b] = rs.tee();
    const collect = async (s) => { const out = []; for await (const v of s) out.push(v); return out.join(','); };
    o.a = await collect(a);
    o.b = await collect(b);
    const ok = o.a === '1,2' && o.b === '1,2';
    return { ok, o };
  }));

  await runCheck('4 pipeTo + pipeThrough + TransformStream', async () => ev(async () => {
    const o = { got: [] };
    const src = new ReadableStream({ start(c) { c.enqueue('x'); c.enqueue('y'); c.close(); } });
    const upper = new TransformStream({ transform(chunk, c) { c.enqueue(chunk.toUpperCase()); } });
    const sink = new WritableStream({ write(chunk) { o.got.push(chunk); } });
    await src.pipeThrough(upper).pipeTo(sink);
    o.joined = o.got.join(',');
    o.sinkLocked = sink.locked;
    const ok = o.joined === 'X,Y' && o.sinkLocked === false;
    return { ok, o };
  }));

  await runCheck('5 Blob.stream + Response.body/bodyUsed', async () => ev(async () => {
    const o = {};
    const blob = new Blob(['hello ', 'streams']);
    let text = '';
    for await (const chunk of blob.stream()) text += new TextDecoder().decode(chunk);
    o.blobText = text;
    const resp = new Response('body-bytes');
    o.same = resp.body === resp.body;
    o.isStream = resp.body instanceof ReadableStream;
    o.usedBefore = resp.bodyUsed;
    const reader = resp.body.getReader();
    let lockedErr = '';
    try { await resp.text(); } catch (e) { lockedErr = e.name; }
    o.lockedErr = lockedErr;
    const first = await reader.read();
    o.first = new TextDecoder().decode(first.value);
    o.usedAfter = resp.bodyUsed;
    o.nullBody = new Response(null).body;
    const ok = o.blobText === 'hello streams' && o.same && o.isStream
      && o.usedBefore === false && o.lockedErr === 'TypeError'
      && o.first === 'body-bytes' && o.usedAfter === true && o.nullBody === null;
    return { ok, o };
  }));

  await runCheck('6 TextEncoder/DecoderStream roundtrip', async () => ev(async () => {
    const o = {};
    const enc = new TextEncoderStream();
    o.encoding = enc.encoding;
    const dec = new TextDecoderStream();
    o.decEncoding = dec.encoding;
    const src = new ReadableStream({ start(c) { c.enqueue('hé'); c.enqueue('llo'); c.close(); } });
    let text = '';
    for await (const chunk of src.pipeThrough(enc).pipeThrough(dec)) text += chunk;
    o.text = text;
    const ok = o.encoding === 'utf-8' && o.decEncoding === 'utf-8' && o.text === 'héllo';
    return { ok, o };
  }));

  await runCheck('7 error propagation reader/writer', async () => ev(async () => {
    const o = {};
    const boom = new Error('boom');
    const rs = new ReadableStream({ start(c) { c.error(boom); } });
    const reader = rs.getReader();
    try { await reader.read(); o.read = 'no-throw'; } catch (e) { o.read = e.message; }
    try { await reader.closed; o.closed = 'no-throw'; } catch (e) { o.closed = e.message; }
    const ws = new WritableStream({ write() { throw new Error('sink-fail'); } });
    const writer = ws.getWriter();
    try { await writer.write('x'); o.write = 'no-throw'; } catch (e) { o.write = e.message; }
    try { await writer.write('y'); o.write2 = 'no-throw'; } catch (e) { o.write2 = e.message; }
    const ok = o.read === 'boom' && o.closed === 'boom'
      && o.write === 'sink-fail' && o.write2 === 'sink-fail';
    return { ok, o };
  }));

  await runCheck('8 writer ready/desiredSize + stream body reject + old surface', async () => ev(async () => {
    const o = { got: 0 };
    const ws = new WritableStream({ write(c) { o.got++; } },
      new ByteLengthQueuingStrategy({ highWaterMark: 10 }));
    const writer = ws.getWriter();
    await writer.ready;
    o.desired = writer.desiredSize;
    await writer.write(new Uint8Array(4));
    await writer.close();
    await writer.closed;
    o.wrote = o.got;
    try {
      new Request(location.href, { method: 'POST', body: new ReadableStream() });
      o.reqBody = 'no-throw';
    } catch (e) { o.reqBody = e.name; }
    o.old = [typeof customElements, document.title,
      typeof CompressionStream].join(',');
    const ok = o.desired === 10 && o.wrote === 1
      && o.reqBody === 'TypeError' && o.old === 'object,Gate,undefined';
    return { ok, o };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m253] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
