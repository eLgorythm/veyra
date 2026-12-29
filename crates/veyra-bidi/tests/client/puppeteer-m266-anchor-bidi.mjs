// Gate M266 (Puppeteer BiDi): CSS Anchor Positioning Tier 1.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const PAGE = `<!doctype html><title>Gate</title><style>
body { margin: 0; }
#btn { anchor-name: --btn; width: 100px; height: 40px; margin: 50px 0 0 60px; background: rgb(0,0,200); }
#tip { position: absolute; position-anchor: --btn; top: anchor(bottom); left: anchor(left); width: anchor-size(width); height: 20px; background: rgb(200,0,0); }
#tip2 { position: absolute; top: calc(anchor(--btn bottom) + 8px); left: anchor(--btn 50%); width: 10px; height: 10px; }
#tip3 { position: absolute; top: anchor(--nope bottom, 30px); left: anchor(--nope left, 200px); width: anchor-size(--nope width, 33px); height: 10px; }
#area { position: absolute; position-anchor: --btn; position-area: bottom; width: 60px; height: 20px; margin: 0; }
#area2 { position: absolute; position-anchor: --btn; position-area: top left; width: 30px; height: 10px; margin: 0; }
#area3 { position: absolute; position-anchor: --btn; position-area: bottom span-all; justify-self: stretch; height: 10px; margin: 0; }
#inv { position: absolute; left: 300px; top: 50px; width: 80px; height: 30px; margin: 0; padding: 0; }
#pop { position-area: bottom; margin: 0; padding: 0; border-width: 0; width: 60px; height: 20px; }
#wrap { position: relative; margin: 200px 0 0 100px; width: 300px; height: 200px; }
#inbtn { anchor-name: --in; width: 50px; height: 20px; margin: 10px 0 0 20px; }
#intip { position: absolute; top: anchor(--in bottom); left: anchor(--in left); width: 10px; height: 10px; }
.dup { anchor-name: --dup; width: 40px; height: 10px; }
#dup1 { margin: 0 0 0 400px; }
#dup2 { margin: 0 0 0 500px; }
#tipdup { position: absolute; top: anchor(--dup bottom); left: anchor(--dup left); width: 10px; height: 10px; }
</style><body>
<div id="btn"></div>
<div id="tip"></div><div id="tip2"></div><div id="tip3"></div>
<div id="area"></div><div id="area2"></div><div id="area3"></div>
<button id="inv" popovertarget="pop">inv</button>
<div id="pop" popover>pop</div>
<div id="wrap"><div id="inbtn"></div><div id="intip"></div></div>
<div class="dup" id="dup1"></div><div class="dup" id="dup2"></div><div id="tipdup"></div>
</body>`;

const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m266] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  const rect = (id) => ev((i) => {
    const r = document.getElementById(i).getBoundingClientRect();
    return { x: r.x, y: r.y, width: r.width, height: r.height, right: r.right, bottom: r.bottom };
  }, id);
  await runCheck('1 supports + computed anchor properties', async () => ev(() => {
    const btn = document.getElementById('btn');
    const tip = document.getElementById('tip');
    const cs = getComputedStyle(tip);
    return { ok: CSS.supports('anchor-name', '--btn')
      && CSS.supports('position-anchor', '--btn')
      && CSS.supports('position-area', 'bottom')
      && CSS.supports('top', 'anchor(bottom)')
      && CSS.supports('width', 'anchor-size(width)')
      && !CSS.supports('position-try-fallbacks', 'flip-block')
      && getComputedStyle(btn).anchorName === '--btn'
      && cs.positionAnchor === '--btn'
      && getComputedStyle(document.getElementById('area')).positionArea === 'bottom'
      && cs.top === 'anchor(bottom)',
      anchorName: getComputedStyle(btn).anchorName, pa: cs.positionAnchor, top: cs.top,
      sup: [['anchor-name','--btn'],['position-anchor','--btn'],['position-area','bottom'],['top','anchor(bottom)'],['width','anchor-size(width)'],['position-try-fallbacks','flip-block']].map(([a,b]) => CSS.supports(a, b)),
      area: getComputedStyle(document.getElementById('area')).positionArea };
  }));
  await runCheck('2 anchor() inset + anchor-size() width', async () => {
    const btn = await rect('btn'); const tip = await rect('tip');
    return { ok: btn.x === 60 && btn.y === 50
      && tip.x === btn.x && tip.y === btn.bottom
      && tip.width === btn.width && tip.height === 20, btn, tip };
  });
  await runCheck('3 calc + percentage side + fallback', async () => {
    const tip2 = await rect('tip2'); const tip3 = await rect('tip3');
    return { ok: tip2.y === 98 && tip2.x === 110
      && tip3.y === 30 && tip3.x === 200 && tip3.width === 33, tip2, tip3 };
  });
  await runCheck('4 position-area bottom centered + top left', async () => {
    const area = await rect('area'); const area2 = await rect('area2');
    return { ok: area.x === 80 && area.y === 90
      && area2.x === 30 && area2.y === 40, area, area2 };
  });
  await runCheck('5 position-area span-all stretch', async () => {
    const area3 = await rect('area3');
    const vw = await ev(() => document.documentElement.clientWidth);
    return { ok: area3.x === 0 && area3.y === 90 && area3.width === vw, area3, vw };
  });
  await runCheck('6 implicit popover anchor via invoker', async () => {
    await ev(() => document.getElementById('inv').click());
    await new Promise(r => setTimeout(r, 80));
    const pop = await rect('pop');
    const open = await ev(() => document.getElementById('pop').matches(':popover-open'));
    await ev(() => document.getElementById('pop').hidePopover());
    return { ok: open && pop.x + pop.width / 2 === 340 && pop.y === 80, pop, open };
  });
  await runCheck('7 containing-block anchor + duplicate name + live move', async () => {
    const inbtn = await rect('inbtn'); const intip = await rect('intip');
    const dup2 = await rect('dup2'); const tipdup = await rect('tipdup');
    await ev(() => { document.getElementById('btn').style.marginLeft = '160px'; });
    await new Promise(r => setTimeout(r, 50));
    const tip = await rect('tip'); const area = await rect('area');
    await ev(() => { document.getElementById('btn').style.marginLeft = '60px'; });
    return { ok: intip.x === inbtn.x && intip.y === inbtn.bottom
      && tipdup.x === dup2.x && tipdup.y === dup2.bottom
      && tip.x === 160 && area.x === 180, inbtn, intip, dup2, tipdup, tip, area };
  });
  await runCheck('8 screenshot anchored tip differs when hidden', async () => {
    await new Promise(r => setTimeout(r, 50));
    const shot0 = await page.screenshot();
    await ev(() => { document.getElementById('tip').style.display = 'none'; });
    await new Promise(r => setTimeout(r, 50));
    const shot1 = await page.screenshot();
    await ev(() => { document.getElementById('tip').style.display = ''; });
    return { ok: shot0.length > 0 && !shot0.equals(shot1), differs: !shot0.equals(shot1) };
  });

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m266] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
