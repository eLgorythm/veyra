// Gate: window/frame postMessage Tier 1 (Puppeteer BiDi) (M191).
// Twin of playwright-postmessage.mjs (same checks).
// Two fixture origins (two ports): same-origin child, cross-origin
// child, nested mid>leaf. Usage: node playwright-postmessage.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const recorder = `<script>
window.__msgs = []; window.__raw = [];
function summarize(d) {
  if (d === undefined) return 'undefined';
  if (typeof d === 'number' && Number.isNaN(d)) return 'NaN';
  if (d instanceof Date) return 'Date:' + d.getTime();
  if (d instanceof ArrayBuffer) return 'AB:' + Array.from(new Uint8Array(d)).join(',');
  // M196: circular payloads are delivered now; summarise to a
  // string so the recorder itself stays serialisable.
  if (d && typeof d === 'object' && d.self === d) return 'circ';
  return d;
}
addEventListener('message', (e) => {
  window.__raw.push(e.data);
  window.__msgs.push({
    data: summarize(e.data), origin: e.origin, type: e.type,
    isTrusted: e.isTrusted, lastEventId: e.lastEventId,
    portsLen: e.ports && e.ports.length,
    sourceIsParent: e.source === window.parent,
    sourceIsTop: e.source === window.top,
    sourceIsSelf: e.source === window,
    instMsg: e instanceof MessageEvent, instEvent: e instanceof Event,
  });
  if (e.data && e.data.ping) window.parent.postMessage({ pong: e.data.ping }, '*');
});
window.__onmsg = 0;
window.onmessage = () => { window.__onmsg++; };
</script>`;

function makeServer(routes) {
  return http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    const body = routes[url.pathname];
    res.end(body !== undefined ? body : '<!doctype html><title>404</title>');
  });
}
const serverB = makeServer({
  '/xchild.html': `<!doctype html><title>XChild</title><body>x${recorder}</body>`,
});
await new Promise((r) => serverB.listen(0, '127.0.0.1', r));
const originB = `http://127.0.0.1:${serverB.address().port}`;
const serverA = makeServer({
  '/child.html': `<!doctype html><title>Child</title><body>c${recorder}</body>`,
  '/leaf.html': `<!doctype html><title>Leaf</title><body>l${recorder}</body>`,
  '/mid.html': `<!doctype html><title>Mid</title><body><iframe id=leaf src="/leaf.html"></iframe>${recorder}</body>`,
});
await new Promise((r) => serverA.listen(0, '127.0.0.1', r));
const originA = `http://127.0.0.1:${serverA.address().port}`;
// Main page served dynamically (needs both origins).
serverA.removeAllListeners('request');
serverA.on('request', (req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  if (url.pathname === '/') {
    return res.end(`<!doctype html><title>Main</title><body>
      <iframe id=same src="/child.html"></iframe>
      <iframe id=cross src="${originB}/xchild.html"></iframe>
      <iframe id=mid src="/mid.html"></iframe>${recorder}</body>`);
  }
  const pages = {
    '/child.html': `<!doctype html><title>Child</title><body>c${recorder}</body>`,
    '/leaf.html': `<!doctype html><title>Leaf</title><body>l${recorder}</body>`,
    '/mid.html': `<!doctype html><title>Mid</title><body><iframe id=leaf src="/leaf.html"></iframe>${recorder}</body>`,
  };
  res.end(pages[url.pathname] || '<!doctype html><title>404</title>');
});

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, r) => {
  const ok = r?.ok === true;
  results.push({ name, ok });
  console.error(`[postmessage] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  try {
    await page.goto(originA + '/', { timeout: 30_000 });
    await sleep(1200);
    const frame = (frag) => page.frames().find((fr) => fr.url().includes(frag));
    const child = frame('/child.html'), xchild = frame('/xchild.html');
    const mid = frame('/mid.html'), leaf = frame('/leaf.html');
    const msgs = async (fr) => fr.evaluate(() => window.__msgs).catch(() => null);
    const waitMsgs = async (fr, n) => {
      for (let i = 0; i < 40; i++) { const m = await msgs(fr); if (m && m.length >= n) return m; await sleep(100); }
      return msgs(fr);
    };

    record('1 postMessage exists own+proxy+cross-origin', await page.evaluate(() => ({
      ok: typeof window.postMessage === 'function'
        && typeof document.getElementById('same').contentWindow.postMessage === 'function'
        && typeof document.getElementById('cross').contentWindow.postMessage === 'function',
    })).catch((e) => ({ ok: false, detail: e.message })));

    // 2 self-post async order + event shape
    const selfOrder = await page.evaluate(async () => {
      const order = [];
      const p = new Promise((res) => {
        const h = (e) => { if (e.data === 'self-1') { order.push('handler'); removeEventListener('message', h); res(e); } };
        addEventListener('message', h);
      });
      window.postMessage('self-1', '*');
      order.push('sync');
      Promise.resolve().then(() => order.push('microtask'));
      const e = await p;
      return { order, origin: e.origin, sourceIsSelf: e.source === window, isTrusted: e.isTrusted,
        instMsg: e instanceof MessageEvent, instEvent: e instanceof Event, type: e.type,
        lastEventId: e.lastEventId, portsLen: e.ports.length };
    }).catch((e) => ({ error: e.message }));
    record('2 self-post async after sync+microtask, event shape', {
      ok: JSON.stringify(selfOrder.order) === '["sync","microtask","handler"]'
        && selfOrder.origin === originA && selfOrder.sourceIsSelf && selfOrder.isTrusted
        && selfOrder.instMsg && selfOrder.instEvent && selfOrder.type === 'message'
        && selfOrder.lastEventId === '' && selfOrder.portsLen === 0,
      detail: JSON.stringify(selfOrder),
    });

    // 3 parent -> same-origin child (exact origin), onmessage + listener
    await page.evaluate((o) => document.getElementById('same').contentWindow.postMessage({ hello: [1, 'two', null] }, o), originA);
    const childMsgs = await waitMsgs(child, 1);
    const childOn = await child.evaluate(() => window.__onmsg).catch(() => -1);
    record('3 parent->child same-origin exact targetOrigin', {
      ok: childMsgs?.[0]?.data?.hello?.[1] === 'two' && childMsgs[0].origin === originA
        && childMsgs[0].sourceIsParent && childMsgs[0].isTrusted && childOn >= 1,
      detail: JSON.stringify(childMsgs?.[0]) + ' onmsg=' + childOn,
    });

    // 4 child -> parent, source identity in parent realm
    await child.evaluate(() => window.parent.postMessage('from-child', '*'));
    const parentMsgs = await waitMsgs(page.mainFrame(), 2);
    const srcCheck = await page.evaluate(() => {
      // last message source identity was recorded via a fresh listener below
      return true;
    });
    record('4 child->parent data+origin', {
      ok: parentMsgs?.some((m) => m.data === 'from-child' && m.origin === originA),
      detail: JSON.stringify(parentMsgs),
    });
    await page.evaluate(() => {
      window.__id2 = 'pending';
      addEventListener('message', (e) => {
        if (e.data === 'id2') window.__id2 = e.source === document.getElementById('same').contentWindow;
      });
    });
    await child.evaluate(() => window.parent.postMessage('id2', '*'));
    await sleep(600);
    const id2 = await page.evaluate(() => window.__id2);
    record('4b event.source === iframe.contentWindow in parent', { ok: id2 === true, detail: String(id2) });

    // 5 cross-origin both ways
    await page.evaluate((o) => document.getElementById('cross').contentWindow.postMessage('to-cross', o), originB);
    const xMsgs = await waitMsgs(xchild, 1);
    record('5 parent->cross-origin child exact origin', {
      ok: xMsgs?.[0]?.data === 'to-cross' && xMsgs[0].origin === originA && xMsgs[0].sourceIsParent,
      detail: JSON.stringify(xMsgs?.[0]),
    });
    await page.evaluate(() => {
      window.__cross = null;
      addEventListener('message', (e) => {
        if (e.data === 'from-cross') window.__cross = { origin: e.origin, src: e.source === document.getElementById('cross').contentWindow };
      });
    });
    await xchild.evaluate(() => window.parent.postMessage('from-cross', '*'));
    await sleep(600);
    const cr = await page.evaluate(() => window.__cross);
    record('5b cross-origin child->parent origin+source', { ok: cr?.origin === originB && cr?.src === true, detail: JSON.stringify(cr) });

    // 6 targetOrigin mismatch drops; "/" same ok, "/" cross drops
    const before = (await msgs(child)).length;
    const xBefore = (await msgs(xchild)).length;
    await page.evaluate((o) => {
      document.getElementById('same').contentWindow.postMessage('wrong-origin', o);
      document.getElementById('cross').contentWindow.postMessage('slash-cross', '/');
      document.getElementById('same').contentWindow.postMessage('slash-same', '/');
    }, originB);
    await sleep(700);
    const childAfter = await msgs(child);
    const xAfter = await msgs(xchild);
    record('6 mismatch + "/" cross dropped, "/" same delivered', {
      ok: childAfter.length === before + 1 && childAfter[childAfter.length - 1].data === 'slash-same'
        && xAfter.length === xBefore,
      detail: `child ${before}->${childAfter.length} x ${xBefore}->${xAfter.length}`,
    });

    // 7 options object form
    await page.evaluate((o) => document.getElementById('same').contentWindow.postMessage('opts', { targetOrigin: o }), originA);
    const optsMsgs = await waitMsgs(child, before + 2);
    record('7 options {targetOrigin} form', {
      ok: optsMsgs?.some((m) => m.data === 'opts'),
      detail: JSON.stringify(optsMsgs?.map((m) => m.data)),
    });

    // 8 error surface
    const errs = await page.evaluate(() => {
      const out = {};
      const cw = document.getElementById('same').contentWindow;
      try { cw.postMessage('x'); out.missing = 'no-throw'; } catch (e) { out.missing = e.name; }
      try { cw.postMessage('x', {}); out.noMember = 'no-throw'; } catch (e) { out.noMember = e.name; }
      try { cw.postMessage('x', '::not a url::'); out.invalid = 'no-throw'; } catch (e) { out.invalid = e.name; }
      try { cw.postMessage(() => {}, '*'); out.fn = 'no-throw'; } catch (e) { out.fn = e.name; }
      try { cw.postMessage(Symbol('s'), '*'); out.sym = 'no-throw'; } catch (e) { out.sym = e.name; }
      try { const c = {}; c.self = c; cw.postMessage(c, '*'); out.circ = 'ok'; } catch (e) { out.circ = e.name; }
      return out;
    }).catch((e) => ({ error: e.message }));
    record('8 TypeError/SyntaxError/DataCloneError surface', {
      ok: errs.missing === 'TypeError' && errs.noMember === 'TypeError' && errs.invalid === 'SyntaxError'
        && errs.fn === 'DataCloneError' && errs.sym === 'DataCloneError' && errs.circ === 'ok',
      detail: JSON.stringify(errs),
    });

    // 9 clone fidelity + isolation
    await page.evaluate(() => {
      const cw = document.getElementById('same').contentWindow;
      const payload = { u: undefined, nan: NaN, inf: Infinity, neg: -0, nested: { a: [1, { b: 2 }] } };
      cw.postMessage(payload, '*');
      payload.nested.a[1].b = 99;
      cw.postMessage(new Date(1234567890), '*');
      cw.postMessage(new Uint8Array([7, 8, 9]).buffer, '*');
      cw.postMessage(undefined, '*');
    });
    const cloneMsgs = await waitMsgs(child, before + 7);
    const tail = cloneMsgs.slice(-4);
    const rawCheck = await child.evaluate(() => {
      const d = window.__raw[window.__raw.length - 4];
      return { hasU: 'u' in d, uUndef: d.u === undefined, nan: Number.isNaN(d.nan),
        inf: d.inf === Infinity, negZero: Object.is(d.neg, -0), isolated: d.nested.a[1].b === 2 };
    }).catch((e) => ({ error: e.message }));
    record('9 clone fidelity undefined/NaN/Inf/Date/ArrayBuffer + isolation', {
      ok: rawCheck.hasU && rawCheck.uUndef && rawCheck.nan && rawCheck.inf && rawCheck.negZero && rawCheck.isolated
        && tail[1]?.data === 'Date:1234567890' && tail[2]?.data === 'AB:7,8,9'
        && tail[3]?.data === 'undefined',
      detail: JSON.stringify(rawCheck) + ' ' + JSON.stringify(tail.map((m) => m.data)),
    });

    // 10 nested leaf -> top, leaf -> parent(mid), parent -> leaf via frames
    await leaf.evaluate(() => { window.top.postMessage('leaf-to-top', '*'); window.parent.postMessage('leaf-to-mid', '*'); });
    const midMsgs = await waitMsgs(mid, 1);
    const topMsgs = await waitMsgs(page.mainFrame(), 5);
    record('10 nested leaf->mid + leaf->top', {
      ok: midMsgs?.some((m) => m.data === 'leaf-to-mid' && m.sourceIsParent === false)
        && topMsgs?.some((m) => m.data === 'leaf-to-top' && m.origin === originA),
      detail: JSON.stringify(midMsgs?.map((m) => m.data)) + ' top=' + JSON.stringify(topMsgs?.map((m) => m.data)),
    });
    await page.evaluate(() => {
      document.getElementById('mid').contentWindow.frames[0].postMessage('top-to-leaf', '*');
    });
    const leafMsgs = await waitMsgs(leaf, 1);
    record('10b top->leaf via mid.frames[0], source is top', {
      ok: leafMsgs?.[0]?.data === 'top-to-leaf' && leafMsgs[0].sourceIsTop === true,
      detail: JSON.stringify(leafMsgs?.[0]),
    });

    // 11 sibling via parent.frames[i] (child -> cross sibling)
    const xBefore2 = (await msgs(xchild)).length;
    await child.evaluate(() => window.parent.frames[1].postMessage('sibling', '*'));
    const xSibling = await waitMsgs(xchild, xBefore2 + 1);
    record('11 sibling via parent.frames[1]', {
      ok: xSibling?.some((m) => m.data === 'sibling' && m.origin === originA),
      detail: JSON.stringify(xSibling?.map((m) => m.data)),
    });

    // 12 FIFO
    const fifoBefore = (await msgs(child)).length;
    await page.evaluate(() => {
      const cw = document.getElementById('same').contentWindow;
      cw.postMessage('fifo-1', '*'); cw.postMessage('fifo-2', '*'); cw.postMessage('fifo-3', '*');
    });
    const fifoMsgs = await waitMsgs(child, fifoBefore + 3);
    record('12 FIFO order', {
      ok: JSON.stringify(fifoMsgs.slice(-3).map((m) => m.data)) === '["fifo-1","fifo-2","fifo-3"]',
      detail: JSON.stringify(fifoMsgs.slice(-3).map((m) => m.data)),
    });

    // 13 MessageEvent ctor defaults
    const ctor = await page.evaluate(() => {
      const e = new MessageEvent('message', { data: 42, origin: 'https://example.com' });
      return { data: e.data, origin: e.origin, type: e.type, source: e.source,
        lastEventId: e.lastEventId, portsLen: e.ports.length,
        instMsg: e instanceof MessageEvent, instEvent: e instanceof Event };
    }).catch((e) => ({ error: e.message }));
    record('13 MessageEvent ctor defaults', {
      ok: ctor.data === 42 && ctor.origin === 'https://example.com' && ctor.type === 'message'
        && ctor.source === null && ctor.lastEventId === '' && ctor.portsLen === 0
        && ctor.instMsg && ctor.instEvent,
      detail: JSON.stringify(ctor),
    });
  } finally { await browser.close(); }
} catch (e) {
  console.error(`[postmessage] ERROR ${e.message}`);
  code = 1;
} finally {
  server.kill();
  serverA.close();
  serverB.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
