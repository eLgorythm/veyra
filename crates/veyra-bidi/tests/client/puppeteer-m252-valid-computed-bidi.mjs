// Gate M252 (Puppeteer BiDi): autonomous custom elements Tier 1.
// Twin: playwright-m251-custom-elements.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><style>
  #req:invalid { color: #ff0000; }
  #req:valid { color: #008000; }
  #styled { display: flex; flex-direction: row; justify-content: center;
    margin: 1px 2px; border-width: 3px; grid-template-columns: 1fr 2fr;
    --Brand: rgb(1, 2, 3); }
</style><body>
<form id="f"><fieldset id="fs">
  <input id="req" required placeholder="name">
  <input id="dis" required disabled>
</fieldset></form>
<input id="em" type="email">
<input id="pat" pattern="[0-9]+">
<input id="num" type="number" min="1" max="10">
<input id="cb" type="checkbox" required>
<input id="cb2" type="checkbox" checked>
<input id="r1" type="radio" name="g" required>
<input id="r2" type="radio" name="g">
<select id="sel" required><option value="">pick</option><option value="b">B</option></select>
<input id="cu">
<input id="ro" readonly value="v">
<progress id="prog"></progress>
<div id="plain">x</div>
<div id="styled"></div>
</body>`;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m252] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);


  await runCheck('1 :invalid/:valid + computed restyle on value set', async () => ev(() => {
    const o = {};
    const i = document.querySelector('#req');
    o.initial = [i.matches(':invalid'), i.matches(':valid'),
      getComputedStyle(i).color].join(',');
    i.value = 'x';
    o.after = [i.matches(':invalid'), i.matches(':valid'),
      getComputedStyle(i).color].join(',');
    i.value = '';
    o.cleared = [i.matches(':invalid'), getComputedStyle(i).color].join(',');
    o.agree = i.checkValidity() === i.matches(':valid');
    const ok = o.initial === 'true,false,#ff0000'
      && o.after === 'false,true,#008000'
      && o.cleared === 'true,#ff0000' && o.agree === true;
    return { ok, o };
  }));

  await runCheck('2 form/fieldset aggregation + barred', async () => ev(() => {
    const o = {};
    const f = document.querySelector('#f');
    const fs = document.querySelector('#fs');
    const dis = document.querySelector('#dis');
    o.before = [f.matches(':invalid'), fs.matches(':invalid'),
      dis.matches(':invalid'), dis.matches(':valid')].join(',');
    document.querySelector('#req').value = 'y';
    o.after = [f.matches(':valid'), fs.matches(':valid')].join(',');
    document.querySelector('#req').value = '';
    const ok = o.before === 'true,true,false,false' && o.after === 'true,true';
    return { ok, o };
  }));

  await runCheck('3 email/pattern/number constraints agree', async () => ev(() => {
    const o = {};
    const em = document.querySelector('#em');
    em.value = 'nope';
    o.emailBad = [em.matches(':invalid'), em.validity.typeMismatch].join(',');
    em.value = 'a@b.co';
    o.emailOk = em.matches(':valid');
    const pat = document.querySelector('#pat');
    pat.value = 'abc';
    o.patBad = [pat.matches(':invalid'), pat.validity.patternMismatch].join(',');
    pat.value = '123';
    o.patOk = pat.matches(':valid');
    const num = document.querySelector('#num');
    num.value = '20';
    o.numBad = [num.matches(':invalid'), num.validity.rangeOverflow].join(',');
    num.value = '5';
    o.numOk = num.matches(':valid');
    const ok = o.emailBad === 'true,true' && o.emailOk === true
      && o.patBad === 'true,true' && o.patOk === true
      && o.numBad === 'true,true' && o.numOk === true;
    return { ok, o };
  }));

  await runCheck('4 checkbox/radio/select/custom validity', async () => ev(() => {
    const o = {};
    const cb = document.querySelector('#cb');
    o.cbBefore = cb.matches(':invalid');
    cb.checked = true;
    o.cbAfter = cb.matches(':valid');
    const r1 = document.querySelector('#r1');
    const r2 = document.querySelector('#r2');
    o.radioBefore = [r1.matches(':invalid'), r2.matches(':invalid')].join(',');
    r2.checked = true;
    o.radioAfter = [r1.matches(':valid'), r2.matches(':valid')].join(',');
    const sel = document.querySelector('#sel');
    o.selBefore = sel.matches(':invalid');
    sel.value = 'b';
    o.selAfter = sel.matches(':valid');
    const cu = document.querySelector('#cu');
    cu.setCustomValidity('no');
    o.customBad = cu.matches(':invalid');
    cu.setCustomValidity('');
    o.customOk = cu.matches(':valid');
    const ok = o.cbBefore === true && o.cbAfter === true
      && o.radioBefore === 'true,true' && o.radioAfter === 'true,true'
      && o.selBefore === true && o.selAfter === true
      && o.customBad === true && o.customOk === true;
    return { ok, o };
  }));

  await runCheck('5 sibling pseudos', async () => ev(() => {
    const o = {};
    const req = document.querySelector('#req');
    const opt = document.querySelector('#cu');
    o.reqOpt = [req.matches(':required'), req.matches(':optional'),
      opt.matches(':optional'), opt.matches(':required')].join(',');
    const ro = document.querySelector('#ro');
    const div = document.querySelector('#plain');
    o.roRw = [ro.matches(':read-only'), ro.matches(':read-write'),
      req.matches(':read-write'), div.matches(':read-only')].join(',');
    o.placeholder = [req.matches(':placeholder-shown')];
    req.value = 'z';
    o.placeholder.push(req.matches(':placeholder-shown'));
    req.value = '';
    const cb = document.querySelector('#cb2');
    o.defInd = [cb.matches(':default'), cb.matches(':indeterminate')].join(',');
    cb.indeterminate = true;
    o.indAfter = cb.matches(':indeterminate');
    const prog = document.querySelector('#prog');
    o.progInd = prog.matches(':indeterminate');
    const ok = o.reqOpt === 'true,false,true,false'
      && o.roRw === 'true,false,true,true'
      && o.placeholder.join(',') === 'true,false'
      && o.defInd === 'true,false' && o.indAfter === true && o.progInd === true;
    return { ok, o };
  }));

  await runCheck('6 :user-invalid after typing + submit attempt', async () => ev(() => {
    const o = {};
    const i = document.querySelector('#req');
    o.before = [i.matches(':user-invalid'), i.matches(':user-valid')].join(',');
    i.value = 'x';
    o.programmatic = [i.matches(':user-valid'), i.matches(':valid')].join(',');
    i.value = '';
    const f = document.querySelector('#f');
    f.requestSubmit();
    o.afterSubmit = i.matches(':user-invalid');
    const ok = o.before === 'false,false'
      && o.programmatic === 'false,true' && o.afterSubmit === true;
    return { ok, o };
  }));

  await runCheck('7 getComputedStyle completion', async () => ev(() => {
    const o = {};
    const el = document.querySelector('#styled');
    const cs = getComputedStyle(el);
    o.length = cs.length;
    o.flex = [cs.flexDirection, cs.justifyContent, cs.getPropertyValue('flex-direction')].join(',');
    o.margin = [cs.marginTop, cs.margin, cs.getPropertyValue('margin')].join('|');
    o.custom = [cs.getPropertyValue('--Brand'), cs.getPropertyValue('--brand')].join('|');
    o.itemHasCustom = (() => {
      for (let k = 0; k < cs.length; k++) if (cs.item(k) === '--Brand') return true;
      return false;
    })();
    o.cssTextCustom = cs.cssText.includes('--Brand:');
    o.grid = cs.gridTemplateColumns;
    o.border = [cs.borderTopWidth, cs.borderWidth].join(',');
    o.priority = cs.getPropertyPriority('color');
    const ok = o.length >= 89 && o.flex === 'row,center,row'
      && o.margin === '1px|1px 2px|1px 2px'
      && o.custom === '#010203|' && o.itemHasCustom === true
      && o.cssTextCustom === true && o.grid !== ''
      && o.border === '3px,3px' && o.priority === '';
    return { ok, o };
  }));

  await runCheck('8 pseudo arg + attribute restyle + old surface', async () => ev(() => {
    const o = {};
    const el = document.querySelector('#styled');
    o.before = getComputedStyle(el, '::before').length;
    try { getComputedStyle(el, '::nonsense'); o.badPseudo = 'no-throw'; }
    catch (e) { o.badPseudo = e.name; }
    const i = document.querySelector('#req');
    i.removeAttribute('required');
    o.attrOff = [i.matches(':valid'), i.matches(':optional')].join(',');
    i.setAttribute('required', '');
    o.attrOn = i.matches(':invalid');
    o.old = [typeof customElements, document.title,
      getComputedStyle(el).display].join(',');
    // M265: gCS 88 -> 102; M266: 102 -> 105 (+3 anchor props)
    const ok = o.before === 105 && o.badPseudo === 'SyntaxError'
      && o.attrOff === 'true,true' && o.attrOn === true
      && o.old === 'object,Gate,flex';
    return { ok, o };
  }));
} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m252] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
