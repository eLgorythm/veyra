// Gate: @container queries M223 (Puppeteer BiDi). Twin: playwright-container.mjs. Usage: node puppeteer-container-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const pageHtml = `<!doctype html><title>Gate</title><style>
  body{margin:0}
  .card{color:#0000ff}
  #wide{container-type:inline-size;width:600px}
  #outer{container-type:inline-size;width:600px}
  #inner{container:card / inline-size;width:300px}
  #sized{container-type:size;width:200px;height:200px}
  #fluid{container-type:inline-size;width:30%}
  #dyn{container-type:inline-size;width:300px}
  @container (min-width:500px){#a{color:#ff0000}}
  @container (max-width:400px){#b{color:#008000}}
  @container card (max-width:400px){#c{color:#008000}}
  @container outername (max-width:400px){#c{color:#ff0000}}
  @container (min-height:100px){#d{color:#008000}}
  @container (min-height:100px){#e{color:#ff0000}}
  @container (max-width:450px){#f{color:#008000}}
  @container (min-width:500px){#g{color:#ff0000}}
</style><body>
<div id=wide><p class=card id=a>a</p></div>
<div id=outer><div id=inner><p class=card id=b>b</p><p class=card id=c>c</p></div></div>
<div id=sized><p class=card id=d>d</p></div>
<div id=wide2 style="container-type:inline-size;width:600px;height:200px"><p class=card id=e>e</p></div>
<div id=fluid><p class=card id=f>f</p></div>
<div id=dyn><p class=card id=g>g</p></div>
<p class=card id=h>h</p>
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
  console.error(`[m223] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  await page.goto(origin + '/');
  await runCheck('1 min-width matches wide container', async () => {
    const c = await colorOf('a');
    return { ok: c === '#ff0000', c };
  });
  await runCheck('2 nearest ancestor wins max-width', async () => {
    const c = await colorOf('b');
    return { ok: c === '#008000', c };
  });
  await runCheck('3 named container selection', async () => {
    const c = await colorOf('c');
    return { ok: c === '#008000', c };
  });
  await runCheck('4 no container false + computed type/name', async () => {
    const r = await page.evaluate(() => ({
      h: getComputedStyle(document.getElementById('h')).getPropertyValue('color'),
      ct: getComputedStyle(document.getElementById('inner')).containerType,
      cn: getComputedStyle(document.getElementById('inner')).containerName,
      plain: getComputedStyle(document.getElementById('h')).containerType,
    }));
    return { ok: r.h === '#0000ff' && r.ct === 'inline-size' && r.cn === 'card' && r.plain === 'normal', r };
  });
  await runCheck('5 size height query, inline-size rejects height', async () => {
    const d = await colorOf('d');
    const e = await colorOf('e');
    return { ok: d === '#008000' && e === '#0000ff', d, e };
  });
  await runCheck('6 fluid percent width via layout feedback', async () => {
    await screenshotPng();
    const c = await colorOf('f');
    const w = await page.evaluate(() => document.getElementById('fluid').getBoundingClientRect().width);
    return { ok: c === '#008000' && w > 0 && w <= 450, c, w };
  });
  await runCheck('7 dynamic resize flips query', async () => {
    const before = await colorOf('g');
    await page.evaluate(() => { document.getElementById('dyn').style.width = '700px'; });
    await screenshotPng();
    const after = await colorOf('g');
    return { ok: before === '#0000ff' && after === '#ff0000', before, after };
  });
  await runCheck('8 CSSOM styleSheets container rules', async () => {
    const r = await page.evaluate(() => {
      const sheet = document.styleSheets[0];
      const rules = [...sheet.cssRules];
      const cont = rules.filter((x) => x.conditionText !== undefined);
      const named = cont.find((x) => x.containerName === 'card');
      return {
        sheets: document.styleSheets.length,
        total: rules.length,
        cont: cont.length,
        namedCond: named ? named.conditionText : null,
        namedInner: named ? named.cssRules.length : 0,
        firstType: rules[0].type,
        firstSel: rules[0].selectorText,
      };
    });
    return { ok: r.sheets === 1 && r.cont === 8 && r.namedCond === '(max-width:400px)' && r.namedInner === 1 && r.firstType === 1 && r.firstSel === 'body', r };
  });

} catch (e) {
  console.error('[m223] FATAL', e);
  code = 1;
} finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: passed === 8, passed, failed: results.filter(r => !r.ok).map(r => r.name) }));
  if (passed !== 8) code = 1;
  proc.kill();
  srv.close();
  process.exit(code);
}
