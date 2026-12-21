// M178 gate (CDP twin) — WebSocket binary-frame delivery (chain
// item 22): incoming binary delivered as Blob (binaryType
// "blob", default) or ArrayBuffer ("arraybuffer") per
// binaryType at delivery time; send() accepts Blob /
// ArrayBuffer / typed arrays / DataView; bufferedAmount
// accounts queued bytes; invalid binaryType assignment is
// ignored (WebIDL enum). M82 dropped incoming binary and
// send() was string-only.
//
// Fixture: loopback http page + ws echo server on a different
// port (the M82 shape; binary echo included, "send-binary"
// answers one binary frame, "send-empty-binary" an empty one).
// No live network.
//
// Checks (13), same names as the BiDi twin; summary JSON on
// stdout, per-check lines on stderr, exit 0/1, all checks run
// even if an earlier one fails (every evaluate total).
// Negctl vs the M177 binary: discriminating checks 1-12 fail
// there (binary dropped / send rejects / binaryType throws);
// nondiscriminating [13] passes there too (text echo sanity).
// `passed` counts discriminating checks only.
//
// Usage: node playwright-websocket-binary.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';
import { WebSocketServer } from 'ws';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!doctype html><html><head><title>WebSocketBinary</title></head>' +
  '<body><p>x</p></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const pageUrl = `http://127.0.0.1:${fixture.address().port}/page`;

const wss = new WebSocketServer({ port: 0, host: '127.0.0.1' });
await new Promise((r) => wss.on('listening', r));
const wsUrl = `ws://127.0.0.1:${wss.address().port}/`;
wss.on('connection', (ws) => {
  ws.on('message', (data, isBinary) => {
    if (isBinary) { ws.send(data); return; }
    const text = data.toString();
    if (text === 'send-binary') { ws.send(Buffer.from([0x62, 0x69, 0x6e])); return; }
    if (text === 'send-empty-binary') { ws.send(Buffer.alloc(0)); return; }
    ws.send(text);
  });
});

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const results = [];
const check = (name, r, isDiscriminating) => {
  const ok = r?.ok === true;
  results.push({ name, ok, detail: ok ? '' : String(r?.detail ?? r), discriminating: isDiscriminating });
  console.error(`[websocket-binary] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + String(r?.detail ?? r)}`);
};
const ev = async (page, fn, ...args) => {
  try { return await page.evaluate(fn, ...args); }
  catch (e) { return { ok: false, detail: `evaluate threw: ${e.message}` }; }
};
const waitFor = async (page, expr, arg, ms = 10_000) => {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    try { const v = await page.evaluate(expr, arg); if (v) return v; } catch (e) { /* mid-navigation */ }
    await sleep(50);
  }
  return null;
};

// Install the page-side collector: window.__open(url, binaryType)
// opens a fresh socket, normalizes every message into
// window.__msgs ({kind:'text'|'blob'|'arraybuffer', ...}); Blob
// bytes fill in asynchronously via arrayBuffer().
const installCollector = async (page) => ev(page, () => {
  window.__open = (url, binaryType) => {
    window.__msgs = [];
    window.__opened = false;
    window.__closed = false;
    const ws = new WebSocket(url);
    window.__ws = ws;
    if (binaryType) ws.binaryType = binaryType;
    ws.onopen = () => { window.__opened = true; };
    ws.onclose = () => { window.__closed = true; };
    ws.onmessage = (e) => {
      const d = e.data;
      if (typeof d === 'string') { window.__msgs.push({ kind: 'text', data: d }); return; }
      if (typeof Blob === 'function' && d instanceof Blob) {
        const rec = { kind: 'blob', size: d.size, type: d.type, bytes: null };
        window.__msgs.push(rec);
        d.arrayBuffer().then((ab) => { rec.bytes = Array.from(new Uint8Array(ab)); });
        return;
      }
      if (d instanceof ArrayBuffer) {
        // Materialize bytes only for small payloads; large ones
        // record length + checksum (an 8M-element JS array in
        // the collector would dominate the check).
        const u8 = new Uint8Array(d);
        let sum = 0;
        for (let i = 0; i < u8.length; i++) sum = (sum + u8[i]) >>> 0;
        window.__msgs.push({
          kind: 'arraybuffer', len: u8.length, sum,
          first: u8.length ? u8[0] : null,
          last: u8.length ? u8[u8.length - 1] : null,
          bytes: u8.length <= 1048576 ? Array.from(u8) : null,
        });
        return;
      }
      window.__msgs.push({ kind: typeof d });
    };
    return ws.binaryType;
  };
  return true;
});

