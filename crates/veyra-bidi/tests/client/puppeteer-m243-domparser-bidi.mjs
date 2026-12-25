// Gate M243 (Puppeteer BiDi): DOMParser 1b — constructible
// via registry, brand-checked parseFromString, 5-type enum
// TypeError, text/html inert document (script not executed,
// resource not loaded, contentType/URL/origin/encoding,
// defaultView/location null, compatMode), adoption into the
// main document, XML subset (namespaces/CDATA/PI/entities,
// case-sensitive tagName), parsererror document (3 failure
// classes, no throw), xhtml/svg paths, XMLSerializer
// roundtrip, M242 instanceof regression + worker absence.
// Twin: playwright-m243-domparser.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body><p id="host">HelloGateWorld</p></body>`;
const workerJs = `self.onmessage = () => {
  self.postMessage('domparser:' + typeof DOMParser
    + ',xmlserializer:' + typeof XMLSerializer);
};
`;
let imgHits = 0;
const srv = http.createServer((req, res) => {
  if (req.url === '/w243.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    res.end(workerJs);
  } else if (req.url === '/hit.png') {
    imgHits++;
    res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'no-store' });
    res.end(Buffer.from([0x89, 0x50, 0x4e, 0x47]));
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
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m243] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 ctor/brand/enum TypeErrors', async () => ev(() => {
    const o = {};
    const p = new DOMParser();
    o.instance = [p instanceof DOMParser, Object.prototype.toString.call(p),
      DOMParser.name, DOMParser.length,
      typeof DOMParser.prototype.parseFromString,
      DOMParser.prototype.parseFromString.length].join(',');
    const d = Object.getOwnPropertyDescriptor(DOMParser, 'prototype');
    o.descriptor = [d.writable, d.configurable, d.enumerable].join(',');
    const throws = [];
    const attempt = (label, fn) => {
      try { fn(); throws.push(label + ':no-throw'); }
      catch (e) { throws.push(label + ':' + e.name); }
    };
    attempt('plain', () => DOMParser());
    attempt('fakeThis', () => DOMParser.prototype.parseFromString.call({}, '<x/>', 'text/xml'));
    attempt('protoThis', () => DOMParser.prototype.parseFromString.call(
      Object.create(DOMParser.prototype), '<x/>', 'text/xml'));
    attempt('badType', () => p.parseFromString('<x/>', 'text/plain'));
    attempt('caseType', () => p.parseFromString('<x/>', 'TEXT/HTML'));
    attempt('missing', () => p.parseFromString('<x/>'));
    attempt('missingBoth', () => p.parseFromString());
    o.throws = throws.join(' ');
    const ok = o.instance === 'true,[object DOMParser],DOMParser,0,function,2'
      && o.descriptor === 'false,false,false'
      && throws.every(x => x.endsWith(':TypeError'));
    return { ok, o };
  }));

  await runCheck('2 text/html inert + contentType/URL/origin/compatMode', async () => {
    const r = await ev(() => {
      const o = {};
      const doc = new DOMParser().parseFromString(
        '<title>T243</title><script>window.__pwned243 = 1;</script>'
        + '<body><p id="q">inert</p><img src="/hit.png"></body>', 'text/html');
      o.scriptRan = typeof window.__pwned243;
      o.shape = [doc instanceof HTMLDocument, doc instanceof Document,
        doc instanceof Node, doc instanceof EventTarget,
        Object.prototype.toString.call(doc)].join(',');
      o.meta = [doc.contentType, doc.characterSet, doc.compatMode,
        doc.URL === location.href, doc.documentURI === location.href,
        doc.origin === location.origin, String(doc.defaultView), String(doc.location)].join(',');
      o.tree = [doc.title, doc.querySelector('#q').textContent,
        doc.body.ownerDocument === doc,
        doc.querySelector('script') !== null,
        doc.documentElement.tagName].join(',');
      const strict = new DOMParser().parseFromString(
        '<!doctype html><body>x</body>', 'text/html');
      o.strictCompat = strict.compatMode;
      o.mainMeta = [document.contentType, document.characterSet,
        document.compatMode, document.defaultView === window,
        document.location === location].join(',');
      const ok = o.scriptRan === 'undefined'
        && o.shape === 'true,true,true,true,[object HTMLDocument]'
        && o.meta === 'text/html,UTF-8,BackCompat,true,true,true,null,null'
        && o.tree === 'T243,inert,true,true,HTML'
        && o.strictCompat === 'CSS1Compat'
        && o.mainMeta === 'text/html,UTF-8,CSS1Compat,true,true';
      return { ok, o };
    });
    await sleep(400);
    r.o = { ...r.o, imgHits };
    r.ok = r.ok && imgHits === 0;
    return r;
  });

  await runCheck('3 adoption into main document', async () => ev(() => {
    const o = {};
    const doc = new DOMParser().parseFromString(
      '<body><div id="adopted"><b>bold</b> text</div></body>', 'text/html');
    const node = doc.querySelector('#adopted');
    o.before = [node.ownerDocument === doc, node.ownerDocument === document].join(',');
    document.body.appendChild(node);
    const inMain = document.querySelector('#adopted');
    o.after = [inMain === node, inMain.ownerDocument === document,
      inMain.textContent, inMain instanceof HTMLDivElement].join(',');
    const xml = new DOMParser().parseFromString(
      '<root><item id="xi">xml-node</item></root>', 'text/xml');
    const item = xml.querySelector('item');
    const imported = document.importNode(item, true);
    o.imported = [imported.ownerDocument === document,
      item.ownerDocument === xml, imported.textContent,
      imported.getAttribute('id')].join(',');
    document.body.appendChild(imported);
    o.xmlInMain = document.querySelector('#xi').textContent;
    node.remove(); imported.remove();
    const ok = o.before === 'true,false'
      && o.after === 'true,true,bold text,true'
      && o.imported === 'true,true,xml-node,xi'
      && o.xmlInMain === 'xml-node';
    return { ok, o };
  }));

  await runCheck('4 XML namespaces/CDATA/PI/entities/case', async () => ev(() => {
    const o = {};
    const doc = new DOMParser().parseFromString(
      '<?xml version="1.0" encoding="UTF-8"?>'
      + '<!--top--><?pi-target some data?>'
      + '<Root xmlns="urn:default" xmlns:p="urn:p" p:attr="v&amp;1" plain="x">'
      + '<Child>text &lt;&amp;&#65;&#x42;</Child>'
      + '<p:Leaf><![CDATA[raw <not-markup> & stuff]]></p:Leaf>'
      + '<empty/></Root>', 'text/xml');
    const root = doc.documentElement;
    o.doc = [doc instanceof Document, doc instanceof HTMLDocument,
      doc.contentType, doc.characterSet, doc.compatMode,
      String(doc.defaultView), String(doc.location),
      doc.URL === location.href, doc.origin === location.origin].join(',');
    o.root = [root.tagName, root.localName, String(root.prefix), root.namespaceURI,
      root.getAttribute('p:attr'), root.getAttribute('plain'),
      root.getAttribute('xmlns:p')].join(',');
    const child = root.children[0];
    o.child = [child.tagName, child.namespaceURI, child.textContent].join(',');
    const leaf = root.children[1];
    const cdata = leaf.firstChild;
    o.leaf = [leaf.tagName, leaf.localName, leaf.prefix, leaf.namespaceURI].join(',');
    o.cdata = [cdata.nodeType, cdata.nodeName, cdata.data,
      cdata instanceof CDATASection, cdata instanceof Text,
      cdata instanceof CharacterData, cdata.ownerDocument === doc,
      Object.prototype.toString.call(cdata)].join(',');
    const pi = [...doc.childNodes].find(n => n.nodeType === 7);
    o.pi = pi ? [pi.target, pi.data, pi.nodeName,
      pi instanceof ProcessingInstruction, pi instanceof CharacterData].join(',') : 'none';
    const comment = [...doc.childNodes].find(n => n.nodeType === 8);
    o.comment = comment ? comment.data : 'none';
    const illegal = [];
    for (const [name, C] of [['CDATASection', CDATASection],
      ['ProcessingInstruction', ProcessingInstruction]]) {
      try { new C(); illegal.push(name + ':no-throw'); }
      catch (e) { illegal.push(name + ':' + e.name); }
    }
    o.illegal = illegal.join(' ');
    const ok = o.doc === 'true,false,text/xml,UTF-8,CSS1Compat,null,null,true,true'
      && o.root === 'Root,Root,null,urn:default,v&1,x,urn:p'
      && o.child === 'Child,urn:default,text <&AB'
      && o.leaf === 'p:Leaf,Leaf,p,urn:p'
      && o.cdata === '4,#cdata-section,raw <not-markup> & stuff,true,true,true,true,[object CDATASection]'
      && o.pi === 'pi-target,some data,pi-target,true,true'
      && o.comment === 'top'
      && illegal.every(x => x.endsWith(':TypeError'));
    return { ok, o };
  }));

  await runCheck('5 parsererror document, no throw (3 classes)', async () => ev(() => {
    const o = {};
    const p = new DOMParser();
    const cases = {
      mismatched: '<root><a></root>',
      badEntity: '<root>&nosuch;</root>',
      junkAfter: '<root/>trailing',
      unboundPrefix: '<p:root/>',
      empty: '',
      doctypeEntity: '<!DOCTYPE r [<!ENTITY x "y">]><r>&x;</r>',
    };
    o.cases = {};
    let allOk = true;
    for (const [name, src] of Object.entries(cases)) {
      let doc = null, threw = null;
      try { doc = p.parseFromString(src, 'application/xml'); }
      catch (e) { threw = e.name; }
      const root = doc && doc.documentElement;
      const good = !threw && root
        && root.localName === 'parsererror'
        && root.namespaceURI === 'http://www.mozilla.org/newlayout/xml/parsererror.xml'
        && root.textContent.includes('XML parse error')
        && doc.contentType === 'application/xml'
        && doc instanceof Document && !(doc instanceof HTMLDocument);
      o.cases[name] = threw ? 'threw:' + threw
        : [root && root.localName, root && root.namespaceURI,
           root && root.textContent.slice(0, 60)].join('|');
      allOk = allOk && good;
    }
    // DOCTYPE without entity use parses; internal subset is
    // skipped, never expanded.
    const dt = p.parseFromString(
      '<!DOCTYPE root [<!ENTITY x "y">]><root>ok</root>', 'text/xml');
    o.doctypeOk = [dt.documentElement.localName, dt.documentElement.textContent,
      dt.doctype && dt.doctype.name].join(',');
    const ok = allOk && o.doctypeOk === 'root,ok,root';
    return { ok, o };
  }));

  await runCheck('6 xhtml/svg paths', async () => ev(() => {
    const o = {};
    const p = new DOMParser();
    const xhtml = p.parseFromString(
      '<html xmlns="http://www.w3.org/1999/xhtml"><head><title>x</title></head>'
      + '<body><p id="xp">hi</p></body></html>', 'application/xhtml+xml');
    o.xhtml = [xhtml.contentType, xhtml.documentElement.tagName,
      xhtml.documentElement.namespaceURI,
      xhtml.querySelector('body').tagName,
      xhtml.querySelector('#xp').textContent,
      xhtml instanceof HTMLDocument].join(',');
    const svg = p.parseFromString(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">'
      + '<circle cx="5" cy="5" r="4"/><foreignObject/></svg>', 'image/svg+xml');
    o.svg = [svg.contentType, svg.documentElement.tagName,
      svg.documentElement.namespaceURI,
      svg.documentElement instanceof SVGElement,
      svg.querySelector('circle').tagName,
      svg.querySelector('foreignObject').tagName].join(',');
    const ok = o.xhtml === 'application/xhtml+xml,html,http://www.w3.org/1999/xhtml,body,hi,false'
      && o.svg === 'image/svg+xml,svg,http://www.w3.org/2000/svg,true,circle,foreignObject';
    return { ok, o };
  }));

  await runCheck('7 XMLSerializer roundtrip', async () => ev(() => {
    const o = {};
    const p = new DOMParser();
    const src = '<Root xmlns="urn:d" xmlns:p="urn:p">'
      + '<Child a="1&amp;2">t&lt;x</Child><p:Leaf><![CDATA[raw <>&]]></p:Leaf>'
      + '<link href="x"/><empty/></Root>';
    const doc = p.parseFromString(src, 'text/xml');
    const ser = new XMLSerializer();
    o.instance = [ser instanceof XMLSerializer,
      Object.prototype.toString.call(ser)].join(',');
    const out = ser.serializeToString(doc);
    o.serialized = out;
    const reparsed = p.parseFromString(out, 'text/xml');
    const root = reparsed.documentElement;
    o.roundtrip = [root.localName, root.namespaceURI,
      root.children[0].getAttribute('a'), root.children[0].textContent,
      root.children[1].firstChild.data,
      root.children[2].localName, root.children[3].localName].join(',');
    const html = p.parseFromString('<!doctype html><body><p>hi</p></body>', 'text/html');
    o.htmlSer = ser.serializeToString(html).includes('<p>hi</p>');
    const ok = o.instance === 'true,[object XMLSerializer]'
      && out.includes('xmlns="urn:d"') && out.includes('xmlns:p="urn:p"')
      && out.includes('<![CDATA[raw <>&]]>')
      && out.includes('a="1&amp;2"') && out.includes('t&lt;x')
      && out.includes('</link>')
      && o.roundtrip === 'Root,urn:d,1&2,t<x,raw <>&,link,empty'
      && o.htmlSer === true;
    return { ok, o };
  }));

  await runCheck('8 M242 instanceof regression + worker absence', async () => ev(async () => {
    const o = {};
    const el = document.createElement('div');
    o.chain = [el instanceof EventTarget, el instanceof Node,
      el instanceof Element, el instanceof HTMLElement,
      document instanceof HTMLDocument,
      getComputedStyle(el) instanceof CSSStyleDeclaration,
      el.classList instanceof DOMTokenList,
      el.attributes instanceof NamedNodeMap].join(',');
    const plain = new Document();
    o.plainDoc = [plain instanceof Document, plain instanceof HTMLDocument,
      plain.contentType, String(plain.defaultView), String(plain.location),
      plain.compatMode].join(',');
    o.worker = await new Promise(resolve => {
      let w;
      try { w = new Worker('/w243.js'); } catch (e) { resolve('ctor:' + e.name); return; }
      const timer = setTimeout(() => resolve('timeout'), 5000);
      w.onmessage = e => { clearTimeout(timer); w.terminate(); resolve(e.data); };
      w.onerror = () => { clearTimeout(timer); resolve('worker-error'); };
      w.postMessage('go');
    });
    const ok = o.chain === 'true,true,true,true,true,true,true,true'
      && o.plainDoc === 'true,false,application/xml,null,null,CSS1Compat'
      && o.worker.startsWith('domparser:undefined');
    return { ok, o };
  }));
} catch (e) { console.error('[m243] FATAL ' + String(e?.stack ?? e)); code = 1; }
finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: code === 0 && passed === results.length && results.length === 8, passed, failed: results.length - passed }));
  try { await browser?.close(); } catch {}
  proc.kill('SIGKILL'); srv.close();
  process.exit(code === 0 && passed === 8 ? 0 : 1);
}
