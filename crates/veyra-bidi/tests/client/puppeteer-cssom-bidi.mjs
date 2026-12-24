// Gate M239 (Puppeteer BiDi): live CSSOM Tier 1 — styleSheets/cssRules
// identity, insertRule/deleteRule ED errors, constructable sheets,
// adoptedStyleSheets, MediaList, declaration, cross-origin SecurityError.
// Twin: playwright-cssom.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
let neverHits = 0;
const srv2 = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'no-store' });
  res.end('em { color: #0a0b0c; }');
});
await new Promise(r => srv2.listen(0, '127.0.0.1', r));
const crossOrigin = `http://127.0.0.1:${srv2.address().port}`;
const pageHtml = `<!doctype html><title>Gate</title><head>
<style id="s1">p { color: #ff0000; } @media screen { div { color: #0000ff; } }</style>
<link rel="stylesheet" href="/sheet.css">
<link rel="stylesheet" href="${crossOrigin}/x.css">
</head><body><p id="p">x</p><b id="b">b</b><em id="em">e</em><span id="sp">s</span><div id="host1"></div><div id="host2"></div></body>`;
const srv = http.createServer((req, res) => {
  if (req.url === '/never.css') { neverHits++; res.writeHead(200, { 'content-type': 'text/css' }); res.end('p { color: #123123; }'); return; }
  if (req.url === '/sheet.css') { res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'no-store' }); res.end('@import "imp.css"; b { color: #010203; }'); return; }
  if (req.url === '/imp.css') { res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'no-store' }); res.end('span { color: #040506; }'); return; }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end(pageHtml);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m239] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(600);
  const ev = (fn, arg) => page.evaluate(fn, arg);
  const color = id => ev(i => getComputedStyle(document.getElementById(i)).getPropertyValue('color'), id);

  await runCheck('1 live identity + insert/delete computed + dynamic style', async () => {
    const r = await ev(() => {
      const sheet = document.styleSheets[0];
      const identity = document.styleSheets === document.styleSheets
        && sheet === document.getElementById('s1').sheet
        && sheet.cssRules === sheet.cssRules
        && sheet.cssRules[0] === sheet.cssRules.item(0)
        && sheet instanceof CSSStyleSheet && sheet.cssRules[0] instanceof CSSStyleRule
        && sheet.cssRules[1] instanceof CSSMediaRule
        && sheet.cssRules[1].cssRules[0].parentRule === sheet.cssRules[1];
      const before = sheet.cssRules[0];
      sheet.insertRule('p { color: #00ff00; }', 2);
      const inserted = sheet.cssRules[2];
      window.__inserted = inserted;
      return { identity, sameFirst: sheet.cssRules[0] === before, len: sheet.cssRules.length };
    });
    const green = await color('p');
    const r2 = await ev(() => {
      const sheet = document.styleSheets[0];
      sheet.deleteRule(2);
      const el = document.createElement('style');
      el.textContent = 'b { color: #070809; }';
      document.head.appendChild(el);
      window.__dyn = el;
      return { parentNull: window.__inserted.parentStyleSheet === null, sheets: document.styleSheets.length };
    });
    const back = await color('p');
    const dyn = await color('b');
    const r3 = await ev(() => { window.__dyn.remove(); return document.styleSheets.length; });
    return { ok: r.identity && r.sameFirst && r.len === 3 && green === '#00ff00' && r2.parentNull && r2.sheets === 4 && back === '#ff0000' && dyn === '#070809' && r3 === 3, r, green, r2, back, dyn, r3 };
  });

  await runCheck('2 insert/delete ED error taxonomy + order', async () => {
    const r = await ev(() => {
      const sheet = document.styleSheets[0];
      const media = sheet.cssRules[1];
      const name = fn => { try { fn(); return 'none'; } catch (e) { return e.name; } };
      return {
        two: name(() => sheet.insertRule('a {} b {}', 0)),
        charset: name(() => sheet.insertRule('@charset "utf-8";', 0)),
        parseFirst: name(() => sheet.insertRule('!!! {', 99)),
        index: name(() => sheet.insertRule('a { color: red; }', 99)),
        lateImport: name(() => sheet.insertRule('@import "x.css";', 2)),
        namespace: name(() => sheet.insertRule('@namespace url("urn:x");', 0)),
        delIndex: name(() => sheet.deleteRule(99)),
        groupIndexFirst: name(() => media.insertRule('!!! {', 99)),
        groupImport: name(() => media.insertRule('@import "x.css";', 0)),
      };
    });
    return { ok: r.two === 'SyntaxError' && r.charset === 'SyntaxError' && r.parseFirst === 'SyntaxError' && r.index === 'IndexSizeError' && r.lateImport === 'HierarchyRequestError' && r.namespace === 'InvalidStateError' && r.delIndex === 'IndexSizeError' && r.groupIndexFirst === 'IndexSizeError' && r.groupImport === 'HierarchyRequestError', r };
  });

  await runCheck('3 external same-origin cssRules + cross-origin SecurityError', async () => {
    const before = await color('b');
    const em = await color('em');
    const sp = await color('sp');
    const r = await ev(() => {
      const same = document.styleSheets[1];
      const cross = document.styleSheets[2];
      const name = fn => { try { fn(); return 'none'; } catch (e) { return e.name; } };
      const imp = same.cssRules[0];
      const out = {
        sheets: document.styleSheets.length,
        sameRules: same.cssRules.length,
        impType: imp.type, impHref: imp.href,
        child: !!(imp.styleSheet && imp.styleSheet.cssRules.length >= 1),
        childParent: imp.styleSheet ? imp.styleSheet.ownerRule === imp : false,
        crossRules: name(() => cross.cssRules),
        crossInsert: name(() => cross.insertRule('em { color: red; }', 0)),
      };
      same.insertRule('b { color: #090909; }', same.cssRules.length);
      return out;
    });
    const after = await color('b');
    return { ok: before === '#010203' && em === '#0a0b0c' && sp === '#040506' && r.sheets === 3 && r.sameRules === 2 && r.impType === 3 && r.child && r.childParent && r.crossRules === 'SecurityError' && r.crossInsert === 'SecurityError' && after === '#090909', before, em, sp, r, after };
  });

  await runCheck('4 constructable replaceSync drops @import, replace promise', async () => {
    const r = await ev(async () => {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync('@import "/never.css"; p { color: #111111; }');
      const name = fn => { try { fn(); return 'none'; } catch (e) { return e.name; } };
      const insertImport = name(() => sheet.insertRule('@import "y.css";', 0));
      const replaced = await sheet.replace('p { color: #222222; }');
      let rejectName = 'none';
      try { await document.styleSheets[0].replace('p {}'); } catch (e) { rejectName = e.name; }
      const syncName = name(() => document.styleSheets[0].replaceSync('p {}'));
      const baseName = name(() => new CSSStyleSheet({ baseURL: 'https://test:test/' }));
      return { rules: sheet.cssRules.length, insertImport, same: replaced === sheet, rejectName, syncName, baseName, owner: sheet.ownerNode };
    });
    await sleep(300);
    return { ok: r.rules === 1 && r.insertImport === 'SyntaxError' && r.same && r.rejectName === 'NotAllowedError' && r.syncName === 'NotAllowedError' && r.baseName === 'NotAllowedError' && r.owner === null && neverHits === 0, r, neverHits };
  });

  await runCheck('5 Lit pattern shared sheet two shadow roots', async () => {
    await ev(() => {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync('span { color: #101010; }');
      window.__shared = sheet;
      for (const id of ['host1', 'host2']) {
        const root = document.getElementById(id).attachShadow({ mode: 'open' });
        root.innerHTML = '<span>x</span>';
        root.adoptedStyleSheets = [sheet];
        window['__root_' + id] = root;
      }
    });
    const both = () => ev(() => [
      getComputedStyle(window.__root_host1.querySelector('span')).getPropertyValue('color'),
      getComputedStyle(window.__root_host2.querySelector('span')).getPropertyValue('color'),
    ]);
    const first = await both();
    await ev(() => { window.__shared.insertRule('span { color: #202020; }', 1); });
    const mutated = await both();
    await ev(() => { window.__root_host1.adoptedStyleSheets = []; });
    const detached = await both();
    return { ok: first.join() === '#101010,#101010' && mutated.join() === '#202020,#202020' && detached[0] !== '#202020' && detached[1] === '#202020', first, mutated, detached };
  });

  await runCheck('6 adopted cascade order + styleSheets excludes adopted', async () => {
    await ev(() => {
      const base = new CSSStyleSheet(); base.replaceSync('p { color: #303030; }');
      const over = new CSSStyleSheet(); over.replaceSync('p { color: #404040; }');
      window.__base = base; window.__over = over;
      document.adoptedStyleSheets = [base, over];
    });
    const over = await color('p');
    const sheetsLen = await ev(() => document.styleSheets.length);
    await ev(() => { document.adoptedStyleSheets = [window.__over, window.__base]; });
    const flipped = await color('p');
    await ev(() => { document.adoptedStyleSheets = []; });
    const restored = await color('p');
    return { ok: over === '#404040' && sheetsLen === 3 && flipped === '#303030' && restored === '#ff0000', over, sheetsLen, flipped, restored };
  });

  await runCheck('7 adopted validation + duplicates', async () => {
    const r = await ev(() => {
      const name = fn => { try { fn(); return 'none'; } catch (e) { return e.name; } };
      const sheet = new CSSStyleSheet(); sheet.replaceSync('p { color: #505050; }');
      window.__dup = sheet;
      const out = {
        nonConstructed: name(() => document.adoptedStyleSheets.push(document.styleSheets[0])),
        nonSheet: name(() => document.adoptedStyleSheets.push({})),
        sameList: document.adoptedStyleSheets === document.adoptedStyleSheets,
      };
      document.adoptedStyleSheets = [sheet, sheet];
      out.len = document.adoptedStyleSheets.length;
      return out;
    });
    const dup = await color('p');
    await ev(() => { document.adoptedStyleSheets.splice(0, 1); });
    const oneLeft = await color('p');
    await ev(() => { document.adoptedStyleSheets.splice(0, 1); });
    const gone = await color('p');
    return { ok: r.nonConstructed === 'NotAllowedError' && r.nonSheet === 'TypeError' && r.sameList && r.len === 2 && dup === '#505050' && oneLeft === '#505050' && gone === '#ff0000', r, dup, oneLeft, gone };
  });

  await runCheck('8 disabled + MediaList + declaration', async () => {
    const r = await ev(() => {
      const sheet = new CSSStyleSheet({ media: 'screen' });
      sheet.replaceSync('p { color: #606060; --X: #707070; --x: #808080; }');
      window.__decl = sheet;
      document.adoptedStyleSheets = [sheet];
      const style = sheet.cssRules[0].style;
      const out = {
        mediaText: sheet.media.mediaText,
        sameMedia: sheet.media === sheet.media,
        customX: style.getPropertyValue('--X'),
        customx: style.getPropertyValue('--x'),
        declInstance: style instanceof CSSStyleDeclaration,
      };
      style.setProperty('color', '#616161', 'important');
      out.priority = style.getPropertyPriority('color');
      style.setProperty('not-a-property', 'x');
      out.unsupported = style.getPropertyValue('not-a-property');
      return out;
    });
    const applied = await color('p');
    await ev(() => { window.__decl.disabled = true; });
    const disabled = await color('p');
    await ev(() => {
      const sheet = window.__decl;
      sheet.disabled = false;
      sheet.media.deleteMedium('screen');
      sheet.media.appendMedium('print');
    });
    const printMedia = await color('p');
    await ev(() => { document.adoptedStyleSheets = []; });
    return { ok: r.mediaText === 'screen' && r.sameMedia && r.customX === '#707070' && r.customx === '#808080' && r.declInstance && r.priority === 'important' && r.unsupported === '' && applied === '#616161' && disabled === '#ff0000' && printMedia === '#ff0000', r, applied, disabled, printMedia };
  });

  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length && results.length === 8, passed, failed: results.filter(r => !r.ok).map(r => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) { console.error('[m239] ' + e.message); code = 1; } finally { proc.kill(); srv.close(); srv2.close(); }
process.exit(code);
