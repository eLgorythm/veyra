// Gate: WindowProxy tier whitelist M217 (Puppeteer BiDi).
// Twin: playwright-windowproxy.mjs. Usage: node puppeteer-windowproxy-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const listener = `<script>
  window.__msgs = [];
  addEventListener('message', (e) => {
    window.__msgs.push({ data: e.data, origin: e.origin,
      srcIsOpener: e.source !== null && e.source === window.opener,
      srcIsW: e.source !== null && e.source === window.__w,
      srcClosed: e.source ? e.source.closed : null });
  });
</script>`;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><body>page ${req.url}${listener}</body>`);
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
  console.error(`[windowproxy] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  await page.goto(origin + '/');
  const ev = (expr, arg) => page.evaluate(expr, arg);
  let popup = null;

  await runCheck('1 window.open returns proxy, closed/name/focus', async () => {
    const popupP = new Promise((res) => { page.once('popup', res); setTimeout(() => res(null), 10_000); });
    const v = await ev(() => {
      window.__w = window.open('/popup', 'wp1');
      const w = window.__w;
      if (!w) return 'null';
      w.focus(); w.blur();
      return `${typeof w}:${w.closed}:${w.name}:${w.window === w}:${w.self === w}`;
    });
    popup = await popupP;
    await popup.waitForNavigation({ waitUntil: 'load', timeout: 5_000 }).catch(() => {});
    return { ok: v === 'object:false:wp1:true:true', v };
  });

  await runCheck('2 named target reuses same window', async () => {
    const before = (await browser.pages()).length;
    const v = await ev(() => {
      const w2 = window.open('/popup2', 'wp1');
      return `${w2 === window.__w}:${w2.name}`;
    });
    await new Promise((r) => setTimeout(r, 500));
    return { ok: v === 'true:wp1' && (await browser.pages()).length === before, v, pages: (await browser.pages()).length, before };
  });

  await runCheck('3 popup window.opener + window.name', async () => {
    const v = await popup.evaluate(() =>
      `${window.opener !== null}:${window.opener?.closed}:${window.name}:${window.closed}`);
    return { ok: v === 'true:false:wp1:false', v };
  });

  await runCheck('4 opener -> popup postMessage', async () => {
    await ev((o) => { window.__w.postMessage({ hello: 'popup' }, o); }, origin);
    const v = await popup.evaluate(async () => {
      for (let i = 0; i < 50 && window.__msgs.length === 0; i++) {
        await new Promise((r) => setTimeout(r, 100));
      }
      const m = window.__msgs[0];
      return m ? `${m.data.hello}:${m.origin}:${m.srcIsOpener}:${m.srcClosed}` : 'none';
    });
    return { ok: v === `popup:${origin}:true:false`, v };
  });

  await runCheck('5 popup -> opener postMessage, source identity', async () => {
    await popup.evaluate((o) => { window.opener.postMessage('back', o); }, origin);
    const v = await ev(async () => {
      for (let i = 0; i < 50 && window.__msgs.length === 0; i++) {
        await new Promise((r) => setTimeout(r, 100));
      }
      const m = window.__msgs[0];
      return m ? `${m.data}:${m.origin}:${m.srcIsW}` : 'none';
    });
    return { ok: v === `back:${origin}:true`, v };
  });

  await runCheck('6 noopener returns null, popup opener null', async () => {
    // BiDi/Puppeteer emits no 'popup' for a noopener window
    // (no opener linkage); find it via browser.pages().
    const beforePages = await browser.pages();
    const v = await ev(() => String(window.open('/popup', 'wp2', 'noopener')));
    let p2 = null;
    for (let i = 0; i < 50 && !p2; i++) {
      const now = await browser.pages();
      p2 = now.find((pg) => !beforePages.includes(pg)) || null;
      if (!p2) await new Promise((r) => setTimeout(r, 200));
    }
    await p2.waitForNavigation({ waitUntil: 'load', timeout: 5_000 }).catch(() => {});
    const opener = await p2.evaluate(() => String(window.opener));
    await p2.close().catch(() => {});
    return { ok: v === 'null' && opener === 'null', v, opener };
  });

  await runCheck('7 whitelist boundary: document throws, location same-origin', async () => {
    const v = await ev(() => {
      let doc = 'none';
      try { void window.__w.document; } catch (e) { doc = e.name; }
      let other = 'none';
      try { void window.__w.alert; } catch (e) { other = e.name; }
      return `${doc}:${other}:${window.__w.location.href}`;
    });
    return { ok: v === `SecurityError:SecurityError:${origin}/popup2`, v };
  });

  await runCheck('8 w.close() flips closed', async () => {
    const v = await ev(async () => {
      window.__w.close();
      const immediate = window.__w.closed;
      await new Promise((r) => setTimeout(r, 300));
      return `${immediate}:${window.__w.closed}`;
    });
    return { ok: v === 'true:true', v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) {
  console.error(`[windowproxy] ${e.message}`);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
process.exit(code);
