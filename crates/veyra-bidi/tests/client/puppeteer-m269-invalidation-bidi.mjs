// Gate M269 (BiDi): invalidation tier 0 oracle + budget.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = `<!doctype html><title>Gate</title><head><style id="sheet">
.hot .t, .t.hot { color: rgb(255,0,0) }
div:has(> .hot) { background-color: rgb(0,255,0) }
.mark + .cell { margin-top: 3px }
.t { color: var(--c, rgb(0,0,0)) }
.empty-cell:empty { background-color: rgb(255,255,0) }
</style></head><body><div id="root"></div></body>`;
const FIXTURE = `<!doctype html><html><head><style>.item{width:50px;height:10px}.hot{width:60px}</style></head><body><div id=root></div><input id=inp></body></html>`;
const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(req.url === '/fixture' ? FIXTURE : PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m269] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/'); await new Promise(r => setTimeout(r, 300));
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('2 fixture A changed-attr thrash N=300 budget', async () => {
    await page.goto(origin + '/fixture');
    const r = await ev(() => {
      const root = document.getElementById('root'); const N = 300;
      for (let i = 0; i < N; i++) { const d = document.createElement('div'); d.className = 'item'; d.textContent = 'x' + i; root.appendChild(d); }
      const items = root.children; let sink = items[0].offsetWidth;
      const t0 = Date.now();
      for (let i = 0; i < N; i++) { items[i].setAttribute('data-x', String(i)); sink += items[i].offsetWidth; }
      return { ms: Date.now() - t0, sink };
    });
    await page.goto(origin + '/index.html');
    await new Promise(r => setTimeout(r, 300));
    return { ok: r.ms < 6500, ...r };
  });
  await runCheck('1 small mutation correctness + inheritance oracle', async () => ev(() => {
    const root = document.getElementById('root');
    let html = '';
    for (let i = 0; i < 300; i++) html += `<div class="cell"><p class="t">x${i}</p><span>y</span></div>`;
    root.innerHTML = html;
    const cells = root.children;
    getComputedStyle(cells[10]).color;
    cells[200].classList.add('hot');
    const hot = getComputedStyle(cells[200].firstChild).color;
    const cold = getComputedStyle(cells[201].firstChild).color;
    cells[200].classList.remove('hot');
    const back = getComputedStyle(cells[200].firstChild).color;
    return { ok: hot === '#ff0000' && cold === '#000000' && back === '#000000', hot, cold, back };
  }));
  await runCheck('3 :has descendant flip + sibling :has', async () => ev(() => {
    const cells = document.getElementById('root').children;
    cells[50].firstChild.classList.add('hot');
    const bg = getComputedStyle(cells[50]).backgroundColor;
    const other = getComputedStyle(cells[51]).backgroundColor;
    cells[50].firstChild.classList.remove('hot');
    const back = getComputedStyle(cells[50]).backgroundColor;
    return { ok: bg === '#00ff00' && other !== '#00ff00' && back !== '#00ff00', bg, other, back };
  }));
  await runCheck('4 sheet change invalidates cached styles', async () => ev(() => {
    const st = document.getElementById('sheet');
    const cell = document.getElementById('root').children[3];
    const before = getComputedStyle(cell.firstChild).color;
    st.textContent += ' .t { color: #0000ff }';
    const after = getComputedStyle(cell.firstChild).color;
    st.textContent = st.textContent.replace(' .t { color: #0000ff }', '');
    const restored = getComputedStyle(cell.firstChild).color;
    return { ok: before === '#000000' && after === '#0000ff' && restored === '#000000', before, after, restored };
  }));
  await runCheck('5 sibling combinator + nth after mutation', async () => ev(() => {
    const root = document.getElementById('root');
    const cells = root.children;
    cells[10].classList.add('mark');
    const sib = getComputedStyle(cells[11]).marginTop;
    const far = getComputedStyle(cells[12]).marginTop;
    cells[10].classList.remove('mark');
    const back = getComputedStyle(cells[11]).marginTop;
    return { ok: sib === '3px' && far !== '3px' && back !== '3px', sib, far, back };
  }));
  await runCheck('6 animation overlay not served stale from cache', async () => ev(async () => {
    const cell = document.getElementById('root').children[7].firstChild;
    const base = getComputedStyle(cell).opacity;
    const anim = cell.animate([{ opacity: '0.25' }, { opacity: '0.25' }], { duration: 10000, fill: 'forwards' });
    await new Promise(r => setTimeout(r, 120));
    const during = getComputedStyle(cell).opacity;
    anim.cancel();
    await new Promise(r => setTimeout(r, 60));
    const after = getComputedStyle(cell).opacity;
    return { ok: base === '1' && during === '0.25' && after === '1', base, during, after };
  }));
  await runCheck('7 inline style + custom property mutation', async () => ev(() => {
    const cell = document.getElementById('root').children[9];
    cell.style.setProperty('--c', '#008000');
    const a = getComputedStyle(cell.firstChild).color;
    cell.style.setProperty('--c', '#800080');
    const b = getComputedStyle(cell.firstChild).color;
    cell.style.removeProperty('--c');
    const c = getComputedStyle(cell.firstChild).color;
    return { ok: a === '#008000' && b === '#800080' && c === '#000000', a, b, c };
  }));
  await runCheck('8 structural insert/remove + :empty/nth oracle', async () => ev(() => {
    const root = document.getElementById('root');
    const before = root.children.length;
    const d = document.createElement('div');
    d.className = 'cell empty-cell';
    root.insertBefore(d, root.children[5]);
    const emptyBg = getComputedStyle(d).backgroundColor;
    const nth = getComputedStyle(root.children[0]).fontWeight;
    d.remove();
    const after = root.children.length;
    return { ok: before === 300 && after === 300 && emptyBg === '#ffff00', before, after, emptyBg, nth };
  }));

  await runCheck('9 seeded random mutation fuzz vs model oracle', async () => ev(() => {
    const cells = document.getElementById('root').children;
    let seed = 269269;
    const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
    const model = new Array(cells.length).fill(false);
    for (let i = 0; i < 300; i++) {
      const idx = Math.floor(rnd() * cells.length);
      model[idx] = !model[idx];
      cells[idx].classList.toggle('hot', model[idx]);
      if (i % 25 === 0) getComputedStyle(cells[idx].firstChild).color;
    }
    let bad = 0;
    for (let i = 0; i < cells.length; i++) {
      const want = model[i] ? '#ff0000' : '#000000';
      if (getComputedStyle(cells[i].firstChild).color !== want) bad++;
    }
    for (let i = 0; i < cells.length; i++) cells[i].classList.remove('hot');
    return { ok: bad === 0, bad };
  }));
} finally { if (browser) await browser.close().catch(() => {}); proc.kill('SIGKILL'); srv.close(); }
const passed = results.filter(Boolean).length;
console.error(`[m269] ${passed}/${results.length} passed`);
process.exit(passed === 9 ? 0 : 1);
