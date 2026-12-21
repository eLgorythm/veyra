// Gate 1 (M84): Playwright over CDP — Web Crypto API
// (`crypto.getRandomValues` / `crypto.randomUUID` Tier 1 +
// `crypto.subtle.digest` Tier 2, SHA-1/256/384/512 only).
//
// connectOverCDP -> newPage -> goto(local fixture) -> evaluate.
// The fixture server (127.0.0.1, no live sites) serves one
// page; 127.0.0.1 is a loopback host, so it is a secure
// context (§0.2). The non-secure group navigates to
// `about:blank` explicitly first (evaluate on a
// never-navigated blank tab is a known hang — M71
// follow-up — so the explicit goto is load-bearing).
//
// Assertions (plan §2, 33 total):
//   (1) presence/shape, secure (7);
//   (2) getRandomValues: 9 integer types, same object,
//       two calls differ, length, empty, 65536 ok, 65537
//       QuotaExceededError, Float32/Float64/DataView
//       TypeMismatchError, non-object TypeError,
//       Uint8Clamped 0–255 (8);
//   (3) randomUUID: v4 regex + 100 unique (1);
//   (4) subtle.digest: SHA-256/1/384/512 vectors,
//       { name } form, unknown → NotSupportedError,
//       ArrayBuffer/Uint8Array/DataView inputs,
//       Promise<ArrayBuffer> + byteLength (10);
//   (5) non-secure (about:blank): subtle/randomUUID
//       undefined, getRandomValues still works (6);
//   (6) M71 payoff: crypto PRESENT, subtle PRESENT-in-Tier-2
//       (1).
//
// Usage: node cdp-crypto.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Crypto Fixture</title></head>' +
  '<body style="margin:0">crypto fixture</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => {
  serverOut += d;
});
server.stderr.on('data', (d) => {
  serverErr += d;
});
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () =>
      reject(
        new Error(
          `server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`,
        ),
      ),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[cdp-crypto] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(fixtureUrl, { timeout: 30_000 });

    // Poll helper: async results (digest promises) land in
    // page globals from a job-drained evaluate; poll until
    // the probe function returns non-null.
    const waitFor = async (step, fn, timeout = 30_000) => {
      const start = Date.now();
      for (;;) {
        const v = await page.evaluate(fn);
        if (v !== null && v !== undefined) return v;
        if (Date.now() - start > timeout) fail(step, 'timed out waiting for result');
        await new Promise((r) => setTimeout(r, 50));
      }
    };

    // (1) presence / shape (secure).
    const presence = await page.evaluate(() => [
      typeof crypto,
      typeof crypto.getRandomValues,
      typeof crypto.randomUUID,
      typeof crypto.subtle,
      typeof crypto.subtle.digest,
      typeof crypto.subtle.generateKey,
      (() => {
        try {
          new crypto();
          return 'no-throw';
        } catch (e) {
          return `${e.name}: ${e.message}`;
        }
      })(),
    ]);
    eq(presence[0], 'object', 'typeof crypto');
    eq(presence[1], 'function', 'typeof getRandomValues');
    eq(presence[2], 'function', 'typeof randomUUID');
    eq(presence[3], 'object', 'typeof subtle');
    eq(presence[4], 'function', 'typeof subtle.digest');
    eq(presence[5], 'undefined', 'subtle.generateKey stays absent');
    eq(presence[6].startsWith('TypeError:'), true, 'new crypto() throws TypeError');

    // (2) getRandomValues.
    const fill = await page.evaluate(() => {
      const kinds = [
        new Int8Array(8),
        new Uint8Array(8),
        new Uint8ClampedArray(8),
        new Int16Array(4),
        new Uint16Array(4),
        new Int32Array(2),
        new Uint32Array(2),
        new BigInt64Array(1),
        new BigUint64Array(1),
      ];
      const out = [];
      for (const a of kinds) {
        out.push(crypto.getRandomValues(a) === a);
        out.push(a.length === (a.BYTES_PER_ELEMENT === 8 ? 1 : a.BYTES_PER_ELEMENT === 4 ? 2 : a.BYTES_PER_ELEMENT === 2 ? 4 : 8));
      }
      const a = new Uint8Array(32);
      crypto.getRandomValues(a);
      const first = [...a].join(',');
      crypto.getRandomValues(a);
      out.push([...a].join(',') !== first);
      const b = new BigUint64Array(2);
      crypto.getRandomValues(b);
      out.push(typeof b[0] === 'bigint');
      const e = new Uint8Array(0);
      out.push(crypto.getRandomValues(e) === e);
      const c = new Uint8ClampedArray(16);
      crypto.getRandomValues(c);
      out.push([...c].every((v) => v >= 0 && v <= 255));
      return out;
    });
    eq(fill.every(Boolean), true, 'getRandomValues: 9 types filled + same object + lengths + differ + bigint + empty + clamped range');
    eq(await page.evaluate(() => {
      try {
        crypto.getRandomValues(new Uint8Array(65536));
        return 'ok';
      } catch (e) {
        return `${e.name}: ${e.message}`;
      }
    }), 'ok', 'getRandomValues 65536 bytes ok');
    const throws = async (expr) =>
      page.evaluate((src) => {
        try {
          eval(src);
          return 'no-throw';
        } catch (e) {
          return `${e.name}: ${e.message}`;
        }
      }, expr);
    eq((await throws('crypto.getRandomValues(new Uint8Array(65537))')).startsWith('QuotaExceededError:'), true, 'getRandomValues 65537 throws QuotaExceededError');
    eq((await throws('crypto.getRandomValues(new Float32Array(2))')).startsWith('TypeMismatchError:'), true, 'getRandomValues Float32Array throws TypeMismatchError');
    eq((await throws('crypto.getRandomValues(new Float64Array(2))')).startsWith('TypeMismatchError:'), true, 'getRandomValues Float64Array throws TypeMismatchError');
    eq((await throws('crypto.getRandomValues(new DataView(new ArrayBuffer(8)))')).startsWith('TypeMismatchError:'), true, 'getRandomValues DataView throws TypeMismatchError');
    eq((await throws('crypto.getRandomValues(42)')).startsWith('TypeError:'), true, 'getRandomValues non-object throws TypeError');
    eq((await throws('crypto.getRandomValues({})')).startsWith('TypeMismatchError:'), true, 'getRandomValues plain object throws TypeMismatchError');

    // (3) randomUUID.
    const uuid = await page.evaluate(() => {
      const re = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
      const seen = new Set();
      for (let i = 0; i < 100; i++) {
        const u = crypto.randomUUID();
        if (!re.test(u)) return 'bad-format:' + u;
        seen.add(u);
      }
      return seen.size === 100 ? 'ok' : 'dup';
    });
    eq(uuid, 'ok', 'randomUUID: v4 shape + 100 unique');

    // (4) subtle.digest.
    await page.evaluate(() => {
      window.__r = {};
      const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, '0')).join('');
      const abc = new Uint8Array([97, 98, 99]);
      crypto.subtle.digest('SHA-256', abc).then((b) => { window.__r.sha256 = hex(b); });
      crypto.subtle.digest('SHA-1', abc).then((b) => { window.__r.sha1 = hex(b); });
      crypto.subtle.digest('SHA-384', abc).then((b) => { window.__r.sha384 = hex(b); });
      crypto.subtle.digest('SHA-512', abc).then((b) => { window.__r.sha512 = hex(b); });
      crypto.subtle.digest({ name: 'SHA-256' }, abc).then((b) => { window.__r.obj = hex(b); });
      crypto.subtle.digest('SHA-256', abc.buffer).then((b) => { window.__r.buf = hex(b); });
      crypto.subtle.digest('SHA-256', new DataView(abc.buffer)).then((b) => { window.__r.view = hex(b); });
      crypto.subtle.digest('MD5', abc).catch((e) => { window.__r.err = `${e.name}: ${e.message}`; });
      const p = crypto.subtle.digest('SHA-256', abc);
      window.__r.shape = p instanceof Promise ? 'promise' : 'not-promise';
      p.then((b) => { window.__r.shapeLen = b.byteLength; });
    });
    const dig = await waitFor('digest results', () => {
      const r = window.__r;
      if (r && r.sha256 && r.sha1 && r.sha384 && r.sha512 && r.obj && r.buf && r.view && r.err && r.shape && r.shapeLen !== undefined) return r;
      return null;
    });
    eq(dig.sha256, 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad', 'digest SHA-256 abc');
    eq(dig.sha1, 'a9993e364706816aba3e25717850c26c9cd0d89d', 'digest SHA-1 abc');
    eq(dig.sha384, 'cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7', 'digest SHA-384 abc');
    eq(dig.sha512, 'ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f', 'digest SHA-512 abc');
    eq(dig.obj, dig.sha256, 'digest { name: SHA-256 } object form');
    eq(dig.err.startsWith('NotSupportedError:'), true, 'digest unknown algorithm rejects NotSupportedError');
    eq(dig.buf, dig.sha256, 'digest ArrayBuffer input');
    eq(dig.view, dig.sha256, 'digest DataView input');
    eq(dig.shape, 'promise', 'digest returns a Promise');
    eq(dig.shapeLen, 32, 'digest SHA-256 byteLength 32');

    // (5) non-secure (about:blank — explicit goto first).
    await page.goto('about:blank', { timeout: 30_000 });
    const nonsecure = await page.evaluate(() => [
      typeof crypto,
      typeof crypto.subtle,
      typeof crypto.randomUUID,
      typeof crypto.getRandomValues,
      crypto.getRandomValues(new Uint8Array(4)) instanceof Uint8Array,
      (() => {
        try {
          crypto.randomUUID();
          return 'no-throw';
        } catch (e) {
          return `${e.name}: ${e.message}`;
        }
      })(),
    ]);
    eq(nonsecure[0], 'object', 'non-secure: typeof crypto still object');
    eq(nonsecure[1], 'object', 'secure about:blank (M203 M9): subtle present');
    eq(nonsecure[2], 'function', 'secure about:blank (M203 M9): randomUUID present');
    eq(nonsecure[3], 'function', 'non-secure: getRandomValues still function');
    eq(nonsecure[4], true, 'non-secure: getRandomValues still works');
    eq(nonsecure[5], 'no-throw', 'secure about:blank (M203 M9): randomUUID() works');

    // (6) M71 payoff: crypto PRESENT, subtle PRESENT-in-Tier-2.
    await page.goto(fixtureUrl, { timeout: 30_000 });
    eq(
      await page.evaluate(() => [typeof crypto, typeof crypto.subtle.digest].join('|')),
      'object|function',
      'M71 checklist: crypto present, subtle.digest present',
    );

    console.error('[cdp-crypto] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-crypto] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
