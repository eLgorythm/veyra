// Gate M246 (Puppeteer BiDi): Document/Element batch remainder +
// responseXML. 1 Document batch, 2 Element/Node batch,
// 3 NS family, 4 outerText, 5 execCommand honesty,
// 6 responseXML, 7 fonts check, 8 old surface.
// Twin: playwright-m246-document-batch.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><head><style>
@font-face { font-family: GateFace246; src: url(gate.woff2); }
</style></head><body>
<p id="host">HelloGateWorld</p>
<input name="field246"><input name="field246">
<div id="tree246"><span id="tree-a"></span><span id="tree-b"></span></div>
<div id="pop246" popover>pop</div>
<div id="outer246">OuterText246</div>
<div id="edit246" contenteditable="true">EditMe246</div>
<script id="script246">window.__cs = document.currentScript && document.currentScript.id;</script>
</body>`;
const srv = http.createServer((req, res) => {
  const noStore = { 'cache-control': 'no-store' };
  if (req.url === '/data.xml' || req.url === '/data.txt') {
    res.writeHead(200, { 'content-type': req.url.endsWith('.xml') ? 'text/xml' : 'text/plain', ...noStore });
    res.end('<p:root xmlns:p="urn:x"><p:child>hi</p:child></p:root>');
  } else if (req.url === '/bad.xml') {
    res.writeHead(200, { 'content-type': 'text/xml', ...noStore });
    res.end('<root><unclosed></root>');
  } else if (req.url === '/page.html') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end('<!doctype html><title>Html246</title><body>x</body>');
  } else {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end(pageHtml);
  }
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m246] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 Document batch', async () => ev(async () => {
    const o = {};
    o.domain = document.domain;
    o.lastModified = /^\d{2}\/\d{2}\/\d{4} \d{2}:\d{2}:\d{2}$/.test(document.lastModified);
    o.currentScript = [String(document.currentScript), window.__cs].join(',');
    document.designMode = 'on'; o.designOn = document.designMode;
    document.designMode = 'off'; o.designOff = document.designMode;
    document.dir = 'rtl'; o.dir = [document.dir, document.documentElement.getAttribute('dir')].join(',');
    document.dir = '';
    const impl = document.implementation;
    o.impl = [impl instanceof DOMImplementation, impl === document.implementation,
      impl.hasFeature('XML', '1.0'), impl.hasFeature() ].join(',');
    const dt = impl.createDocumentType('html', '-//W3C//DTD', 'http://x');
    o.doctype = [dt instanceof DocumentType, dt.name, dt.publicId, dt.systemId].join(',');
    const xmlDoc = impl.createDocument('urn:x', 'p:root', dt);
    o.createDoc = [xmlDoc instanceof Document, xmlDoc.documentElement.tagName,
      xmlDoc.documentElement.namespaceURI, xmlDoc.doctype.name].join(',');
    const htmlDoc = impl.createHTMLDocument('T246');
    o.createHtml = [htmlDoc instanceof HTMLDocument, htmlDoc.title,
      htmlDoc.contentType, !!htmlDoc.body].join(',');
    o.full = [String(document.fullscreenElement), String(document.pointerLockElement),
      String(document.pictureInPictureElement)].join(',');
    await document.exitFullscreen(); await document.exitPointerLock();
    await document.exitPictureInPicture();
    const named = document.getElementsByName('field246');
    o.named = [named instanceof NodeList, named.length].join(',');
    const extra = document.createElement('input'); extra.name = 'field246';
    document.body.appendChild(extra);
    o.namedLive = named.length; extra.remove();
    o.createEvent = [document.createEvent('MouseEvents') instanceof MouseEvent,
      document.createEvent('HTMLEvents') instanceof Event,
      document.createEvent('KeyboardEvent') instanceof KeyboardEvent].join(',');
    try { document.createEvent('NopeEvent'); o.badEvent = 'no-throw'; }
    catch (e) { o.badEvent = e.name; }
    const it = document.createNodeIterator(document.getElementById('tree246'), NodeFilter.SHOW_ELEMENT);
    const walked = []; let n; while ((n = it.nextNode())) walked.push(n.id);
    o.iterator = [it instanceof NodeIterator, walked.join(','), String(it.nextNode()),
      it.previousNode().id, it.pointerBeforeReferenceNode].join(',');
    const attr = document.createAttribute('data-x246'); attr.value = 'v1';
    o.createAttr = [attr instanceof Attr, attr.name, String(attr.ownerElement), attr.value].join(',');
    const p = document.getElementById('host');
    const rect = p.getBoundingClientRect();
    const caret = document.caretRangeFromPoint(rect.left + 2, rect.top + 2);
    o.caret = [caret instanceof Range, caret.collapsed].join(',');
    o.all = 'all' in document;
    const ok = o.domain === '127.0.0.1' && o.lastModified
      && o.currentScript === 'null,script246'
      && o.designOn === 'on' && o.designOff === 'off'
      && o.dir === 'rtl,rtl'
      && o.impl === 'true,true,true,true'
      && o.doctype === 'true,html,-//W3C//DTD,http://x'
      && o.createDoc === 'true,p:root,urn:x,html'
      && o.createHtml === 'true,T246,text/html,true'
      && o.full === 'null,null,null'
      && o.named === 'true,2' && o.namedLive === 3
      && o.createEvent === 'true,true,true' && o.badEvent === 'NotSupportedError'
      && o.iterator === 'true,tree246,tree-a,tree-b,null,tree-b,true'
      && o.createAttr === 'true,data-x246,null,v1'
      && o.caret === 'true,true' && o.all === false;
    return { ok, o };
  }));

  await runCheck('2 Element/Node batch', async () => ev(() => {
    const o = {};
    const el = document.getElementById('host');
    o.has = [el.hasAttributes(), el.hasChildNodes(),
      document.createElement('div').hasAttributes(),
      document.createElement('div').hasChildNodes()].join(',');
    const a = el.getAttributeNode('id');
    o.attrNode = [a instanceof Attr, a.name, a.value, a.ownerElement === el,
      String(el.getAttributeNode('nope'))].join(',');
    const fresh = document.createAttribute('data-y246'); fresh.value = 'vy';
    o.setAttrNode = [String(el.setAttributeNode(fresh)), el.getAttribute('data-y246'),
      fresh.ownerElement === el].join(',');
    const removed = el.removeAttributeNode(fresh);
    o.removeAttrNode = [removed === fresh, el.hasAttribute('data-y246'),
      String(fresh.ownerElement), fresh.value].join(',');
    try { el.removeAttributeNode(fresh); o.badRemove = 'no-throw'; }
    catch (e) { o.badRemove = e.name; }
    el.slot = 's246'; el.setAttribute('part', 'alpha beta');
    o.slotPart = [el.slot, el.part instanceof DOMTokenList, el.part.length,
      el.part.contains('beta'), el.part.value].join(',');
    const pop = document.getElementById('pop246');
    const events = [];
    pop.addEventListener('beforetoggle', e => events.push('before:' + e.oldState + '>' + e.newState));
    pop.addEventListener('toggle', e => events.push('toggle:' + e.oldState + '>' + e.newState));
    o.popReflect = pop.popover;
    pop.showPopover();
    o.popShown = events.join(' ');
    try { pop.showPopover(); o.popDouble = 'no-throw'; } catch (e) { o.popDouble = e.name; }
    o.popToggle = pop.togglePopover();
    o.popHidden = events.join(' ');
    pop.popover = null;
    o.popNull = String(pop.popover);
    try { el.classList.supports('x'); o.supports = 'no-throw'; }
    catch (e) { o.supports = e.name; }
    const link = document.createElement('form'); link.rel = 'noopener';
    o.relSupports = [link.relList.supports('noopener'), link.relList.supports('bogus246')].join(',');
    const ok = o.has === 'true,true,false,false'
      && o.attrNode === 'true,id,host,true,null'
      && o.setAttrNode === 'null,vy,true'
      && o.removeAttrNode === 'true,false,null,vy'
      && o.badRemove === 'NotFoundError'
      && o.slotPart === 's246,true,2,true,alpha beta'
      && o.popReflect === 'auto'
      && o.popShown === 'before:closed>open toggle:closed>open'
      && o.popDouble === 'InvalidStateError'
      && o.popToggle === false
      && o.popHidden === 'before:closed>open toggle:closed>open before:open>closed toggle:open>closed'
      && o.popNull === 'null' && o.supports === 'TypeError'
      && o.relSupports === 'true,false';
    return { ok, o };
  }));

  await runCheck('3 NS family', async () => ev(() => {
    const o = {};
    const el = document.createElement('div');
    el.setAttributeNS('urn:x', 'p:foo', '1');
    o.get = [el.getAttributeNS('urn:x', 'foo'), el.getAttribute('p:foo'),
      el.hasAttributeNS('urn:x', 'foo'), el.hasAttributeNS(null, 'foo'),
      String(el.getAttributeNS('urn:y', 'foo'))].join(',');
    const a = el.getAttributeNodeNS('urn:x', 'foo');
    o.attrNs = [a.name, a.localName, a.prefix, a.namespaceURI, a.value,
      el.attributes.getNamedItemNS('urn:x', 'foo') === a].join(',');
    el.setAttributeNS('urn:x', 'q:foo', '2');
    o.replace = [el.attributes.length, el.getAttributeNS('urn:x', 'foo'),
      el.getAttribute('q:foo'), String(el.getAttribute('p:foo'))].join(',');
    const host = document.createElementNS('urn:d', 'host');
    host.setAttribute('xmlns:p', 'urn:x');
    host.setAttribute('xmlns', 'urn:d');
    host.appendChild(document.createElementNS('urn:x', 'p:item'));
    host.appendChild(document.createElementNS('urn:x', 'p:item'));
    document.body.appendChild(host);
    const byNs = host.getElementsByTagNameNS('urn:x', 'item');
    const byAny = document.getElementsByTagNameNS('*', 'item');
    o.byTagNs = [byNs instanceof HTMLCollection, byNs.length, byAny.length].join(',');
    o.lookup = [host.lookupNamespaceURI('p'), host.lookupNamespaceURI(null),
      host.lookupPrefix('urn:x'), host.isDefaultNamespace('urn:d'),
      host.isDefaultNamespace('urn:x'), host.lookupNamespaceURI('xml')].join(',');
    el.removeAttributeNS('urn:x', 'foo');
    o.removed = [el.hasAttributeNS('urn:x', 'foo'), el.attributes.length].join(',');
    const map = el.attributes;
    el.setAttributeNS('urn:z', 'z:bar', '9');
    o.mapRemove = map.removeNamedItemNS('urn:z', 'bar').name;
    try { map.removeNamedItemNS('urn:z', 'bar'); o.mapBad = 'no-throw'; }
    catch (e) { o.mapBad = e.name; }
    try { document.createElementNS(null, 'p:bad'); o.badNs = 'no-throw'; }
    catch (e) { o.badNs = e.name; }
    const ok = o.get === '1,1,true,false,null'
      && o.attrNs === 'p:foo,foo,p,urn:x,1,true'
      && o.replace === '1,2,2,null'
      && o.byTagNs === 'true,2,2'
      && o.lookup === 'urn:x,urn:d,p,true,false,http://www.w3.org/XML/1998/namespace'
      && o.removed === 'false,0' && o.mapRemove === 'z:bar'
      && o.mapBad === 'NotFoundError' && o.badNs === 'NamespaceError';
    return { ok, o };
  }));

  await runCheck('4 outerText', async () => ev(() => {
    const o = {};
    const el = document.getElementById('outer246');
    o.get = el.outerText;
    el.outerText = 'line1\nline2';
    o.after = [document.getElementById('outer246') === null,
      document.body.textContent.includes('line1'),
      document.body.querySelectorAll('br').length >= 1].join(',');
    const ok = o.get.includes('OuterText246') && o.after === 'true,true,true';
    return { ok, o };
  }));

  await runCheck('5 execCommand honesty', async () => ev(() => {
    const o = {};
    const ed = document.getElementById('edit246');
    ed.focus();
    const sel = getSelection();
    const range = document.createRange();
    range.selectNodeContents(ed);
    sel.removeAllRanges(); sel.addRange(range);
    o.supported = [document.queryCommandSupported('bold'),
      document.queryCommandSupported('undo'),
      document.queryCommandEnabled('bold'),
      document.queryCommandState('bold')].join(',');
    o.bold = document.execCommand('bold');
    o.afterBold = [ed.innerHTML.includes('<b>'), document.queryCommandState('bold')].join(',');
    o.bogus = document.execCommand('frobnicate246');
    const range2 = document.createRange();
    range2.selectNodeContents(ed);
    sel.removeAllRanges(); sel.addRange(range2);
    o.copy = document.execCommand('copy');
    o.insert = document.execCommand('insertText', false, 'Inserted246');
    o.afterInsert = ed.textContent;
    o.selectAll = document.execCommand('selectAll');
    o.selected = getSelection().toString().length > 0;
    const ok = o.supported === 'true,false,true,false'
      && o.bold === true && o.afterBold === 'true,true'
      && o.bogus === false && o.copy === true && o.insert === true
      && o.afterInsert === 'Inserted246'
      && o.selectAll === true && o.selected === true;
    return { ok, o };
  }));

  await runCheck('6 responseXML XML + failure + HTML + override', async () => ev(async () => {
    const o = {};
    const fetchXhr = (url, override) => new Promise(resolve => {
      const xhr = new XMLHttpRequest();
      xhr.open('GET', url);
      if (override) xhr.overrideMimeType(override);
      xhr.onload = () => resolve(xhr);
      xhr.onerror = () => resolve(xhr);
      xhr.send();
    });
    const xml = await fetchXhr('/data.xml');
    o.xml = [xml.responseXML instanceof Document,
      xml.responseXML.documentElement.tagName,
      xml.responseXML.documentElement.namespaceURI,
      xml.responseXML.contentType,
      xml.responseXML === xml.responseXML].join(',');
    const bad = await fetchXhr('/bad.xml');
    o.bad = String(bad.responseXML);
    const html = await fetchXhr('/page.html');
    o.html = [html.responseXML instanceof HTMLDocument,
      html.responseXML.title].join(',');
    const overridden = await fetchXhr('/data.txt', 'text/xml');
    o.override = overridden.responseXML?.documentElement?.tagName;
    const plain = await fetchXhr('/data.txt');
    o.plain = String(plain.responseXML);
    const ok = o.xml === 'true,p:root,urn:x,text/xml,true'
      && o.bad === 'null'
      && o.html === 'true,Html246'
      && o.override === 'p:root' && o.plain === 'null';
    return { ok, o };
  }));

  await runCheck('7 fonts check', async () => ev(async () => {
    const o = {};
    o.shape = [document.fonts instanceof FontFaceSet,
      document.fonts instanceof EventTarget,
      document.fonts === document.fonts,
      document.fonts.status].join(',');
    o.check = [document.fonts.check('16px serif'),
      document.fonts.check('16px "NoSuchFont246"'),
      document.fonts.check('italic bold 12px monospace')].join(',');
    o.size = document.fonts.size;
    const faces = [...document.fonts].map(f => f.family + ':' + f.status + ':' + (f instanceof FontFace));
    o.faces = faces.join(' ');
    const ready = await document.fonts.ready;
    o.ready = ready === document.fonts;
    const added = new FontFace('Added246', 'url(x.woff2)');
    document.fonts.add(added);
    o.added = [document.fonts.has(added), document.fonts.size,
      document.fonts.delete(added), document.fonts.size].join(',');
    try { new FontFaceSet(); o.illegal = 'no-throw'; } catch (e) { o.illegal = e.name; }
    const ok = o.shape === 'true,true,true,loaded'
      && o.check === 'true,false,true'
      && o.size >= 1 && o.faces.includes('GateFace246:unloaded:true')
      && o.ready === true
      && o.added === 'true,' + (o.size + 1) + ',true,' + o.size
      && o.illegal === 'TypeError';
    return { ok, o };
  }));

  await runCheck('8 old surface intact', async () => ev(() => {
    const o = {};
    const el = document.getElementById('host');
    o.chain = [el instanceof Element, el instanceof HTMLElement,
      document instanceof HTMLDocument,
      getComputedStyle(el) instanceof CSSStyleDeclaration,
      el.classList instanceof DOMTokenList,
      el.attributes instanceof NamedNodeMap,
      new DOMParser().parseFromString('<x/>', 'text/xml').documentElement.tagName].join(',');
    o.known = [typeof fetch, typeof MutationObserver, typeof customElements].join(',');
    const ok = o.chain === 'true,true,true,true,true,true,x'
      && o.known === 'function,function,undefined';
    return { ok, o };
  }));
} catch (e) { console.error('[m246] FATAL ' + String(e?.stack ?? e)); code = 1; }
finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: code === 0 && passed === results.length && results.length === 8, passed, failed: results.length - passed }));
  try { await browser?.close(); } catch {}
  proc.kill('SIGKILL'); srv.close();
  process.exit(code === 0 && passed === 8 ? 0 : 1);
}
