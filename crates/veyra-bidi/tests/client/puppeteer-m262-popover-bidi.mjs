// Gate M262 (Puppeteer BiDi): Popover tuntas.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = '<!doctype html><title>Gate</title><style>\n#btn{position:absolute;left:10px;top:10px;width:80px;height:24px}\n#pop,#pop2,#manual,#hint{width:200px;height:80px;background:#ff0000}\n#manual{background:#00aa00;left:320px;right:auto}\n#plain{margin-top:60px}\n</style><body>\n<button id=btn popovertarget=pop>toggle</button>\n<div id=plain>plain</div>\n<div id=pop popover>pop one</div>\n<div id=pop2 popover>pop two</div>\n<div id=manual popover=manual>manual</div>\n<div id=hint popover=hint>hint</div>\n<dialog id=dlg>dialog</dialog>\n</body>';
const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m262] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);

  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 closed popover not rendered (UA display none + screenshot)', async () => {
    const info = await ev(() => {
      const p = document.getElementById('pop');
      const cs = getComputedStyle(p);
      return { display: cs.display, open: p.matches(':popover-open'), w: p.getBoundingClientRect().width };
    });
    const shotClosed = await page.screenshot();
    await ev(() => { document.getElementById('pop').style.display = 'none'; });
    const shotForced = await page.screenshot();
    await ev(() => { document.getElementById('pop').style.display = ''; });
    return { ok: info.display === 'none' && !info.open && info.w === 0 && shotClosed.equals(shotForced), ...info, same: shotClosed.equals(shotForced) };
  });
  await runCheck('2 showPopover :popover-open + fixed + toggle queued', async () => ev(async () => {
    const p = document.getElementById('pop');
    const log = [];
    p.addEventListener('beforetoggle', e => log.push('before:' + e.oldState + '>' + e.newState + ':' + e.cancelable));
    p.addEventListener('toggle', e => log.push('toggle:' + e.oldState + '>' + e.newState));
    p.showPopover();
    const syncLog = log.join(',');
    const cs = getComputedStyle(p);
    const r = p.getBoundingClientRect();
    await new Promise(res => setTimeout(res, 80));
    const ok = p.matches(':popover-open') && cs.position === 'fixed' && cs.display !== 'none' && r.width > 0
      && syncLog === 'before:closed>open:true' && log.join(',') === 'before:closed>open:true,toggle:closed>open';
    p.hidePopover();
    await new Promise(res => setTimeout(res, 80));
    return { ok: ok && !p.matches(':popover-open') && log[2] === 'before:open>closed:false' && log[3] === 'toggle:open>closed', syncLog, log, pos: cs.position, w: r.width };
  }));
  await runCheck('3 beforetoggle cancel prevents show; errors', async () => ev(() => {
    const p = document.getElementById('pop');
    const cancel = e => { if (e.newState === 'open') e.preventDefault(); };
    p.addEventListener('beforetoggle', cancel);
    p.showPopover();
    const stayed = !p.matches(':popover-open');
    p.removeEventListener('beforetoggle', cancel);
    let e1 = '', e2 = '';
    try { p.hidePopover(); } catch (e) { e1 = e.name; }
    const plain = document.getElementById('plain');
    try { plain.showPopover(); } catch (e) { e2 = e.name; }
    return { ok: stayed && e1 === 'InvalidStateError' && e2 === 'InvalidStateError', stayed, e1, e2 };
  }));
  await runCheck('4 invoker popovertarget click toggles + reflection', async () => {
    const refl = await ev(() => document.getElementById('btn').popoverTargetAction);
    await page.mouse.click(30, 20);
    const opened = await ev(() => document.getElementById('pop').matches(':popover-open'));
    await page.mouse.click(30, 20);
    const closed = await ev(() => !document.getElementById('pop').matches(':popover-open'));
    return { ok: refl === 'toggle' && opened && closed, refl, opened, closed };
  });
  await runCheck('5 auto exclusivity, manual + hint rules', async () => ev(() => {
    const a = document.getElementById('pop'), b = document.getElementById('pop2');
    const m = document.getElementById('manual'), h = document.getElementById('hint');
    m.showPopover(); a.showPopover(); b.showPopover();
    const excl = !a.matches(':popover-open') && b.matches(':popover-open') && m.matches(':popover-open');
    h.showPopover();
    const hintKeepsAuto = b.matches(':popover-open') && h.matches(':popover-open');
    a.showPopover();
    const autoClosesHint = !h.matches(':popover-open') && !b.matches(':popover-open') && a.matches(':popover-open') && m.matches(':popover-open');
    a.hidePopover(); m.hidePopover();
    return { ok: excl && hintKeepsAuto && autoClosesHint, excl, hintKeepsAuto, autoClosesHint };
  }));
  await runCheck('6 light-dismiss outside click; manual stays; inside click stays', async () => {
    await ev(() => { document.getElementById('pop').showPopover(); });
    const r = await ev(() => { const b = document.getElementById('pop').getBoundingClientRect(); return { x: b.left + b.width / 2, y: b.top + b.height / 2 }; });
    await page.mouse.click(r.x, r.y);
    const inside = await ev(() => document.getElementById('pop').matches(':popover-open'));
    await ev(() => document.getElementById('manual').showPopover());
    await page.mouse.click(20, 75);
    const after = await ev(() => ({
      auto: document.getElementById('pop').matches(':popover-open'),
      manual: document.getElementById('manual').matches(':popover-open'),
    }));
    await ev(() => document.getElementById('manual').hidePopover());
    return { ok: inside && !after.auto && after.manual, inside, ...after };
  });
  await runCheck('7 Esc closes topmost popover before modal dialog', async () => {
    await ev(() => { document.getElementById('dlg').showModal(); document.getElementById('pop').showPopover(); });
    await page.keyboard.press('Escape');
    const s1 = await ev(() => ({ pop: document.getElementById('pop').matches(':popover-open'), dlg: document.getElementById('dlg').open }));
    await page.keyboard.press('Escape');
    const s2 = await ev(() => document.getElementById('dlg').open);
    return { ok: !s1.pop && s1.dlg && !s2, s1, s2 };
  });
  await runCheck('8 top layer stacking + backdrop + open screenshot differs', async () => {
    const shotClosed = await page.screenshot();
    await ev(() => { document.getElementById('pop').showPopover(); document.getElementById('manual').showPopover(); });
    const info = await ev(() => {
      const m = document.getElementById('manual');
      const r = m.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return { hitManual: hit === m || m.contains(hit), hitId: hit && hit.id };
    });
    const shotOpen = await page.screenshot();
    await ev(() => { document.getElementById('pop').hidePopover(); document.getElementById('manual').hidePopover(); });
    return { ok: info.hitManual && !shotClosed.equals(shotOpen), ...info, differs: !shotClosed.equals(shotOpen) };
  });

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m262] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
