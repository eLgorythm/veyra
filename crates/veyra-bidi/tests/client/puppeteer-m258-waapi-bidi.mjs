// Gate M258 (Puppeteer BiDi): WAAPI.
// Twin: playwright-m258-waapi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body>x</body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m258] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 surface + timeline + illegal ctors', async () => ev(() => {
    const d = document.createElement('div');
    let illegal = 0;
    for (const C of [AnimationEffect, AnimationTimeline, DocumentTimeline]) {
      try { new C(); } catch (e) { if (e.name === 'TypeError') illegal++; }
    }
    return { ok: typeof d.animate === 'function' && typeof d.getAnimations === 'function'
      && typeof document.getAnimations === 'function'
      && typeof Animation === 'function' && typeof KeyframeEffect === 'function'
      && document.timeline instanceof DocumentTimeline
      && document.timeline instanceof AnimationTimeline
      && typeof document.timeline.currentTime === 'number'
      && illegal === 3, illegal };
  }));

  await runCheck('2 animate running + computed + getAnimations + ready', async () => ev(async () => {
    const d = document.createElement('div');
    d.style.opacity = '1'; document.body.appendChild(d);
    const a = d.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 1000 });
    const early = [a.playState, getComputedStyle(d).opacity,
      document.getAnimations().includes(a), d.getAnimations().includes(a),
      a instanceof Animation, a.effect instanceof KeyframeEffect, a.timeline === document.timeline];
    const ready = await a.ready;
    a.cancel(); d.remove();
    return { ok: early[0] === 'running' && parseFloat(early[1]) < 0.1
      && early[2] && early[3] && early[4] && early[5] && early[6] && ready === a, early };
  }));

  await runCheck('3 pause/seek/finish/onfinish/fill + style untouched', async () => ev(async () => {
    const d = document.createElement('div');
    d.style.opacity = '0.9'; document.body.appendChild(d);
    const events = [];
    const a = d.animate([{ opacity: 0 }, { opacity: 1 }],
      { duration: 200, fill: 'forwards', id: 'fade' });
    a.onfinish = (e) => events.push([e.type, e.target === a, typeof e.currentTime]);
    a.pause(); a.currentTime = 100;
    const mid = [a.playState, getComputedStyle(d).opacity, a.currentTime, a.id];
    a.play();
    const fin = await a.finished;
    const done = [a.playState, getComputedStyle(d).opacity, d.style.opacity, fin === a];
    a.cancel(); d.remove();
    return { ok: mid[0] === 'paused' && Math.abs(parseFloat(mid[1]) - 0.5) < 0.01
      && mid[2] === 100 && mid[3] === 'fade'
      && done[0] === 'finished' && parseFloat(done[1]) === 1 && done[2] === '0.9' && done[3]
      && events.length === 1 && events[0][0] === 'finish' && events[0][1], mid, done, events };
  }));

  await runCheck('4 cancel rejects finished + clears overlay', async () => ev(async () => {
    const d = document.createElement('div');
    d.style.width = '100px'; document.body.appendChild(d);
    const events = [];
    const a = d.animate([{ width: '100px' }, { width: '300px' }], { duration: 1000 });
    a.addEventListener('cancel', () => events.push('cancel'));
    a.pause(); a.currentTime = 500;
    const mid = getComputedStyle(d).width;
    a.cancel();
    let rejected = '';
    try { await a.finished; } catch (e) { rejected = e.name; }
    const after = [a.playState, a.currentTime, getComputedStyle(d).width,
      document.getAnimations().includes(a)];
    d.remove();
    return { ok: mid === '200px' && rejected === 'AbortError' && events.length === 1
      && after[0] === 'idle' && after[1] === null && after[2] === '100px' && !after[3],
      mid, rejected, after };
  }));

  await runCheck('5 keyframe forms + easing + direction/fill', async () => ev(() => {
    const d = document.createElement('div');
    document.body.appendChild(d);
    const a = d.animate({ opacity: [0, 1] }, { duration: 1000, easing: 'steps(2, end)' });
    a.pause(); a.currentTime = 250;
    const stepped = getComputedStyle(d).opacity;
    const frames = a.effect.getKeyframes();
    a.cancel();
    const b = d.animate([{ opacity: 0 }, { opacity: 0.6 }, { opacity: 1 }],
      { duration: 100, iterations: 2, direction: 'alternate', fill: 'both', delay: 50 });
    b.pause(); b.currentTime = 0;
    const backwards = getComputedStyle(d).opacity;
    b.currentTime = 200; // second iteration, reversed: progress 0.5
    const alternate = getComputedStyle(d).opacity;
    b.cancel(); d.remove();
    return { ok: parseFloat(stepped) === 0 && frames.length === 2
      && frames[0].offset === 0 && frames[1].offset === 1 && frames[1].opacity === '1'
      && parseFloat(backwards) === 0 && Math.abs(parseFloat(alternate) - 0.6) < 0.01,
      stepped, frames, backwards, alternate };
  }));

  await runCheck('6 color/transform interpolation + commitStyles', async () => ev(() => {
    const d = document.createElement('div');
    document.body.appendChild(d);
    const a = d.animate([
      { backgroundColor: 'rgb(0, 0, 0)', transform: 'translateX(0px) scale(1)' },
      { backgroundColor: 'rgb(255, 255, 255)', transform: 'translateX(100px) scale(2)' },
    ], { duration: 1000 });
    a.pause(); a.currentTime = 500;
    const mid = [getComputedStyle(d).backgroundColor, getComputedStyle(d).transform];
    a.commitStyles();
    const committed = d.style.backgroundColor;
    a.cancel(); d.remove();
    return { ok: mid[0] === '#808080' && /translatex\(50px\)/i.test(mid[1])
      && /scale\(1\.5\)/.test(mid[1]) && committed !== '', mid, committed };
  }));

  await runCheck('7 ctors + timing APIs + reverse/rate', async () => ev(async () => {
    const d = document.createElement('div');
    document.body.appendChild(d);
    const effect = new KeyframeEffect(d, [{ opacity: 0 }, { opacity: 1 }],
      { duration: 400, fill: 'forwards' });
    const a = new Animation(effect, document.timeline);
    const idle = [a.playState, a.currentTime, effect.target === d,
      effect.getTiming().duration, effect.getComputedTiming().endTime];
    a.play(); a.pause(); a.currentTime = 100;
    const ct = effect.getComputedTiming();
    a.updatePlaybackRate(2);
    const rate = a.playbackRate;
    a.reverse();
    const reversed = [a.playbackRate, a.playState];
    await a.finished;
    const done = [a.playState, getComputedStyle(d).opacity];
    a.cancel(); d.remove();
    return { ok: idle[0] === 'idle' && idle[1] === null && idle[2] && idle[3] === 400
      && idle[4] === 400 && ct.localTime === 100 && Math.abs(ct.progress - 0.25) < 0.01
      && rate === 2 && reversed[0] === -2 && reversed[1] === 'running'
      && done[0] === 'finished' && parseFloat(done[1]) === 0, idle, ct, reversed, done };
  }));

  await runCheck('8 honest remainders + invalid input', async () => ev(() => {
    const d = document.createElement('div');
    document.body.appendChild(d);
    const a = d.animate([{ opacity: 0 }, { opacity: 1 }],
      { duration: 100, composite: 'add', pseudoElement: '::before' });
    const stored = [a.effect.composite, a.effect.pseudoElement];
    a.cancel();
    let errors = 0;
    try { d.animate([{ opacity: 0 }], { duration: -1 }); } catch (e) { errors++; }
    try { d.animate([{ opacity: 0 }], { duration: 10, easing: 'bogus' }); } catch (e) { errors++; }
    const inf = d.animate([{ opacity: 0 }, { opacity: 1 }],
      { duration: 100, iterations: Infinity });
    try { inf.finish(); } catch (e) { if (e.name === 'InvalidStateError') errors++; }
    inf.cancel(); d.remove();
    return { ok: stored[0] === 'add' && stored[1] === '::before' && errors === 3,
      stored, errors };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m258] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
