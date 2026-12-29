// Gate M264 (Puppeteer BiDi): selector pseudo-classes.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = `<!doctype html><title>Gate</title><style>
.btn { background: rgb(10, 20, 30); width: 120px; height: 40px; }
.btn:hover { background: rgb(200, 0, 0); }
.btn:active { background: rgb(0, 200, 0); }
#wrap:focus-within { background: rgb(1, 2, 3); }
#fbtn:focus { outline-color: rgb(9, 9, 9); }
#fbtn:focus-visible { color: rgb(8, 8, 8); }
#tin:focus-visible { color: rgb(7, 7, 7); }
input:checked ~ label { color: rgb(50, 60, 70); }
button:disabled { color: rgb(11, 11, 11); }
button:enabled { border-color: rgb(12, 12, 12); }
:where(#spec) { color: rgb(1, 1, 1); }
.spec { color: rgb(2, 2, 2); }
:is(#spec2, .nope) { color: rgb(3, 3, 3); }
.spec2 { color: rgb(4, 4, 4); }
p:not(.a, .b) { color: rgb(5, 5, 5); }
#card:has(> .kid) { background: rgb(21, 22, 23); }
#sib:has(+ .next) { background: rgb(24, 25, 26); }
.forgive:is(.forgive, :bogus) { color: rgb(31, 32, 33); }
.badrule:not(:bogus) { color: rgb(99, 99, 99); }
.badrule { background: rgb(34, 35, 36); }
a:any-link { color: rgb(41, 42, 43); }
a:visited { color: rgb(98, 98, 98); }
#tgt:target { background: rgb(44, 45, 46); }
:lang(fr) { border-color: rgb(47, 48, 49); }
span:only-of-type { color: rgb(51, 52, 53); }
em:nth-last-of-type(1) { color: rgb(54, 55, 56); }
</style><body>
<button class="btn" id="hov">hover</button>
<div id="wrap"><button id="fbtn">focus</button><input id="tin" type="text"></div>
<input type="checkbox" id="cb"><label id="cblab">lab</label>
<button id="dis" disabled>dis</button>
<div id="spec" class="spec">s</div>
<div id="spec2" class="spec2">s2</div>
<p class="a">pa</p><p id="pc">pc</p>
<div id="card"><div class="kid">k</div></div>
<div id="sib">sib</div><div class="next">next</div>
<div class="forgive">f</div>
<div class="badrule">b</div>
<a id="lnk" href="/x">link</a>
<div id="tgt">target</div>
<div lang="fr-CA"><span id="frspan">fr</span></div>
<div><em>e1</em><em id="em2">e2</em></div>
<fieldset disabled id="fs"><legend><button id="legbtn">leg</button></legend><button id="fsbtn">fs</button></fieldset>
</body>`;
const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m264] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 base rule survives :hover sibling, matches/supports honest', async () => ev(() => {
    const hov = document.getElementById('hov');
    const bg = getComputedStyle(hov).backgroundColor;
    return { ok: bg === '#0a141e'
      && hov.matches(':enabled') && !hov.matches(':disabled')
      && document.querySelector(':checked') === null
      && CSS.supports('selector(:has(> .x))')
      && CSS.supports('selector(:hover)')
      && !CSS.supports('selector(:bogus)'),
      bg };
  }));
  await runCheck('2 focus/focus-within/focus-visible + blur clears', async () => ev(() => {
    const wrap = document.getElementById('wrap');
    const fbtn = document.getElementById('fbtn');
    const tin = document.getElementById('tin');
    fbtn.focus();
    const a = { focus: fbtn.matches(':focus'), within: wrap.matches(':focus-within'),
      visBtn: fbtn.matches(':focus-visible'),
      wrapBg: getComputedStyle(wrap).backgroundColor };
    tin.focus();
    const b = { visInput: tin.matches(':focus-visible'), btnFocus: fbtn.matches(':focus') };
    tin.blur();
    const c = { within: wrap.matches(':focus-within') };
    return { ok: a.focus && a.within && !a.visBtn && a.wrapBg === '#010203'
      && b.visInput && !b.btnFocus && !c.within, a, b, c };
  }));
  await runCheck('3 hover/active via mouse', async () => {
    const box = await ev(() => {
      const r = document.getElementById('hov').getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
    });
    await page.mouse.move(box.x, box.y);
    const hover = await ev(() => ({
      m: document.getElementById('hov').matches(':hover'),
      bg: getComputedStyle(document.getElementById('hov')).backgroundColor }));
    await page.mouse.down();
    const active = await ev(() => ({
      m: document.getElementById('hov').matches(':active'),
      bg: getComputedStyle(document.getElementById('hov')).backgroundColor }));
    await page.mouse.up();
    await page.mouse.move(700, 500);
    const after = await ev(() => ({
      hover: document.getElementById('hov').matches(':hover'),
      active: document.getElementById('hov').matches(':active'),
      bg: getComputedStyle(document.getElementById('hov')).backgroundColor }));
    return { ok: hover.m && hover.bg === '#c80000'
      && active.m && active.bg === '#00c800'
      && !after.hover && !after.active && after.bg === '#0a141e',
      hover, active, after };
  });
  await runCheck('4 specificity :where zero, :is max, :not list', async () => ev(() => {
    const spec = getComputedStyle(document.getElementById('spec')).color;
    const spec2 = getComputedStyle(document.getElementById('spec2')).color;
    const pc = getComputedStyle(document.getElementById('pc')).color;
    const pa = getComputedStyle(document.querySelector('p.a')).color;
    return { ok: spec === '#020202' && spec2 === '#030303'
      && pc === '#050505' && pa !== '#050505', spec, spec2, pc, pa };
  }));
  await runCheck('5 :has child/sibling + live toggle', async () => ev(() => {
    const card = document.getElementById('card');
    const sib = document.getElementById('sib');
    const a = { card: getComputedStyle(card).backgroundColor,
      sib: getComputedStyle(sib).backgroundColor,
      m: card.matches(':has(> .kid)') };
    card.querySelector('.kid').classList.remove('kid');
    const b = { card: getComputedStyle(card).backgroundColor, m: card.matches(':has(> .kid)') };
    return { ok: a.card === '#151617' && a.sib === '#18191a' && a.m
      && b.card !== '#151617' && !b.m, a, b };
  }));
  await runCheck('6 forgiving :is, invalid :not rule dropped only', async () => ev(() => {
    const f = getComputedStyle(document.querySelector('.forgive')).color;
    const bad = document.querySelector('.badrule');
    const badCs = getComputedStyle(bad);
    let bogusThrew = false;
    try { bad.matches(':bogus'); } catch { bogusThrew = true; }
    return { ok: f === '#1f2021'
      && badCs.color !== '#636363'
      && badCs.backgroundColor === '#222324'
      && bad.matches(':is(:bogus)') === false && bogusThrew,
      f, color: badCs.color, bg: badCs.backgroundColor, bogusThrew };
  }));
  await runCheck('7 link/visited/target/lang/structural', async () => ev(async () => {
    const lnk = document.getElementById('lnk');
    const a = { link: lnk.matches(':link'), any: lnk.matches(':any-link'),
      visited: lnk.matches(':visited'),
      color: getComputedStyle(lnk).color,
      fr: document.getElementById('frspan').matches(':lang(fr)'),
      spanColor: getComputedStyle(document.getElementById('frspan')).color,
      em: getComputedStyle(document.getElementById('em2')).color };
    location.hash = 'tgt';
    await new Promise(r => setTimeout(r, 50));
    const tgt = document.getElementById('tgt');
    const b = { m: tgt.matches(':target'), bg: getComputedStyle(tgt).backgroundColor };
    return { ok: a.link && a.any && !a.visited && a.color === '#292a2b'
      && a.fr && a.spanColor === '#333435' && a.em === '#363738'
      && b.m && b.bg === '#2c2d2e', a, b };
  }));
  await runCheck('8 checked live + disabled fieldset/legend', async () => ev(() => {
    const cb = document.getElementById('cb');
    const lab = document.getElementById('cblab');
    const before = getComputedStyle(lab).color;
    cb.checked = true;
    const after = getComputedStyle(lab).color;
    const dis = document.getElementById('dis');
    const fsbtn = document.getElementById('fsbtn');
    const legbtn = document.getElementById('legbtn');
    return { ok: before !== '#323c46' && after === '#323c46'
      && cb.matches(':checked')
      && dis.matches(':disabled') && getComputedStyle(dis).color === '#0b0b0b'
      && fsbtn.matches(':disabled') && legbtn.matches(':enabled'),
      before, after };
  }));
} finally {
  if (browser) await browser.close().catch(() => {});
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m264] ${passed}/8 passed`);
process.exit(passed === 8 ? 0 : 1);
