// Gate M244 (Puppeteer BiDi): realm-install optimization keeps
// observability — registry descriptors/chains, illegal
// constructors, file-picker native port shape+behavior
// (was per-realm embedded JS eval), cross-tab isolation,
// worker absence. Twin: playwright-m244-install.mjs
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const gateDir = fs.mkdtempSync(path.join(os.tmpdir(), 'veyra-m244-gate-'));
const pageHtml = `<!doctype html><title>Gate</title><body><p id="host">HelloGateWorld</p></body>`;
const workerJs = `self.onmessage = () => { self.postMessage('fs:' + typeof FileSystemHandle + ',' + typeof showOpenFilePicker + ',' + typeof DOMParser); };`;
const srv = http.createServer((req, res) => {
  if (req.url === '/w244.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    res.end(workerJs);
  } else {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    res.end(pageHtml);
  }
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m244] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 descriptors global/prototype/tag', async () => ev(() => {
    const g = Object.getOwnPropertyDescriptor(globalThis, 'Node');
    const p = Object.getOwnPropertyDescriptor(Node, 'prototype');
    const c = Object.getOwnPropertyDescriptor(Node.prototype, 'constructor');
    const t = Object.getOwnPropertyDescriptor(Node.prototype, Symbol.toStringTag);
    let o = [g.writable, g.enumerable, g.configurable,
      p.writable, p.enumerable, p.configurable,
      c.value === Node, c.writable, c.enumerable, c.configurable,
      t.value, t.writable, t.enumerable, t.configurable,
      Object.getPrototypeOf(Node) === EventTarget,
      Object.getPrototypeOf(HTMLInputElement) === HTMLElement].join(',');
    const acc = Object.getOwnPropertyDescriptor(Node.prototype, 'childNodes');
    const el = document.createElement('div');
    const before = el.childNodes;
    el.childNodes = 42;
    o += '|' + ['get' in acc, 'set' in acc, acc.set, el.childNodes === before].join(',');
    return { ok: o === 'true,false,true,false,false,false,true,true,false,true,Node,false,false,true,true,true|true,true,,true', o };
  }));
  await runCheck('2 illegal ctor + instanceof chains', async () => ev(() => {
    const el = document.createElement('input');
    const throws = [];
    for (const [label, fn] of [['Node', () => new Node()], ['Element', () => Element()],
      ['IDBRequest', () => new IDBRequest()], ['HTMLInput', () => new HTMLInputElement()]]) {
      try { fn(); throws.push(label + ':no'); } catch (e) { throws.push(label + ':' + e.name); }
    }
    const o = [el instanceof HTMLInputElement, el instanceof HTMLElement,
      el instanceof Element, el instanceof Node, el instanceof EventTarget,
      document instanceof HTMLDocument, document instanceof Document,
      getComputedStyle(el) instanceof CSSStyleDeclaration,
      el.classList instanceof DOMTokenList,
      el.attributes instanceof NamedNodeMap,
      new Text('x') instanceof CharacterData].join(',');
    return { ok: o === 'true,true,true,true,true,true,true,true,true,true,true'
      && throws.join(',') === 'Node:TypeError,Element:TypeError,IDBRequest:TypeError,HTMLInput:TypeError', o, throws };
  }));
  await runCheck('3 file-picker class shape', async () => ev(() => {
    const g = Object.getOwnPropertyDescriptor(globalThis, 'FileSystemHandle');
    const gp = Object.getOwnPropertyDescriptor(globalThis, 'showOpenFilePicker');
    const p = Object.getOwnPropertyDescriptor(FileSystemHandle, 'prototype');
    const kind = Object.getOwnPropertyDescriptor(FileSystemHandle.prototype, 'kind');
    const getFile = Object.getOwnPropertyDescriptor(FileSystemFileHandle.prototype, 'getFile');
    let plain = '';
    try { FileSystemHandle(); } catch (e) { plain = e.name + ':' + e.message; }
    let o = [g.writable, g.enumerable, g.configurable, gp.enumerable,
      p.writable, p.enumerable, p.configurable,
      kind.enumerable, kind.configurable, typeof kind.get, kind.get.name,
      getFile.enumerable, getFile.writable, getFile.configurable,
      FileSystemHandle.length, FileSystemFileHandle.length,
      showOpenFilePicker.length, showSaveFilePicker.length, showDirectoryPicker.length,
      Object.getPrototypeOf(FileSystemFileHandle) === FileSystemHandle,
      Object.getPrototypeOf(FileSystemFileHandle.prototype) === FileSystemHandle.prototype,
      Object.getPrototypeOf(FileSystemDirectoryHandle.prototype) === FileSystemHandle.prototype,
      FileSystemDirectoryHandle.prototype[Symbol.asyncIterator] === FileSystemDirectoryHandle.prototype.entries,
      Object.prototype.toString.call(new FileSystemHandle('file', 'a'))].join(',');
    return { ok: o === 'true,true,true,true,false,false,false,false,true,function,get kind,false,true,true,2,2,1,1,1,true,true,true,true,[object Object]'
      && plain === "TypeError:Class constructor FileSystemHandle cannot be invoked without 'new'", o, plain };
  }));
  await runCheck('4 handle behavior in-memory', async () => ev(async () => {
    const file = new File(['hello'], 'a.txt', { type: 'text/plain' });
    const h = new FileSystemFileHandle(file, null);
    const got = await h.getFile();
    const o = [h.kind, h.name, Object.keys(h).join('+'),
      got === file, await got.text(),
      await h.isSameEntry(h), await h.isSameEntry(new FileSystemFileHandle(file, null)),
      await h.queryPermission(), await h.requestPermission()].join(',');
    let writableErr = '';
    try { await h.createWritable(); } catch (e) { writableErr = e.name; }
    return { ok: o === 'file,a.txt,_kind+_name+_file,true,hello,true,false,granted,granted'
      && writableErr === 'NotSupportedError', o, writableErr };
  }));
  await runCheck('5 writable stream buffer ops', async () => ev(async (gateDir) => {
    const dir = new FileSystemDirectoryHandle('m244gate', gateDir);
    let fh;
    try { fh = await dir.getFileHandle('w.txt', { create: true }); }
    catch (e) { fh = await dir.getFileHandle('w.txt'); }
    const w = await fh.createWritable();
    await w.write('hello');
    await w.seek(1);
    await w.write({ type: 'write', data: 'A' });
    const writer = w.getWriter();
    let lockErr = '';
    try { w.getWriter(); } catch (e) { lockErr = e.name; }
    await writer.write('!');
    writer.releaseLock();
    await w.truncate(4);
    await w.close();
    const text = await (await fh.getFile()).text();
    let closedErr = '';
    try { await w.write('x'); } catch (e) { closedErr = e.name; }
    const o = [text, w.locked, lockErr, closedErr, Object.keys(w).join('+')].join(',');
    return { ok: o === 'hA!l,false,TypeError,InvalidStateError,_handle+_buffer+_position+_closed+_locked', o };
  }, gateDir));
  await runCheck('6 directory entries/resolve/remove', async () => ev(async (gateDir) => {
    const dir = new FileSystemDirectoryHandle('m244gate', gateDir);
    const names = [];
    for await (const [name, handle] of dir.entries()) names.push(name + ':' + handle.kind);
    const keys = [];
    for await (const k of dir.keys()) keys.push(k);
    const fh = await dir.getFileHandle('w.txt');
    const resolved = await dir.resolve(fh);
    await dir.removeEntry('w.txt');
    let gone = '';
    try { await dir.getFileHandle('w.txt'); } catch (e) { gone = e.name; }
    let badName = '';
    try { await dir.getFileHandle('../x'); } catch (e) { badName = e.name; }
    const o = [names.join('+'), keys.join('+'), resolved.join('/'), gone, badName].join(',');
    return { ok: o === 'w.txt:file,w.txt,w.txt,NotFoundError,TypeError', o };
  }, gateDir));
  await runCheck('7 cross-tab realm isolation', async () => {
    await ev(() => {
      Node.prototype.__m244marker = 'tab1';
      FileSystemHandle.prototype.__m244marker = 'tab1';
      globalThis.__m244marker = 'tab1';
      return true;
    });
    const page2 = await browser.newPage();
    page2.setDefaultTimeout(30000);
    await page2.goto(origin + '/'); await sleep(300);
    const o = await page2.evaluate(() => [
      typeof Node.prototype.__m244marker,
      typeof FileSystemHandle.prototype.__m244marker,
      typeof globalThis.__m244marker,
      document.createElement('div') instanceof EventTarget,
      typeof showOpenFilePicker].join(','));
    await page2.close();
    return { ok: o === 'undefined,undefined,undefined,true,function', o };
  });
  await runCheck('8 worker absence', async () => ev(async () => {
    const w = new Worker('/w244.js');
    const msg = await new Promise((resolve) => {
      w.onmessage = (e) => resolve(String(e.data));
      w.onerror = () => resolve('error');
      setTimeout(() => resolve('timeout'), 5000);
      w.postMessage('go');
    });
    return { ok: msg === 'fs:undefined,undefined,undefined', msg };
  }));

} catch (e) { console.error('[m244] FATAL ' + String(e?.stack ?? e)); code = 1; }
finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: code === 0 && passed === results.length && results.length === 8, passed, failed: results.length - passed }));
  try { await browser?.close(); } catch {}
  proc.kill('SIGKILL'); srv.close(); fs.rmSync(gateDir, { recursive: true, force: true });
  process.exit(code === 0 && passed === 8 ? 0 : 1);
}
