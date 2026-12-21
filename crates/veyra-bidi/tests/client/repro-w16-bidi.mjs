// M143 §3.2 MINIMAL REPRO (scratch, not a gate): prove the fixed tree
// DENIES a worker's dynamic import of a cross-origin no-ACAO module,
// before writing the gate. Same-origin page + classic worker script;
// the worker dynamic-imports the x-origin module and reports back
// via postMessage. Expected on the fixed tree:
//   __w16 = {ok:false, name:'TypeError', message contains 'CORS check failed'}
// Expected on the M141 tree: {ok:true, value:'noacao-ok'} (no CORS at all).
// Exit 0 = deny observed; exit 1 = anything else (report the outcome).
// Usage: node repro-w16-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const W16 = `self.onmessage = async (e) => { try { const m = await import(e.data); self.postMessage({ok:true, value:m.v}); } catch (err) { self.postMessage({ok:false, name:err.name, message:err.message}); } };\n`;

const xServer = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/noacao.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(`export const v = 'noacao-ok';\n`);
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((r) => xServer.listen(0, '127.0.0.1', r));
const xOrigin = `http://127.0.0.1:${xServer.address().port}`;

const pageHtml = (xOrigin) =>
  '<!DOCTYPE html><html><head><title>w16 repro</title></head><body>' +
  '<script>' +
  `const X = ${JSON.stringify(xOrigin)};` +
  `const w = new Worker('/w16.js');` +
  `w.onmessage = (e) => { window.__w16 = e.data; };` +
  `w.postMessage(X + '/noacao.js');` +
  '</script></body></html>';

const main = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml(xOrigin));
    return;
  }
  if (url.pathname === '/w16.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(W16);
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((r) => main.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${main.address().port}`;

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(t); resolve(m[1]); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 1;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  await page.goto(`${origin}/page`);
  let w16 = null;
  for (let i = 0; i < 100 && w16 === null; i++) {
    const r = await page.evaluate(() => window.__w16).catch(() => undefined);
    if (r !== undefined && r !== null && typeof r === 'object') { w16 = r; break; }
    await new Promise((res) => setTimeout(res, 100));
  }
  console.log(JSON.stringify({ w16, workers: (await page.workers()).length }));
  if (w16 && w16.ok === false && w16.name === 'TypeError'
    && String(w16.message).includes('CORS check failed')) {
    console.log('REPRO: DENY observed (fixed-tree behavior)');
    code = 0;
  } else if (w16 && w16.ok === true) {
    console.log('REPRO: LOAD observed (old-tree behavior, no CORS)');
    code = 1;
  } else {
    console.log('REPRO: INCONCLUSIVE (worker never reported)');
    code = 1;
  }
  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  main.close();
  xServer.close();
}
process.exit(code);
