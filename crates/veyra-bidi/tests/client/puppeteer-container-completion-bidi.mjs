// Gate: @container style()/range/cq units M228 (Puppeteer BiDi). Usage: node puppeteer-container-completion-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const pageHtml = `<!doctype html><title>Gate</title><style>
  body{margin:0}
  .card{color:#0000ff}
  #dark{--theme:dark}
  #light{--theme:light}
  #named{container-name:themebox;--theme:dark}
  #namedinner{--theme:light}
  #wide{container-type:inline-size;width:600px;--mode:on;--theme:light}
  #box{container-type:inline-size;width:400px}
  #sized{container-type:size;width:400px;height:200px}
  #dyn{--theme:light}
  @container style(--theme: dark){#a{color:#ff0000}}
  @container themebox style(--theme: dark){#b{color:#008000}}
  @container (400px <= width <= 800px){#c{color:#ff0000}}
  @container (width >= 700px){#c2{color:#ff0000}}
  @container (width >= 500px) and style(--mode: on){#d{color:#008000}}
  @container not style(--theme: dark){#e{color:#ff0000}}
  @container style(--theme: light) or (width >= 9999px){#e2{color:#008000}}
  #f{width:50cqw;height:10px}
  #f2{width:25cqi;height:10px}
  #g{width:10cqmin;height:50cqh}
  #g2{width:10cqmax;height:25cqb}
  #h{width:calc(25cqw + 10px);height:10px}
  @container style(--theme: dark){#i{color:#ff0000}}
</style><body>
<div id=dark><p class=card id=a>a</p></div>
<div id=named><div id=namedinner><p class=card id=b>b</p></div></div>
<div id=wide><p class=card id=c>c</p><p class=card id=c2>c2</p><p class=card id=d>d</p><p class=card id=e2>e2</p></div>
<div id=light><p class=card id=e>e</p></div>
<div id=box><div id=f></div><div id=f2></div><div id=h></div></div>
<div id=sized><div id=g></div><div id=g2></div></div>
<div id=dyn><p class=card id=i>i</p></div>
</body>`;

const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const endpoint = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no endpoint: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[m228] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  const screenshotPng = () => page.screenshot({ type: 'png' });

  const colorOf = (id) => page.evaluate((i) =>
    getComputedStyle(document.getElementById(i)).getPropertyValue('color'), id);
  const rectOf = (id) => page.evaluate((i) => {
    const r = document.getElementById(i).getBoundingClientRect();
    return { w: r.width, h: r.height };
  }, id);
  await page.goto(origin + '/');
  await runCheck('1 style query custom prop, no container-type needed', async () => {
    const c = await colorOf('a');
    return { ok: c === '#ff0000', c };
  });
  await runCheck('2 named style container skips nearer ancestor', async () => {
    const c = await colorOf('b');
    return { ok: c === '#008000', c };
  });
  await runCheck('3 range chained + feature-first false', async () => {
    const c = await colorOf('c');
    const c2 = await colorOf('c2');
    return { ok: c === '#ff0000' && c2 === '#0000ff', c, c2 };
  });
  await runCheck('4 range and style combined', async () => {
    const c = await colorOf('d');
    return { ok: c === '#008000', c };
  });
  await runCheck('5 not style + or combinator', async () => {
    const e = await colorOf('e');
    const e2 = await colorOf('e2');
    return { ok: e === '#ff0000' && e2 === '#008000', e, e2 };
  });
  await runCheck('6 cqw/cqi resolve against container', async () => {
    const f = await rectOf('f');
    const f2 = await rectOf('f2');
    return { ok: Math.abs(f.w - 200) < 1 && Math.abs(f2.w - 100) < 1, f, f2 };
  });
  await runCheck('7 cqh/cqb/cqmin/cqmax', async () => {
    const g = await rectOf('g');
    const g2 = await rectOf('g2');
    return { ok: Math.abs(g.w - 20) < 1 && Math.abs(g.h - 100) < 1
      && Math.abs(g2.w - 40) < 1 && Math.abs(g2.h - 50) < 1, g, g2 };
  });
  await runCheck('8 calc cq + dynamic style flip', async () => {
    const h = await rectOf('h');
    const before = await colorOf('i');
    await page.evaluate(() => document.getElementById('dyn').style.setProperty('--theme', 'dark'));
    const after = await colorOf('i');
    return { ok: Math.abs(h.w - 110) < 1 && before === '#0000ff' && after === '#ff0000', h, before, after };
  });

} catch (e) {
  console.error('[m228] FATAL', e);
  code = 1;
} finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: passed === 8, passed, failed: results.filter(r => !r.ok).map(r => r.name) }));
  if (passed !== 8) code = 1;
  proc.kill();
  srv.close();
  process.exit(code);
}
