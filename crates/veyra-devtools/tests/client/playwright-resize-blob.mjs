// Gate: ResizeObserver + blob URL M198 (Playwright CDP).
// Twin: puppeteer-resize-blob-bidi.mjs.
// Usage: node playwright-resize-blob.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  if (req.url.startsWith('/worker.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = (e) => {
      // Worker fetch does not exist in Veyra (pre-M198 honest
      // absence); createObjectURL does, and the registry is
      // shared with the page.
      const out = [typeof URL.createObjectURL, typeof fetch];
      out.push(URL.createObjectURL(new Blob(['from-worker'], { type: 'text/plain' })));
      postMessage(out.join('|'));
    };`);
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><style>body{margin:0}</style><body>
    <div id="box" style="width:100px;height:40px;padding:10px;border:5px solid black"></div>
    <div id="half" style="width:50%;height:10px"></div>
    </body>`);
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
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[resize-blob] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  await page.setViewportSize({ width: 800, height: 600 });
  await page.goto(origin + '/');
  const ev = (expr) => page.evaluate(expr);
  await runCheck('1 RO surface + validation', async () => {
    const v = await ev(() => {
      const o = new ResizeObserver(() => {});
      let bad1 = '', bad2 = '', bad3 = '';
      try { new ResizeObserver(42); } catch (e) { bad1 = e.name; }
      try { o.observe(document); } catch (e) { bad2 = e.name; }
      try { o.observe(document.getElementById('box'), { box: 'nope' }); } catch (e) { bad3 = e.name; }
      return [typeof ResizeObserver, Object.prototype.toString.call(o),
        o instanceof ResizeObserver, bad1, bad2, bad3].join('|');
    });
    return { ok: v === 'function|[object ResizeObserver]|true|TypeError|TypeError|TypeError', v };
  });
  await runCheck('2 initial async + entry shapes (padding/border)', async () => {
    const v = await ev(async () => {
      const el = document.getElementById('box');
      let sync = 'none';
      const seen = new Promise((res) => {
        const o = new ResizeObserver((entries, obs) => {
          const e = entries[0];
          res([entries.length, e.target === el, e.contentRect.x, e.contentRect.y,
            e.contentRect.width, e.contentRect.height,
            e.borderBoxSize[0].inlineSize, e.borderBoxSize[0].blockSize,
            e.contentBoxSize[0].inlineSize, e.devicePixelContentBoxSize[0].inlineSize,
            Object.isFrozen(e.borderBoxSize), obs === o,
            e.contentRect instanceof DOMRectReadOnly].join('|'));
          o.disconnect();
        });
        o.observe(el);
        sync = 'pending';
      });
      const got = await Promise.race([seen, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
      return sync + '|' + got;
    });
    return { ok: v === 'pending|1|true|15|15|100|40|130|70|100|100|true|true|true', v };
  });
  await runCheck('3 callback on style resize', async () => {
    const v = await ev(async () => {
      const el = document.getElementById('box');
      const widths = [];
      const done = new Promise((res) => {
        const o = new ResizeObserver((entries) => {
          widths.push(entries[0].contentRect.width);
          if (widths.length === 2) { o.disconnect(); res(); }
        });
        o.observe(el);
        setTimeout(() => { el.style.width = '160px'; }, 50);
      });
      await Promise.race([done, new Promise((r) => setTimeout(r, 3000))]);
      el.style.width = '100px';
      return widths.join(',');
    });
    return { ok: v === '100,160', v };
  });
  await runCheck('4 border-box option vs content-box on padding change', async () => {
    const v = await ev(async () => {
      const el = document.getElementById('box');
      const counts = { content: 0, border: 0, borderSize: 0 };
      const oc = new ResizeObserver(() => { counts.content += 1; });
      const ob = new ResizeObserver((entries) => {
        counts.border += 1;
        counts.borderSize = entries[0].borderBoxSize[0].inlineSize;
      });
      oc.observe(el);
      ob.observe(el, { box: 'border-box' });
      await new Promise((r) => setTimeout(r, 200));
      el.style.padding = '20px';
      await new Promise((r) => setTimeout(r, 400));
      oc.disconnect(); ob.disconnect();
      el.style.padding = '10px';
      return [counts.content, counts.border, counts.borderSize].join('|');
    });
    return { ok: v === '1|2|150', v };
  });
  await runCheck('5 unobserve/disconnect stop delivery', async () => {
    const v = await ev(async () => {
      const el = document.getElementById('box');
      let n = 0;
      const o = new ResizeObserver(() => { n += 1; });
      o.observe(el);
      o.unobserve(el);
      await new Promise((r) => setTimeout(r, 200));
      const afterUnobserve = n;
      o.observe(el);
      o.disconnect();
      await new Promise((r) => setTimeout(r, 200));
      return afterUnobserve + '|' + n;
    });
    return { ok: v === '0|0', v };
  });
  await runCheck('6 loop: undelivered error + continued delivery', async () => {
    const v = await ev(async () => {
      const el = document.getElementById('box');
      const errors = [];
      const onErr = (e) => errors.push(e.message);
      addEventListener('error', onErr);
      let n = 0;
      const o = new ResizeObserver(() => {
        n += 1;
        if (n < 4) el.style.width = (100 + n * 10) + 'px';
        else o.disconnect();
      });
      o.observe(el);
      await new Promise((r) => setTimeout(r, 800));
      removeEventListener('error', onErr);
      el.style.width = '100px';
      return n + '|' + errors.filter((m) => m.includes('ResizeObserver loop')).length;
    });
    const [n, errs] = v.split('|').map(Number);
    return { ok: n >= 4 && errs >= 1, v };
  });
  await runCheck('7 viewport resize fires RO', async () => {
    await ev(() => {
      window.__half = [];
      window.__halfObs = new ResizeObserver((entries) => {
        window.__half.push(Math.round(entries[0].contentRect.width));
      });
      window.__halfObs.observe(document.getElementById('half'));
    });
    await page.waitForTimeout(300);
    await page.setViewportSize({ width: 600, height: 600 });
    await page.waitForTimeout(500);
    const v = await ev(() => {
      window.__halfObs.disconnect();
      return window.__half.join(',');
    });
    await page.setViewportSize({ width: 800, height: 600 });
    return { ok: v === '400,300', v };
  });
  await runCheck('8 blob create shape + fetch text/MIME/status/url', async () => {
    const v = await ev(async () => {
      const url = URL.createObjectURL(new Blob(['hello blob'], { type: 'text/plain' }));
      window.__blobUrl = url;
      const r = await fetch(url);
      const text = await r.text();
      return [url.startsWith('blob:' + location.origin + '/'), r.status,
        r.headers.get('content-type'), text, r.url === url, r.type].join('|');
    });
    return { ok: v === 'true|200|text/plain|hello blob|true|basic', v };
  });
  await runCheck('9 blob fetch bytes + HEAD + POST rejects + bad arg', async () => {
    const v = await ev(async () => {
      const url = URL.createObjectURL(new Blob([new Uint8Array([1, 2, 250])], { type: 'application/octet-stream' }));
      const buf = new Uint8Array(await (await fetch(url)).arrayBuffer());
      const head = await fetch(url, { method: 'HEAD' });
      const headText = await head.text();
      let post = '';
      try { await fetch(url, { method: 'POST', body: 'x' }); post = 'ok'; } catch (e) { post = e.name; }
      let bad = '';
      try { URL.createObjectURL({}); } catch (e) { bad = e.name; }
      return [[...buf].join(','), head.status, head.headers.get('content-length'),
        headText === '', post, bad].join('|');
    });
    return { ok: v === '1,2,250|200|3|true|TypeError|TypeError', v };
  });
  await runCheck('10 revoke + unknown blob URL reject honestly', async () => {
    const v = await ev(async () => {
      const url = URL.createObjectURL(new Blob(['gone']));
      URL.revokeObjectURL(url);
      let revoked = '';
      try { await fetch(url); revoked = 'ok'; } catch (e) { revoked = e.name; }
      let unknown = '';
      try { await fetch('blob:' + location.origin + '/00000000-0000-4000-8000-000000000000'); unknown = 'ok'; }
      catch (e) { unknown = e.name; }
      URL.revokeObjectURL(url); // double revoke: silent no-op
      return revoked + '|' + unknown;
    });
    return { ok: v === 'TypeError|TypeError', v };
  });
  await runCheck('11 XHR blob GET + revoked XHR error', async () => {
    const v = await ev(async () => {
      const xhrGet = (url) => new Promise((res) => {
        const x = new XMLHttpRequest();
        x.open('GET', url);
        x.onload = () => res([x.status, x.responseText, x.getResponseHeader('content-type')].join('|'));
        x.onerror = () => res('error|' + x.status);
        x.send();
      });
      const url = URL.createObjectURL(new Blob(['xhr-blob'], { type: 'text/x-test' }));
      const ok = await xhrGet(url);
      URL.revokeObjectURL(url);
      const gone = await xhrGet(url);
      return ok + '|' + gone;
    });
    return { ok: v === '200|xhr-blob|text/x-test|error|0', v };
  });
  await runCheck('12 dynamic img blob loads (M211)', async () => {
    const v = await ev(async () => {
      const url = URL.createObjectURL(new Blob(['<svg xmlns="http://www.w3.org/2000/svg"/>'], { type: 'image/svg+xml' }));
      const img = document.createElement('img');
      img.src = url;
      document.body.appendChild(img);
      await new Promise((r) => setTimeout(r, 300));
      const out = [img.complete, img.naturalWidth].join('|');
      img.remove();
      return out;
    });
    // M211: dynamic blob img loads (complete; SVG natural 0).
    return { ok: v === 'true|0', v };
  });
  await runCheck('13 blob registry isolated across tabs', async () => {
    const page2 = await ctx.newPage();
    await page2.goto(origin + '/');
    const url = await ev(() => window.__blobUrl);
    const v = await page2.evaluate(async (u) => {
      try { const r = await fetch(u); return 'ok|' + r.status; } catch (e) { return e.name; }
    }, url);
    await page2.close().catch(() => {});
    return { ok: v === 'TypeError', v };
  });
  await runCheck('14 worker createObjectURL + page fetches worker blob (worker fetch absent pin)', async () => {
    const v = await ev(async () => {
      const w = new Worker('/worker.js');
      const reply = new Promise((res) => { w.onmessage = (e) => res(e.data); });
      w.postMessage(window.__blobUrl);
      const data = await Promise.race([reply, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
      w.terminate();
      if (data === 'timeout') return data;
      const [typeofCreate, typeofFetch, workerUrl] = data.split('|');
      const back = await (await fetch(workerUrl)).text();
      return [typeofCreate, typeofFetch, workerUrl.startsWith('blob:'), back].join('|');
    });
    return { ok: v === 'function|undefined|true|from-worker', v };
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
