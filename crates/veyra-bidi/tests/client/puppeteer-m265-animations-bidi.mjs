// Gate M265 (Puppeteer BiDi): CSS Animations + Transitions Tier 1.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = '<!doctype html><title>Gate</title><style>\n@keyframes fade { from { opacity: 0 } to { opacity: 1 } }\n#anim{width:100px;height:50px;background:#ff0000;animation:fade 2s linear both}\n#trans{width:100px;height:50px;background:#0000ff;opacity:1;transition:opacity 2s linear, width 2s linear}\n#imp{width:50px;height:50px;background:#00ff00;opacity:.2 !important;transition:opacity 2s linear}\n#animimp{width:50px;height:50px;background:#ff00ff;opacity:.2 !important;animation:fade 2s linear both}\n</style><body>\n<div id=anim></div><div id=trans></div><div id=imp></div><div id=animimp></div>\n</body>';
const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m265] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 CSSOM keyframes + computed longhands + illegal ctors', async () => ev(() => {
    const rules = [...document.styleSheets[0].cssRules];
    const kf = rules.find(r => r.type === 7);
    const anim = document.getElementById('anim');
    const cs = getComputedStyle(anim);
    let illegal = 0;
    for (const C of [CSSAnimation, CSSTransition]) { try { new C(); } catch { illegal++; } }
    return { ok: !!kf && kf.name === 'fade' && kf.cssRules.length === 2
      && kf.findRule('from')?.keyText === 'from'
      && cs.animationName === 'fade' && cs.animationDuration === '2s'
      && cs.transitionProperty === 'all' && illegal === 2,
      kf: kf && [kf.name, kf.cssRules.length], name: cs.animationName, dur: cs.animationDuration, illegal };
  }));
  await runCheck('2 CSSAnimation in getAnimations, seek mid = opacity .5', async () => ev(() => {
    const anim = document.getElementById('anim');
    const list = anim.getAnimations();
    const a = list[0];
    const isCss = a instanceof CSSAnimation && a instanceof Animation;
    a.currentTime = 1000; a.pause();
    const opacity = parseFloat(getComputedStyle(anim).opacity);
    return { ok: list.length === 1 && isCss && a.animationName === 'fade'
      && Math.abs(opacity - 0.5) < 0.02, n: list.length, isCss, opacity };
  }));
  await runCheck('3 animation events: start/iteration/cancel + end fill forwards', async () => ev(async () => {
    const log = [];
    const el = document.createElement('div');
    el.id = 'dyn';
    for (const t of ['animationstart', 'animationiteration', 'animationcancel', 'animationend'])
      el.addEventListener(t, e => log.push(t + ':' + e.animationName));
    document.body.appendChild(el);
    el.style.animation = 'fade 300ms linear infinite';
    await new Promise(r => setTimeout(r, 750));
    const mid = [...log];
    el.style.animation = 'none';
    await new Promise(r => setTimeout(r, 80));
    const afterCancel = [...log];
    const gone = el.getAnimations().length === 0;
    el.style.animation = 'fade 200ms linear both';
    await new Promise(r => setTimeout(r, 450));
    const kept = el.getAnimations().length === 1;
    return { ok: mid[0] === 'animationstart:fade'
      && mid.some(x => x.startsWith('animationiteration'))
      && afterCancel.includes('animationcancel:fade') && gone
      && log.includes('animationend:fade') && kept, mid, log, gone, kept };
  }));
  await runCheck('4 transition run/start, seek mid, end removes', async () => ev(async () => {
    const el = document.getElementById('trans');
    const log = [];
    for (const t of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel'])
      el.addEventListener(t, e => log.push(t + ':' + e.propertyName));
    el.style.opacity = '0';
    const startOpacity = parseFloat(getComputedStyle(el).opacity);
    const list = el.getAnimations();
    const tr = list.find(a => a instanceof CSSTransition);
    const prop = tr?.transitionProperty;
    tr.currentTime = 1000; tr.pause();
    const midOpacity = parseFloat(getComputedStyle(el).opacity);
    tr.play(); tr.finish();
    await new Promise(r => setTimeout(r, 80));
    const gone = el.getAnimations().filter(a => a instanceof CSSTransition).length === 0;
    return { ok: startOpacity > 0.9 && !!tr && prop === 'opacity'
      && Math.abs(midOpacity - 0.5) < 0.02
      && log[0] === 'transitionrun:opacity' && log.includes('transitionstart:opacity')
      && log.includes('transitionend:opacity') && gone,
      startOpacity, prop, midOpacity, log, gone };
  }));
  await runCheck('5 reversing shortening on width', async () => ev(async () => {
    const el = document.getElementById('trans');
    el.style.width = '200px';
    await new Promise(r => setTimeout(r, 500));
    const midWidth = el.offsetWidth;
    el.style.width = '100px';
    const tr = el.getAnimations().find(a => a instanceof CSSTransition && a.transitionProperty === 'width');
    const dur = tr?.effect.getTiming().duration;
    tr?.finish();
    return { ok: midWidth > 100 && midWidth < 200 && dur > 0 && dur < 1600, midWidth, dur };
  }));
  await runCheck('6 cascade origins: transition beats !important, animation loses', async () => ev(async () => {
    const imp = document.getElementById('imp');
    imp.style.setProperty('opacity', '0', 'important');
    const tr = imp.getAnimations().find(a => a instanceof CSSTransition);
    tr.currentTime = 1000; tr.pause();
    const transOpacity = parseFloat(getComputedStyle(imp).opacity);
    const ai = document.getElementById('animimp');
    const a = ai.getAnimations()[0];
    a.currentTime = 1000; a.pause();
    const animOpacity = parseFloat(getComputedStyle(ai).opacity);
    return { ok: Math.abs(transOpacity - 0.1) < 0.02 && Math.abs(animOpacity - 0.2) < 0.02,
      transOpacity, animOpacity };
  }));
  await runCheck('7 play-state paused + script pause survives mutation', async () => ev(async () => {
    const el = document.createElement('div');
    el.style.cssText = 'width:50px;height:50px;animation:fade 2s linear both;animation-play-state:paused';
    document.body.appendChild(el);
    await new Promise(r => setTimeout(r, 60));
    const a = el.getAnimations()[0];
    const pausedState = a?.playState;
    const opacity = parseFloat(getComputedStyle(el).opacity);
    el.style.animationPlayState = 'running';
    a.pause();
    el.setAttribute('data-x', '1');
    await new Promise(r => setTimeout(r, 60));
    const stillPaused = el.getAnimations()[0]?.playState === 'paused';
    el.remove();
    return { ok: pausedState === 'paused' && opacity < 0.05 && stillPaused, pausedState, opacity, stillPaused };
  }));
  await runCheck('8 screenshot animated opacity differs', async () => {
    await ev(() => {
      const anim = document.getElementById('anim');
      const a = anim.getAnimations()[0];
      a.currentTime = 0; a.pause();
    });
    await new Promise(r => setTimeout(r, 80));
    const shot0 = await page.screenshot();
    await ev(() => {
      const anim = document.getElementById('anim');
      const a = anim.getAnimations()[0];
      a.currentTime = 2000; a.pause();
    });
    await new Promise(r => setTimeout(r, 80));
    const shot1 = await page.screenshot();
    return { ok: !shot0.equals(shot1) && shot0.length > 0, differs: !shot0.equals(shot1) };
  });

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m265] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
