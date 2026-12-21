// M177 gate (CDP twin) — `TextEncoder` / `TextDecoder` (chain
// item 21): UTF-8-only encoder (encode / encodeInto with
// UTF-16 code-unit `read`, code-point-boundary stop, USVString
// lone surrogates -> U+FFFD) and the full WHATWG decoder
// surface (label resolution, RangeError on unknown/replacement
// labels, fatal TypeError + reset, BOM stripping unless
// ignoreBOM, stream:true state, BufferSource input shapes),
// in window AND worker scope.
//
// Fixture: loopback `http` server only (no live network).
// `/page` (plain page), `/te.js` (worker that round-trips
// through both constructors and postMessages the observation).
//
// Checks (18), same names as the BiDi twin
// `puppeteer-text-encoding-bidi.mjs`; each check passes only when the behavior
// holds on its driver. Summary JSON on stdout, per-check
// lines on stderr, exit 0/1, all checks run even if an
// earlier one fails (every evaluate total, try/catch —
// M157 gate-totality).
//
// Negctl vs the M176 binary: discriminating checks {1-17}
// fail there because the constructors do not exist;
// nondiscriminating [18] passes there too (fixture load +
// pre-existing Uint8Array). The summary JSON counts `passed`
// over discriminating checks only; `nondiscriminatingPassed`
// carries the rest.
//
// Usage: node playwright-text-encoding.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!doctype html><html><head><title>TextEncoding</title></head>' +
  '<body><p>x</p></body></html>';

const workerJs =
  'try {\n' +
  '  var e = new TextEncoder();\n' +
  '  var d = new TextDecoder();\n' +
  '  var bytes = e.encode("héllo");\n' +
  '  self.postMessage(JSON.stringify({ enc: e.encoding, dec: d.encoding,\n' +
  '    text: d.decode(bytes), bytes: Array.from(bytes).join(",") }));\n' +
  '} catch (err) {\n' +
  '  self.postMessage(JSON.stringify({ error: String(err) }));\n' +
  '}\n';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const routes = {
    '/page': ['text/html', pageHtml],
    '/te.js': ['text/javascript', workerJs],
  };
  const route = routes[url.pathname];
  if (route) {
    res.writeHead(200, { 'content-type': route[0] });
    res.end(route[1]);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const pageUrl = `${origin}/page`;
const workerUrl = `${origin}/te.js`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
const check = (name, r, isDiscriminating) => {
  const ok = r?.ok === true;
  results.push({ name, ok, detail: ok ? '' : String(r?.detail ?? r), discriminating: isDiscriminating });
  console.error(`[text-encoding] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + String(r?.detail ?? r)}`);
};

const waitFor = async (page, expr, ms = 10_000) => {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    try {
      const v = await page.evaluate(expr);
      if (v) return v;
    } catch (e) { /* mid-navigation */ }
    await sleep(100);
  }
  return null;
};

const ev = async (page, fn, arg) => {
  try {
    return await page.evaluate(fn, arg);
  } catch (e) {
    return { ok: false, detail: `evaluate threw: ${e.message}` };
  }
};

