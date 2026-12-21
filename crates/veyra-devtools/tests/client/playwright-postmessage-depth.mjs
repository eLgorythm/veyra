// Gate: postMessage/MessagePort kedalaman lintas frame (Playwright CDP) (T9-04).
// Twin of puppeteer-postmessage-depth-bidi.mjs.
// Usage: node playwright-postmessage-depth.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const recorder = `<script>
window.__msgs = [];
addEventListener('message', (e) => {
  window.__msgs.push({ data: e.data && e.data.ab instanceof ArrayBuffer
      ? 'AB:' + [...new Uint8Array(e.data.ab)].join(',') : e.data, origin: e.origin,
    portsLen: e.ports ? e.ports.length : -1 });
  if (e.data === 'chain-1') window.parent.postMessage('chain-2', '*');
  if (e.data && e.data.relay) {
    // re-transfer: forward received port to parent (hop 2)
    window.parent.postMessage({ relayed: true }, '*', e.ports);
  }
});
</script>`;
const srv = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  if (url.pathname === '/child.html') {
    return res.end(`<!doctype html><title>Child</title><body>c${recorder}</body>`);
  }
  res.end(`<!doctype html><title>Main</title><body>
    <iframe id=a src="/child.html"></iframe>
    <iframe id=b src="/child.html"></iframe>
    <iframe id=sd srcdoc="<title>S</title><script>addEventListener('message',function(e){parent.postMessage({srcdocGot:e.data,origin:e.origin},'*')})</script>"></iframe>
    <iframe id=bl src="about:blank"></iframe>
    ${recorder}</body>`);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
// Per-check isolation (negctl fail-fast lesson M194): a throwing
// check records FAIL and the rest still run.
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[pm-depth] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30_000);

  await page.goto(origin + '/');
  await sleep(1000);
  const frames = () => page.frames();
  const childFrames = () => frames().filter((f) => f.url().includes('/child.html'));
  const msgsOf = async (fr) => fr.evaluate(() => window.__msgs).catch(() => null);
  const waitFor = async (fn, n = 40) => {
    for (let i = 0; i < n; i++) { const v = await fn(); if (v) return v; await sleep(100); }
    return null;
  };
  await runCheck('1 sibling frames[i] post dua arah', async () => {
    const [fa, fb] = childFrames();
    await fa.evaluate(() => window.parent.frames[1].postMessage('a-to-b', '*'));
    const gotB = await waitFor(async () => {
      const m = await msgsOf(fb);
      return m?.some((x) => x.data === 'a-to-b' && x.origin === origin) ? m : null;
    });
    await fb.evaluate(() => window.parent.frames[0].postMessage('b-to-a', '*'));
    const gotA = await waitFor(async () => {
      const m = await msgsOf(fa);
      return m?.some((x) => x.data === 'b-to-a' && x.origin === origin) ? m : null;
    });
    return { ok: !!gotB && !!gotA, gotB: gotB?.map((x) => x.data), gotA: gotA?.map((x) => x.data) };
  });
  await runCheck('2 rantai reply child->parent->child', async () => {
    const [fa] = childFrames();
    await page.evaluate(() => {
      window.__chain = [];
      addEventListener('message', (e) => {
        if (e.data === 'chain-2') {
          window.__chain.push('parent-got-2');
          document.getElementById('a').contentWindow.postMessage('chain-3', '*');
        }
      });
      document.getElementById('a').contentWindow.postMessage('chain-1', '*');
    });
    const got = await waitFor(async () => {
      const m = await msgsOf(fa);
      return m?.some((x) => x.data === 'chain-3') ? m : null;
    });
    const chain = await page.evaluate(() => window.__chain);
    return { ok: !!got && chain.includes('parent-got-2'), chain };
  });
  await runCheck('3 re-transfer port hop kedua (child relay ke parent)', async () => {
    const v = await page.evaluate(async () => {
      const ch = new MessageChannel();
      const received = new Promise((res) => {
        const h = (e) => {
          if (e.data && e.data.relayed) {
            removeEventListener('message', h);
            const p = e.ports[0];
            p.onmessage = (ev) => res(ev.data);
            p.start && p.start();
          }
        };
        addEventListener('message', h);
        setTimeout(() => res('timeout'), 3000);
      });
      document.getElementById('a').contentWindow.postMessage({ relay: true }, '*', [ch.port2]);
      await new Promise((r) => setTimeout(r, 300));
      ch.port1.postMessage('through-relay');
      return received;
    });
    return { ok: v === 'through-relay', v };
  });
  await runCheck('4 post ke port sesudah close penerima di-drop', async () => {
    const v = await page.evaluate(async () => {
      const ch = new MessageChannel();
      const got = [];
      ch.port2.onmessage = (e) => got.push(e.data);
      ch.port1.postMessage('before');
      await new Promise((r) => setTimeout(r, 250));
      ch.port2.close();
      ch.port1.postMessage('after');
      await new Promise((r) => setTimeout(r, 250));
      return got.join(',');
    });
    return { ok: v === 'before', v };
  });
  await runCheck('5 origin srcdoc mewarisi creator', async () => {
    await page.evaluate(() => {
      window.__srcdoc = null;
      addEventListener('message', (e) => {
        if (e.data && e.data.srcdocGot) window.__srcdoc = e.data;
      });
      document.getElementById('sd').contentWindow.postMessage('hello-srcdoc', '*');
    });
    const got = await waitFor(async () => page.evaluate(() => window.__srcdoc));
    return { ok: got?.srcdocGot === 'hello-srcdoc' && got?.origin === origin, got, origin };
  });
  await runCheck('6 origin about:blank mewarisi creator', async () => {
    const bl = frames().find((f) => f.url() === 'about:blank');
    if (!bl) return { ok: false, detail: 'no about:blank frame: ' + frames().map((f) => f.url()).join(',') };
    await page.evaluate(() => {
      window.__blank = null;
      addEventListener('message', (e) => {
        if (e.data === 'from-blank') window.__blank = e.origin;
      });
    });
    await bl.evaluate(() => { window.parent.postMessage('from-blank', '*'); });
    const got = await waitFor(async () => page.evaluate(() => window.__blank));
    return { ok: got === origin, got, origin };
  });
  await runCheck('7 transfer ArrayBuffer via window.postMessage neuter pengirim', async () => {
    const [fa] = childFrames();
    const before = (await msgsOf(fa))?.length ?? 0;
    const sender = await page.evaluate(() => {
      const ab = new Uint8Array([1, 2, 3]).buffer;
      document.getElementById('a').contentWindow.postMessage({ ab }, '*', [ab]);
      return ab.byteLength;
    });
    const got = await waitFor(async () => {
      const m = await msgsOf(fa);
      return m && m.length > before ? m[m.length - 1] : null;
    });
    return { ok: sender === 0 && got?.data === 'AB:1,2,3', sender, got: JSON.stringify(got) };
  });
  await runCheck('8 port queue-before-start + start() flush urutan', async () => {
    const v = await page.evaluate(async () => {
      const ch = new MessageChannel();
      ch.port1.postMessage('q1');
      ch.port1.postMessage('q2');
      await new Promise((r) => setTimeout(r, 200));
      const got = [];
      ch.port2.addEventListener('message', (e) => got.push(e.data));
      const beforeStart = got.length;
      ch.port2.start();
      await new Promise((r) => setTimeout(r, 300));
      return [beforeStart, got.join(',')].join('|');
    });
    return { ok: v === '0|q1,q2', v };
  });
  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
