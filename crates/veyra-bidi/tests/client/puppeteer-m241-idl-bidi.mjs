// Gate M241 (Puppeteer BiDi): remaining IDL reflection (input/
// textarea/select/fieldset/form/table/img/anchor, two-way to
// attributes), anchor URL-part setters changing href, micro
// wrong-behavior batch (null setters, URL origin/userinfo +
// canParse/parse, baseURI, HTMLDocument tag, indexedDB.cmp,
// onmessageerror, ancestorOrigins, XHR overrideMimeType/
// responseXML, window stop/find/moveTo/resizeTo/event,
// performance.toJSON, String(sheet)), synchronous scroll flush
// on dynamic elements. Twin: playwright-m241-idl.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><head><style>body{margin:0}</style></head>
<body><p>HelloGateWorld</p>
<div id="static" style="height:80px;width:200px;overflow:auto"><div style="height:300px;width:400px"></div></div>
<datalist id="dl"><option value="a"></option></datalist>
</body>`;
const srv = http.createServer((req, res) => {
  if (req.url === '/xml') {
    res.writeHead(200, { 'content-type': 'application/xml', 'cache-control': 'no-store' });
    res.end('<?xml version="1.0"?><root><item>42</item></root>');
  } else if (req.url === '/plain') {
    res.writeHead(200, { 'content-type': 'text/plain', 'cache-control': 'no-store' });
    res.end('<root><item>7</item></root>');
  } else if (req.url === '/missing.png') {
    res.writeHead(404, { 'cache-control': 'no-store' });
    res.end('nope');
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
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m241] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 input/textarea IDL reflection two-way', async () => ev(() => {
    const o = {};
    const i = document.createElement('input');
    o.maxDef = i.maxLength; o.minDef = i.minLength; o.sizeDef = i.size;
    i.maxLength = 10; o.maxAttr = i.getAttribute('maxlength');
    i.setAttribute('maxlength', '3'); o.maxProp = i.maxLength;
    try { i.maxLength = -2; o.maxNeg = 'no-throw'; } catch (e) { o.maxNeg = e.name; }
    i.minLength = 2; o.minAttr = i.getAttribute('minlength');
    i.size = 5; o.sizeAttr = i.getAttribute('size');
    i.autocomplete = 'email'; o.ac = [i.autocomplete, i.getAttribute('autocomplete')].join('/');
    i.accept = '.png'; o.accept = [i.accept, i.getAttribute('accept')].join('/');
    i.dirName = 'x.dir'; o.dirName = [i.dirName, i.getAttribute('dirname')].join('/');
    o.fmDef = i.formMethod; i.formMethod = 'post';
    o.fm = [i.formMethod, i.getAttribute('formmethod')].join('/');
    i.formMethod = 'bogus'; o.fmBad = i.formMethod;
    o.feDef = i.formEnctype; i.formEnctype = 'multipart/form-data';
    o.fe = [i.formEnctype, i.getAttribute('formenctype')].join('/');
    i.formTarget = '_blank'; o.ft = [i.formTarget, i.getAttribute('formtarget')].join('/');
    i.capture = 'user'; o.cap = [i.capture, i.getAttribute('capture')].join('/');
    i.capture = 'bogus'; o.capBad = i.capture;
    i.autofocus = true; o.af = [i.autofocus, i.hasAttribute('autofocus')].join('/');
    i.autofocus = false; o.afOff = [i.autofocus, i.hasAttribute('autofocus')].join('/');
    const c = document.createElement('input'); c.type = 'checkbox';
    o.dcDef = c.defaultChecked; c.defaultChecked = true;
    o.dc = [c.defaultChecked, c.hasAttribute('checked')].join('/');
    c.defaultChecked = false; o.dcOff = [c.defaultChecked, c.hasAttribute('checked')].join('/');
    c.indeterminate = true; o.ind = [c.indeterminate, c.hasAttribute('indeterminate')].join('/');
    const t = document.createElement('textarea');
    o.rowsDef = t.rows; o.colsDef = t.cols; o.wrapDef = t.wrap;
    t.rows = 5; t.cols = 40; t.wrap = 'hard';
    o.ta = [t.getAttribute('rows'), t.getAttribute('cols'), t.getAttribute('wrap')].join('/');
    t.setAttribute('rows', '7'); o.rowsProp = t.rows;
    t.maxLength = 9; o.taMax = [t.maxLength, t.getAttribute('maxlength')].join('/');
    t.value = 'a\u{1F600}b'; o.textLength = t.textLength;
    const ok = o.maxDef === -1 && o.minDef === -1 && o.sizeDef === 20
      && o.maxAttr === '10' && o.maxProp === 3 && o.maxNeg === 'IndexSizeError'
      && o.minAttr === '2' && o.sizeAttr === '5' && o.ac === 'email/email'
      && o.accept === '.png/.png' && o.dirName === 'x.dir/x.dir'
      && o.fmDef === 'get' && o.fm === 'post/post' && o.fmBad === 'get'
      && o.feDef === 'application/x-www-form-urlencoded'
      && o.fe === 'multipart/form-data/multipart/form-data'
      && o.ft === '_blank/_blank' && o.cap === 'user/user' && o.capBad === ''
      && o.af === 'true/true' && o.afOff === 'false/false'
      && o.dcDef === false && o.dc === 'true/true' && o.dcOff === 'false/false'
      && o.ind === 'true/false'
      && o.rowsDef === 2 && o.colsDef === 20 && o.wrapDef === 'soft'
      && o.ta === '5/40/hard' && o.rowsProp === 7 && o.taMax === '9/9'
      && o.textLength === 4;
    return { ok, o };
  }));

  await runCheck('2 stepUp/stepDown/valueAsDate/setRangeText/showPicker/list/formAction', async () => ev(() => {
    const o = {};
    const n = document.createElement('input');
    n.type = 'number'; n.min = '0'; n.max = '9'; n.step = '2'; n.value = '5';
    n.stepUp(); o.up1 = n.value; n.stepUp(); o.up2 = n.value;
    n.stepDown(); o.down = n.value; n.stepDown(10); o.downClamp = n.value;
    const d = document.createElement('input');
    d.type = 'date'; d.value = '2026-12-25';
    o.vad = d.valueAsDate && d.valueAsDate.getTime() === Date.UTC(2026, 11, 25);
    d.stepUp(); o.dateUp = d.value;
    d.valueAsDate = new Date(Date.UTC(2027, 0, 2)); o.dateSet = d.value;
    d.valueAsDate = null; o.dateClear = d.value;
    o.vadNull = d.valueAsDate === null;
    const t = document.createElement('input');
    t.type = 'text'; t.value = 'hello world';
    t.setRangeText('X', 6, 11, 'select');
    o.srt = [t.value, t.selectionStart, t.selectionEnd].join('/');
    const ta = document.createElement('textarea'); ta.value = 'abcdef';
    ta.setRangeText('Z', 2, 4, 'end');
    o.srtTa = [ta.value, ta.selectionStart, ta.selectionEnd].join('/');
    try { n.setRangeText('x'); o.srtBad = 'no-throw'; } catch (e) { o.srtBad = e.name; }
    try { d.showPicker(); o.spDate = 'no-throw'; } catch (e) { o.spDate = e.name; }
    try { t.showPicker(); o.spText = 'no-throw'; } catch (e) { o.spText = e.name; }
    const li = document.createElement('input');
    document.body.appendChild(li);
    li.setAttribute('list', 'dl');
    o.list = li.list && li.list.id === 'dl';
    li.setAttribute('list', 'missing'); o.listNull = li.list === null;
    const fa = document.createElement('input');
    o.faDef = fa.formAction === location.href;
    fa.formAction = '/submit?x=1';
    o.fa = [fa.formAction, fa.getAttribute('formaction')].join('|');
    const ok = o.up1 === '7' && o.up2 === '9' && o.down === '7' && o.downClamp === '0'
      && o.vad === true && o.dateUp === '2026-12-26' && o.dateSet === '2027-01-02'
      && o.dateClear === '' && o.vadNull === true
      && o.srt === 'hello X/6/7' && o.srtTa === 'abZef/3/3' && o.srtBad === 'InvalidStateError'
      && o.spDate === 'NotAllowedError' && o.spText === 'InvalidStateError'
      && o.list === true && o.listNull === true && o.faDef === true
      && o.fa === location.origin + '/submit?x=1|/submit?x=1';
    return { ok, o };
  }));

  await runCheck('3 select/fieldset/form/table reflection + methods', async () => ev(() => {
    const o = {};
    const s = document.createElement('select');
    const mk = (v, id) => { const op = document.createElement('option'); op.value = v; op.textContent = v; if (id) op.id = id; return op; };
    s.add(mk('a')); s.add(mk('b', 'optb')); s.add(mk('c'), 0);
    o.order = [...s.options].map(x => x.value).join(',');
    o.item = s.item(1).value; o.itemOob = s.item(9) === null;
    o.named = s.namedItem('optb').value; o.namedNull = s.namedItem('zz') === null;
    o.sizeDef = s.size; s.size = 3; o.sizeAttr = s.getAttribute('size');
    o.type = s.type; s.setAttribute('multiple', ''); o.typeM = s.type;
    s.removeAttribute('multiple');
    s.selectedIndex = 1;
    o.selOpts = [s.selectedOptions.length, s.selectedOptions[0].value].join('/');
    try { s.add(document.createElement('div')); o.addBad = 'no-throw'; } catch (e) { o.addBad = e.name; }
    const fs = document.createElement('fieldset');
    fs.innerHTML = '<input><div><button></button></div><select></select>';
    o.fsEls = fs.elements.length;
    fs.name = 'group1'; o.fsName = [fs.name, fs.getAttribute('name')].join('/');
    const f = document.createElement('form');
    f.target = '_self'; f.autocomplete = 'off'; f.acceptCharset = 'utf-8'; f.rel = 'noopener';
    o.form = [f.getAttribute('target'), f.getAttribute('autocomplete'),
      f.getAttribute('accept-charset'), f.getAttribute('rel')].join('/');
    o.relList = [f.relList.contains('noopener'), f.relList.length].join('/');
    f.relList.add('noreferrer');
    o.relAfter = f.getAttribute('rel');
    const tb = document.createElement('table');
    tb.border = '1'; tb.cellPadding = '4'; tb.cellSpacing = '2';
    o.table = [tb.getAttribute('border'), tb.getAttribute('cellpadding'),
      tb.getAttribute('cellspacing'), tb.cellPadding].join('/');
    const ok = o.order === 'c,a,b' && o.item === 'a' && o.itemOob === true
      && o.named === 'b' && o.namedNull === true
      && o.sizeDef === 0 && o.sizeAttr === '3'
      && o.type === 'select-one' && o.typeM === 'select-multiple'
      && o.selOpts === '1/a' && o.addBad === 'TypeError'
      && o.fsEls === 3 && o.fsName === 'group1/group1'
      && o.form === '_self/off/utf-8/noopener'
      && o.relList === 'true/1' && o.relAfter === 'noopener noreferrer'
      && o.table === '1/4/2/4';
    return { ok, o };
  }));

  await runCheck('4 img + anchor reflection, img.decode', async () => ev(async () => {
    const o = {};
    const im = document.createElement('img');
    o.loadingDef = im.loading; im.loading = 'lazy';
    o.loading = [im.loading, im.getAttribute('loading')].join('/');
    im.loading = 'bogus'; o.loadingBad = im.loading;
    o.decodingDef = im.decoding; im.decoding = 'async';
    o.decoding = [im.decoding, im.getAttribute('decoding')].join('/');
    o.coDef = im.crossOrigin;
    im.crossOrigin = ''; o.coAnon = [im.crossOrigin, im.getAttribute('crossorigin')].join('/');
    im.crossOrigin = 'use-credentials'; o.coCred = im.crossOrigin;
    im.crossOrigin = null; o.coNull = [im.crossOrigin, im.hasAttribute('crossorigin')].join('/');
    im.referrerPolicy = 'no-referrer';
    o.rp = [im.referrerPolicy, im.getAttribute('referrerpolicy')].join('/');
    im.referrerPolicy = 'bogus'; o.rpBad = im.referrerPolicy;
    im.useMap = '#m'; o.useMap = [im.useMap, im.getAttribute('usemap')].join('/');
    im.isMap = true; o.isMap = [im.isMap, im.hasAttribute('ismap')].join('/');
    o.fpDef = im.fetchPriority; im.fetchPriority = 'high';
    o.fp = [im.fetchPriority, im.getAttribute('fetchpriority')].join('/');
    o.decodeNoSrc = await im.decode().then(() => 'resolved', e => e.name);
    const broken = document.createElement('img');
    broken.src = location.origin + '/missing.png';
    document.body.appendChild(broken);
    await new Promise(r => { broken.addEventListener('error', r); broken.addEventListener('load', r); setTimeout(r, 2000); });
    o.decodeBroken = await broken.decode().then(() => 'resolved', e => e.name);
    const a = document.createElement('a');
    a.download = 'file.txt'; a.hreflang = 'id'; a.rel = 'noopener'; a.target = '_blank';
    a.type = 'text/html'; a.referrerPolicy = 'origin'; a.ping = 'https://example.com/ping';
    o.anchor = [a.getAttribute('download'), a.getAttribute('hreflang'), a.getAttribute('rel'),
      a.getAttribute('target'), a.getAttribute('type'), a.getAttribute('referrerpolicy'),
      a.getAttribute('ping'), a.download, a.hreflang, a.ping].join('/');
    const ok = o.loadingDef === 'eager' && o.loading === 'lazy/lazy' && o.loadingBad === 'eager'
      && o.decodingDef === 'auto' && o.decoding === 'async/async'
      && o.coDef === null && o.coAnon === 'anonymous/' && o.coCred === 'use-credentials'
      && o.coNull === '/false'
      && o.rp === 'no-referrer/no-referrer' && o.rpBad === ''
      && o.useMap === '#m/#m' && o.isMap === 'true/true'
      && o.fpDef === 'auto' && o.fp === 'high/high'
      && o.decodeNoSrc === 'resolved' && o.decodeBroken === 'EncodingError'
      && o.anchor === 'file.txt/id/noopener/_blank/text/html/origin/https://example.com/ping/file.txt/id/https://example.com/ping';
    return { ok, o };
  }));

  await runCheck('5 anchor URL-part setters change href', async () => ev(() => {
    const o = {};
    const a = document.createElement('a');
    a.href = location.origin + '/p?q=1#h';
    a.pathname = '/x y'; o.afterPath = a.href;
    a.search = '?a=2'; o.afterSearch = a.href;
    a.hash = 'frag'; o.afterHash = a.href;
    a.hostname = 'example.com'; o.afterHost = a.href;
    a.port = '8080'; o.afterPort = a.href;
    a.protocol = 'https:'; o.afterProto = a.href;
    o.attr = a.getAttribute('href');
    a.port = '99999'; o.badPort = a.port;
    a.hostname = 'bad host'; o.badHost = a.hostname;
    a.protocol = 'not a scheme:'; o.badProto = a.protocol;
    a.host = 'other.test:9090'; o.afterHostSet = a.href;
    const before = a.href;
    a.origin = 'http://evil.test'; o.originRO = a.href === before && a.origin === 'https://other.test:9090';
    a.search = ''; a.hash = '';
    o.cleared = a.href;
    const rel = document.createElement('a');
    rel.setAttribute('href', '/rel');
    rel.pathname = '/abs';
    o.relResolved = rel.href === location.origin + '/abs';
    const ok = o.afterPath === location.origin + '/x%20y?q=1#h'
      && o.afterSearch === location.origin + '/x%20y?a=2#h'
      && o.afterHash === location.origin + '/x%20y?a=2#frag'
      && o.afterHost === 'http://example.com:' + location.port + '/x%20y?a=2#frag'
      && o.afterPort === 'http://example.com:8080/x%20y?a=2#frag'
      && o.afterProto === 'https://example.com:8080/x%20y?a=2#frag'
      && o.attr === o.afterProto
      && o.badPort === '8080' && o.badHost === 'example.com' && o.badProto === 'https:'
      && o.afterHostSet === 'https://other.test:9090/x%20y?a=2#frag'
      && o.originRO === true
      && o.cleared === 'https://other.test:9090/x%20y'
      && o.relResolved === true;
    return { ok, o };
  }));

  await runCheck('6 micro: null setters, URL, baseURI, tags, toJSON', async () => ev(() => {
    const o = {};
    const d = document.createElement('div');
    d.textContent = 'x'; d.textContent = null; o.tcNull = JSON.stringify(d.textContent);
    d.textContent = 'x'; d.textContent = undefined; o.tcUndef = JSON.stringify(d.textContent);
    d.innerHTML = '<b>x</b>'; d.innerHTML = null; o.ihNull = JSON.stringify(d.innerHTML);
    d.innerHTML = '<b>x</b>'; d.innerHTML = undefined; o.ihUndef = JSON.stringify(d.innerHTML);
    const u = new URL('https://user:pass@ex.com:8443/p?q=1');
    o.url = [u.origin, u.username, u.password, u.href].join('|');
    u.username = 'u2'; u.password = 'p2'; o.urlSet = u.href;
    o.fileOrigin = new URL('file:///tmp/x').origin;
    o.canParse = [URL.canParse('https://x.test'), URL.canParse('::'),
      URL.canParse('/p', 'https://x.test'), URL.canParse('/p'),
      URL.canParse('https://x.test', '::')].join(',');
    o.parse = [URL.parse('https://x.test/p').pathname, URL.parse('::') === null].join(',');
    o.baseURI = d.baseURI === location.href && document.baseURI === location.href;
    o.docTag = Object.prototype.toString.call(document);
    o.sheetStr = String(document.styleSheets[0]);
    o.perfJson = performance.toJSON().timeOrigin === performance.timeOrigin;
    const ok = o.tcNull === '""' && o.tcUndef === '""' && o.ihNull === '""' && o.ihUndef === '""'
      && o.url === 'https://ex.com:8443|user|pass|https://user:pass@ex.com:8443/p?q=1'
      && o.urlSet === 'https://u2:p2@ex.com:8443/p?q=1'
      && o.fileOrigin === 'null'
      && o.canParse === 'true,false,true,false,false'
      && o.parse === '/p,true' && o.baseURI === true
      && o.docTag === '[object HTMLDocument]'
      && o.sheetStr === '[object CSSStyleSheet]'
      && o.perfJson === true;
    return { ok, o };
  }));

  await runCheck('7 micro: cmp/onmessageerror/ancestorOrigins/window/XHR', async () => ev(async () => {
    const o = {};
    o.cmp = [indexedDB.cmp(1, 2), indexedDB.cmp('b', 'a'),
      indexedDB.cmp([1, 2], [1, 2]), indexedDB.cmp(2, 'a')].join(',');
    try { indexedDB.cmp({}, 1); o.cmpBad = 'no-throw'; } catch (e) { o.cmpBad = e.name; }
    const ch = new MessageChannel();
    const handler = () => {};
    ch.port1.onmessageerror = handler;
    o.ome = ch.port1.onmessageerror === handler;
    ch.port1.onmessageerror = null;
    o.omeNull = ch.port1.onmessageerror === null;
    o.msg = await new Promise(resolve => {
      ch.port1.onmessage = e => resolve(e.data);
      ch.port2.postMessage('hi');
      setTimeout(() => resolve('timeout'), 2000);
    });
    const ao = location.ancestorOrigins;
    o.ao = [ao.length, String(ao.item(0)), ao.contains(location.origin),
      Object.prototype.toString.call(ao)].join('|');
    o.eventOutside = window.event === undefined;
    let seen = false;
    const btn = document.createElement('button');
    document.body.appendChild(btn);
    btn.addEventListener('click', e => { seen = window.event === e; });
    btn.click();
    o.eventInside = seen; o.eventAfter = window.event === undefined;
    o.find = [window.find('HelloGateWorld'), window.find('hellogateworld'),
      window.find('hellogateworld', true), window.find('nope-not-here')].join(',');
    const w0 = window.innerWidth;
    o.winFns = [typeof window.stop, typeof window.moveTo, typeof window.resizeTo].join(',');
    window.stop(); window.moveTo(0, 0); window.resizeTo(10, 10);
    o.winNoop = window.innerWidth === w0;
    const xhr = (url, setup) => new Promise(resolve => {
      const x = new XMLHttpRequest();
      x.open('GET', url);
      if (setup) setup(x);
      x.onload = () => resolve(x);
      x.onerror = () => resolve(x);
      x.send();
    });
    const x1 = await xhr('/xml');
    o.xml = x1.responseXML && x1.responseXML.documentElement.tagName + ':' +
      x1.responseXML.querySelector('item').textContent;
    o.xmlIdentity = x1.responseXML === x1.responseXML;
    try { x1.overrideMimeType('text/plain'); o.overrideLate = 'no-throw'; }
    catch (e) { o.overrideLate = e.name; }
    const x2 = await xhr('/plain');
    o.plainXml = x2.responseXML === null;
    const x3 = await xhr('/plain', x => x.overrideMimeType('text/xml'));
    o.overrideXml = x3.responseXML && x3.responseXML.querySelector('item').textContent;
    const x4 = await xhr('/xml', x => { x.responseType = 'document'; });
    o.docType = x4.response === x4.responseXML && !!x4.response;
    const x5 = await xhr('/xml', x => { x.responseType = 'text'; });
    try { void x5.responseXML; o.xmlTextType = 'no-throw'; } catch (e) { o.xmlTextType = e.name; }
    const ok = o.cmp === '-1,1,0,-1' && o.cmpBad === 'DataError'
      && o.ome === true && o.omeNull === true && o.msg === 'hi'
      && o.ao === '0|null|false|[object DOMStringList]'
      && o.eventOutside === true && o.eventInside === true && o.eventAfter === true
      && o.find === 'true,true,false,false'
      && o.winFns === 'function,function,function' && o.winNoop === true
      && o.xml.toLowerCase() === 'root:42' && o.xmlIdentity === true
      && o.overrideLate === 'InvalidStateError'
      && o.plainXml === true && o.overrideXml === '7'
      && o.docType === true && o.xmlTextType === 'InvalidStateError';
    return { ok, o };
  }));

  await runCheck('8 synchronous scroll flush on dynamic elements', async () => ev(() => {
    const o = {};
    const st = document.getElementById('static');
    o.staticH = st.scrollHeight; o.staticClient = st.clientHeight;
    const c = document.createElement('div');
    c.style.cssText = 'height:100px;width:200px;overflow:auto';
    document.body.appendChild(c);
    const inner = document.createElement('div');
    inner.style.cssText = 'height:500px;width:600px';
    c.appendChild(inner);
    // Same task, no await: the M240 audit read 0 here and the
    // scrollTop set below was clamped away.
    o.dynH = c.scrollHeight; o.dynW = c.scrollWidth;
    o.dynClientH = c.clientHeight; o.dynClientW = c.clientWidth;
    c.scrollTop = 120; o.dynTop = c.scrollTop;
    c.scrollLeft = 50; o.dynLeft = c.scrollLeft;
    const c2 = document.createElement('div');
    c2.style.cssText = 'height:90px;width:180px;overflow:auto';
    document.body.appendChild(c2);
    c2.innerHTML = '<div style="height:400px;width:500px"></div>';
    o.ihH = c2.scrollHeight; o.ihClient = c2.clientHeight;
    c2.scrollTop = 80; o.ihTop = c2.scrollTop;
    inner.style.height = '900px';
    o.grownH = c.scrollHeight;
    o.winScroll = typeof window.scrollY === 'number';
    window.scrollTo(0, 0);
    const ok = o.staticH >= 300 && o.staticClient > 0 && o.staticClient <= 80
      && o.dynH >= 500 && o.dynW >= 600
      && o.dynClientH > 0 && o.dynClientH <= 100
      && o.dynClientW > 150 && o.dynClientW <= 200
      && o.dynTop === 120 && o.dynLeft === 50
      && o.ihH >= 400 && o.ihClient > 0 && o.ihClient <= 90 && o.ihTop === 80
      && o.grownH >= 900 && o.winScroll === true;
    return { ok, o };
  }));

  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length && results.length === 8, passed, failed: results.filter(r => !r.ok).map(r => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) { console.error('[m241] ' + e.message); code = 1; } finally { proc.kill(); srv.close(); }
process.exit(code);