const CHECKS = [
  {
    name: '1 TextEncoder encoding utf-8; encode exact bytes; instanceof Uint8Array',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const e = new TextEncoder();
        const b = e.encode('héllo');
        const ok = e.encoding === 'utf-8' && b instanceof Uint8Array &&
          JSON.stringify(Array.from(b)) === '[104,195,169,108,108,111]';
        return { ok, detail: ok ? '' : `${e.encoding} ${Array.from(b)}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '2 encode() no-arg and encode("") are empty',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const e = new TextEncoder();
        const ok = e.encode().length === 0 && e.encode('').length === 0 &&
          e.encode(undefined).length === 0;
        return { ok, detail: ok ? '' : 'non-empty' };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '3 encode emoji 4-byte; lone surrogate becomes U+FFFD',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const e = new TextEncoder();
        const emoji = Array.from(e.encode('\u{1F600}'));
        const lone = Array.from(e.encode('\uD800x\uDC00'));
        const ok = JSON.stringify(emoji) === '[240,159,152,128]' &&
          JSON.stringify(lone) === '[239,191,189,120,239,191,189]';
        return { ok, detail: ok ? '' : `${emoji} ${lone}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '4 encodeInto full fit exact read/written',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const e = new TextEncoder();
        const dest = new Uint8Array(16);
        const r = e.encodeInto('aé\u{1F600}b', dest);
        const ok = r.read === 5 && r.written === 8 &&
          JSON.stringify(Array.from(dest.slice(0, 8))) ===
            JSON.stringify(Array.from(e.encode('aé\u{1F600}b')));
        return { ok, detail: ok ? '' : JSON.stringify(r) };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '5 encodeInto narrow destination stops at code-point boundary',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const e = new TextEncoder();
        const dest = new Uint8Array(6).fill(0xAA);
        const r = e.encodeInto('aé\u{1F600}b', dest);
        // "aé" = 3 bytes / 2 units; the emoji (4 bytes) must
        // not be split into the remaining 3 bytes.
        const ok = r.read === 2 && r.written === 3 &&
          dest[0] === 0x61 && dest[1] === 0xC3 && dest[2] === 0xA9 &&
          dest[3] === 0xAA && dest[5] === 0xAA;
        return { ok, detail: ok ? '' : `${JSON.stringify(r)} ${Array.from(dest)}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '6 TextDecoder defaults; UTF-8 round-trip',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const d = new TextDecoder();
        const bytes = new TextEncoder().encode('héllo \u{1F600}');
        const ok = d.encoding === 'utf-8' && d.fatal === false &&
          d.ignoreBOM === false && d.decode(bytes) === 'héllo \u{1F600}';
        return { ok, detail: ok ? '' : `${d.encoding} ${d.fatal} ${d.ignoreBOM}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '7 unknown label and replacement label throw RangeError',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const probe = (label) => {
          try { new TextDecoder(label); return 'no-throw'; }
          catch (err) {
            return (err instanceof RangeError) && err.name === 'RangeError' &&
              !(typeof DOMException !== 'undefined' && err instanceof DOMException)
              ? 'range' : `other:${err && err.name}`;
          }
        };
        const a = probe('bogus-label');
        const b = probe('replacement');
        const ok = a === 'range' && b === 'range';
        return { ok, detail: ok ? '' : `${a} ${b}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '8 label aliases canonicalize (utf8, latin1, iso-8859-1, sjis)',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const names = ['utf8', 'latin1', 'iso-8859-1', 'sjis', ' UTF-8 ']
          .map((l) => new TextDecoder(l).encoding);
        const ok = JSON.stringify(names) ===
          '["utf-8","windows-1252","windows-1252","shift_jis","utf-8"]';
        return { ok, detail: ok ? '' : JSON.stringify(names) };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '9 windows-1252 decode uses WHATWG table (curly quotes)',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const d = new TextDecoder('windows-1252');
        const s = d.decode(new Uint8Array([0x93, 0x68, 0x69, 0x94, 0x80]));
        const ok = s === '\u201Chi\u201D\u20AC';
        return { ok, detail: ok ? '' : JSON.stringify(s) };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '10 shift_jis decode of known sequence',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const d = new TextDecoder('shift_jis');
        const s = d.decode(new Uint8Array([0x82, 0xA0, 0x82, 0xA2]));
        const ok = s === 'あい' && d.encoding === 'shift_jis';
        return { ok, detail: ok ? '' : JSON.stringify(s) };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '11 utf-16le decode with BOM stripped; utf-16be decode',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const le = new TextDecoder('utf-16le')
          .decode(new Uint8Array([0xFF, 0xFE, 0x61, 0x00, 0xE9, 0x00]));
        const be = new TextDecoder('utf-16be')
          .decode(new Uint8Array([0x00, 0x61, 0x00, 0xE9]));
        const ok = le === 'aé' && be === 'aé';
        return { ok, detail: ok ? '' : `${JSON.stringify(le)} ${JSON.stringify(be)}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '12 UTF-8 BOM stripped by default, kept with ignoreBOM',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const bytes = new Uint8Array([0xEF, 0xBB, 0xBF, 0x61]);
        const stripped = new TextDecoder().decode(bytes);
        const kept = new TextDecoder('utf-8', { ignoreBOM: true }).decode(bytes);
        const ok = stripped === 'a' && kept === '\uFEFFa';
        return { ok, detail: ok ? '' : `${JSON.stringify(stripped)} ${JSON.stringify(kept)}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '13 fatal invalid UTF-8 throws TypeError; decoder resets',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const d = new TextDecoder('utf-8', { fatal: true });
        let threw = 'no-throw';
        try { d.decode(new Uint8Array([0xFF])); }
        catch (err) {
          threw = (err instanceof TypeError) && err.name === 'TypeError'
            ? 'type' : `other:${err && err.name}`;
        }
        const after = d.decode(new TextEncoder().encode('ok'));
        const ok = threw === 'type' && after === 'ok' && d.fatal === true;
        return { ok, detail: ok ? '' : `${threw} ${JSON.stringify(after)}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '14 non-fatal invalid UTF-8 becomes U+FFFD',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const s = new TextDecoder().decode(new Uint8Array([0x61, 0xFF, 0x62]));
        const ok = s === 'a\uFFFDb';
        return { ok, detail: ok ? '' : JSON.stringify(s) };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '15 stream:true split mid multi-byte sequence, then flush',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const d = new TextDecoder();
        const a = d.decode(new Uint8Array([0x61, 0xC3]), { stream: true });
        const b = d.decode(new Uint8Array([0xA9, 0x62]));
        const ok = a === 'a' && b === 'éb' && (a + b) === 'aéb';
        return { ok, detail: ok ? '' : `${JSON.stringify(a)} ${JSON.stringify(b)}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '16 decode input shapes: ArrayBuffer, subarray byteOffset, DataView',
    discriminating: true,
    run: async (page) => ev(page, () => {
      try {
        const buf = new Uint8Array([0x58, 0x61, 0xC3, 0xA9, 0x59]).buffer;
        const d = new TextDecoder();
        const whole = d.decode(buf);
        const sub = d.decode(new Uint8Array(buf, 1, 3));
        const view = d.decode(new DataView(buf, 2, 2));
        const ok = whole === 'XaéY' && sub === 'aé' && view === 'é';
        return { ok, detail: ok ? '' : `${whole} ${sub} ${view}` };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
  },
  {
    name: '17 worker scope: both constructors exist and round-trip',
    discriminating: true,
    run: async (page) => {
      try {
        await ev(page, (url) => {
          window.__workerMsgs = [];
          const w = new Worker(url);
          w.onmessage = (e) => { window.__workerMsgs.push(e.data); };
          return true;
        }, workerUrl);
        const got = await waitFor(page, () => window.__workerMsgs.length >= 1 && window.__workerMsgs[0]);
        if (!got) return { ok: false, detail: 'no worker observation posted' };
        const r = JSON.parse(got);
        const ok = r.enc === 'utf-8' && r.dec === 'utf-8' &&
          r.text === 'héllo' && r.bytes === '104,195,169,108,108,111';
        return { ok, detail: ok ? '' : got };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '18 harness sanity: fixture page loads, Uint8Array exists',
    discriminating: false,
    run: async (page) => ev(page, () => {
      try {
        const ok = document.title === 'TextEncoding' &&
          typeof Uint8Array === 'function';
        return { ok, detail: ok ? '' : document.title };
      } catch (err) { return { ok: false, detail: String(err) }; }
    }),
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
      if (m) {
        clearTimeout(timer);
        resolve(Number(m[1]));
      }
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
    for (const c of CHECKS) {
      let r;
      try { r = await c.run(page); } catch (e) { r = { ok: false, detail: `driver threw: ${e.message}` }; }
      check(c.name, r, c.discriminating);
    }
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[text-encoding] ERROR ${e?.message ?? e}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}

// Summary: `passed` counts DISCRIMINATING checks only (17);
// the non-discriminating check (18) is reported separately.
// Exit 1 when any check failed (or the harness errored).
const disc = results.filter((r) => r.discriminating);
const discFailed = disc.filter((r) => !r.ok);
const nonDisc = results.filter((r) => !r.discriminating);
const nonDiscPassed = nonDisc.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: disc.filter((r) => r.ok).length,
  total: 18,
  discriminating: disc.length,
  failed: discFailed.map((r) => r.name),
  nondiscriminating: CHECKS.map((c, i) => (c.discriminating ? null : i + 1)).filter((n) => n !== null),
  nondiscriminatingPassed: nonDiscPassed,
}));
if (failed.length > 0) code = 1;
process.exit(code);