const openAndWait = async (page, binaryType) => {
  // Single JSON-string arg: Playwright evaluate takes one arg,
  // and object args do not survive BiDi evaluate serialization.
  await ev(page, (json) => { const a = JSON.parse(json); return window.__open(a.url, a.bt); },
    JSON.stringify({ url: wsUrl, bt: binaryType ?? null }));
  return waitFor(page, () => window.__opened === true);
};
const waitMsgs = async (page, n) =>
  waitFor(page, (count) => window.__msgs.length >= count &&
    window.__msgs.slice(0, count).every((m) => m.kind !== 'blob' || m.bytes !== null) &&
    window.__msgs, n);
const closeWs = async (page) => { await ev(page, () => { try { window.__ws.close(); } catch (e) {} return true; }); };

const CHECKS = [
  {
    name: '1 default binaryType blob; server binary arrives as Blob, bytes exact',
    discriminating: true,
    run: async (page) => {
      const bt = await ev(page, (url) => window.__open(url, null), wsUrl);
      if (bt !== 'blob') return { ok: false, detail: `binaryType=${bt}` };
      if (!await waitFor(page, () => window.__opened === true)) return { ok: false, detail: 'no open' };
      await ev(page, () => { window.__ws.send('send-binary'); return true; });
      const msgs = await waitMsgs(page, 1);
      await closeWs(page);
      const m = msgs && msgs[0];
      const ok = !!m && m.kind === 'blob' && m.size === 3 && m.type === '' &&
        JSON.stringify(m.bytes) === '[98,105,110]';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '2 binaryType arraybuffer; binary arrives as ArrayBuffer, bytes exact',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      await ev(page, () => { window.__ws.send('send-binary'); return true; });
      const msgs = await waitMsgs(page, 1);
      await closeWs(page);
      const m = msgs && msgs[0];
      const ok = !!m && m.kind === 'arraybuffer' &&
        JSON.stringify(m.bytes) === '[98,105,110]';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '3 switching binaryType between frames changes delivery shape',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, null)) return { ok: false, detail: 'no open' };
      await ev(page, () => { window.__ws.send('send-binary'); return true; });
      if (!await waitMsgs(page, 1)) return { ok: false, detail: 'first frame missing' };
      await ev(page, () => { window.__ws.binaryType = 'arraybuffer'; window.__ws.send('send-binary'); return true; });
      const msgs = await waitMsgs(page, 2);
      await closeWs(page);
      const ok = !!msgs && msgs[0].kind === 'blob' && msgs[1].kind === 'arraybuffer';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '4 send(Uint8Array) round-trips byte-exact',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      const sent = await ev(page, () => {
        try { window.__ws.send(new Uint8Array([0, 255, 1, 254, 128])); return 'sent'; }
        catch (e) { return String(e); }
      });
      if (sent !== 'sent') return { ok: false, detail: sent };
      const msgs = await waitMsgs(page, 1);
      await closeWs(page);
      const m = msgs && msgs[0];
      const ok = !!m && JSON.stringify(m.bytes) === '[0,255,1,254,128]';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '5 send(ArrayBuffer) round-trips byte-exact',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      const sent = await ev(page, () => {
        try {
          const ab = new ArrayBuffer(4);
          new Uint8Array(ab).set([9, 8, 7, 6]);
          window.__ws.send(ab);
          return 'sent';
        } catch (e) { return String(e); }
      });
      if (sent !== 'sent') return { ok: false, detail: sent };
      const msgs = await waitMsgs(page, 1);
      await closeWs(page);
      const m = msgs && msgs[0];
      const ok = !!m && JSON.stringify(m.bytes) === '[9,8,7,6]';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '6 send(Blob) round-trips byte-exact',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      const sent = await ev(page, () => {
        try { window.__ws.send(new Blob([new Uint8Array([5, 4, 3]), 'ab'])); return 'sent'; }
        catch (e) { return String(e); }
      });
      if (sent !== 'sent') return { ok: false, detail: sent };
      const msgs = await waitMsgs(page, 1);
      await closeWs(page);
      const m = msgs && msgs[0];
      const ok = !!m && JSON.stringify(m.bytes) === '[5,4,3,97,98]';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '7 send(subarray/DataView with byteOffset) sends only the window',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      const sent = await ev(page, () => {
        try {
          const buf = new Uint8Array([1, 2, 3, 4, 5, 6]);
          window.__ws.send(buf.subarray(2, 5));
          window.__ws.send(new DataView(buf.buffer, 1, 3));
          return 'sent';
        } catch (e) { return String(e); }
      });
      if (sent !== 'sent') return { ok: false, detail: sent };
      const msgs = await waitMsgs(page, 2);
      await closeWs(page);
      const ok = !!msgs && JSON.stringify(msgs[0].bytes) === '[3,4,5]' &&
        JSON.stringify(msgs[1].bytes) === '[2,3,4]';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '8 interleaved text and binary delivered in order',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      await ev(page, () => {
        window.__ws.send('first');
        window.__ws.send(new Uint8Array([42]));
        window.__ws.send('third');
        return true;
      });
      const msgs = await waitMsgs(page, 3);
      await closeWs(page);
      const ok = !!msgs && msgs[0].kind === 'text' && msgs[0].data === 'first' &&
        msgs[1].kind === 'arraybuffer' && JSON.stringify(msgs[1].bytes) === '[42]' &&
        msgs[2].kind === 'text' && msgs[2].data === 'third';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '9 empty binary frame delivered as empty Blob, not dropped',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, null)) return { ok: false, detail: 'no open' };
      await ev(page, () => { window.__ws.send('send-empty-binary'); return true; });
      const msgs = await waitMsgs(page, 1);
      await closeWs(page);
      const m = msgs && msgs[0];
      const ok = !!m && m.kind === 'blob' && m.size === 0 &&
        JSON.stringify(m.bytes) === '[]';
      return { ok, detail: ok ? '' : JSON.stringify(msgs) };
    },
  },
  {
    name: '10 64KiB binary payload round-trips byte-exact (checksum)',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      const sent = await ev(page, () => {
        try {
          const buf = new Uint8Array(65536);
          for (let i = 0; i < buf.length; i++) buf[i] = (i * 31 + 7) & 0xff;
          window.__ws.send(buf);
          return 'sent';
        } catch (e) { return String(e); }
      });
      if (sent !== 'sent') return { ok: false, detail: sent };
      const got = await waitFor(page, () => {
        const m = window.__msgs[0];
        if (!m || m.len === undefined) return null;
        return { len: m.len, sum: m.sum, first: m.first, last: m.last };
      });
      await closeWs(page);
      let expect = 0;
      for (let i = 0; i < 65536; i++) expect = (expect + ((i * 31 + 7) & 0xff)) >>> 0;
      const ok = !!got && got.len === 65536 && got.sum === expect &&
        got.first === 7 && got.last === ((65535 * 31 + 7) & 0xff);
      return { ok, detail: ok ? '' : JSON.stringify(got) };
    },
  },
  {
    name: '11 bufferedAmount reflects queued binary, drains to 0',
    discriminating: true,
    run: async (page) => {
      if (!await openAndWait(page, 'arraybuffer')) return { ok: false, detail: 'no open' };
      // 2MiB cannot be written to the socket in the time between
      // send() returning and the synchronous read in the same
      // evaluate, so a positive reading is honestly assertable;
      // after the echo returns it must be back to exactly 0.
      const during = await ev(page, () => {
        try {
          window.__ws.send(new Uint8Array(2 * 1024 * 1024));
          return window.__ws.bufferedAmount;
        } catch (e) { return String(e); }
      });
      if (typeof during !== 'number' || during <= 0) {
        return { ok: false, detail: `bufferedAmount during=${during}` };
      }
      const echoed = await waitFor(page, () =>
        window.__msgs.length >= 1 &&
        window.__msgs[0].len === 2 * 1024 * 1024, null, 30_000);
      const after = await ev(page, () => window.__ws.bufferedAmount);
      await closeWs(page);
      const ok = !!echoed && after === 0;
      return { ok, detail: ok ? '' : `echoed=${!!echoed} after=${after}` };
    },
  },
  {
    name: '12 invalid binaryType assignment ignored (WebIDL enum)',
    discriminating: true,
    run: async (page) => ev(page, (url) => {
      try {
        const ws = new WebSocket(url);
        const before = ws.binaryType;
        ws.binaryType = 'bogus';
        const afterBogus = ws.binaryType;
        ws.binaryType = 'arraybuffer';
        const afterValid = ws.binaryType;
        ws.close();
        const ok = before === 'blob' && afterBogus === 'blob' && afterValid === 'arraybuffer';
        return { ok, detail: ok ? '' : `${before}/${afterBogus}/${afterValid}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }, wsUrl),
  },
  {
    name: '13 harness sanity: text echo, send(42) throws, close handshake',
    discriminating: false,
    run: async (page) => {
      if (!await openAndWait(page, null)) return { ok: false, detail: 'no open' };
      const threw = await ev(page, () => {
        try { window.__ws.send(42); return 'no-throw'; }
        catch (e) { return e.name; }
      });
      await ev(page, () => { window.__ws.send('hello'); return true; });
      const msgs = await waitMsgs(page, 1);
      await closeWs(page);
      const closed = await waitFor(page, () => window.__closed === true);
      const ok = threw === 'TypeError' && !!msgs && msgs[0].kind === 'text' &&
        msgs[0].data === 'hello' && !!closed;
      return { ok, detail: ok ? '' : `threw=${threw} msgs=${JSON.stringify(msgs)} closed=${closed}` };
    },
  },
];

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
let code = 0;
try {
  const port = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
      10_000,
    );
    const checkPort = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    };
    server.stdout.on('data', checkPort);
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}; stderr=${serverErr}`));
    });
    checkPort();
  });
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(pageUrl, { timeout: 15_000 });
    await installCollector(page);
    for (const c of CHECKS) {
      let r;
      try { r = await c.run(page); } catch (e) { r = { ok: false, detail: `driver threw: ${e.message}` }; }
      check(c.name, r, c.discriminating);
    }
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[websocket-binary] ERROR ${e?.message ?? e}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  wss.close();
  fixture.close();
}

const disc = results.filter((r) => r.discriminating);
const discFailed = disc.filter((r) => !r.ok);
const nonDisc = results.filter((r) => !r.discriminating);
const nonDiscPassed = nonDisc.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: disc.filter((r) => r.ok).length,
  total: 13,
  discriminating: disc.length,
  failed: discFailed.map((r) => r.name),
  nondiscriminating: CHECKS.map((c, i) => (c.discriminating ? null : i + 1)).filter((n) => n !== null),
  nondiscriminatingPassed: nonDiscPassed,
}));
process.exit(failed.length === 0 && code === 0 ? 0 : 1);
