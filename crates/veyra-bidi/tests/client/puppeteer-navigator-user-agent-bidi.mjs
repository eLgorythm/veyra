// M134 gate — navigator.userAgent + navigator.platform, permanent regression.
// Finding: Testing #3 JS-compat DEFERRED `navigator.userAgent/platform` —
// `navigator` exposed `{maxTouchPoints}` only (M40). M134 binds two
// getter-only accessors in `build_navigator`: `userAgent` returns the ONE
// shared identity (`VEYRA_USER_AGENT`, veyra-core) — byte-identical to the
// string the engine sends on the wire (`NetConfig::default()`) and reports
// over CDP `Browser.getVersion` — and `platform` is derived at compile
// time from `std::env::consts::{OS, ARCH}` ("Linux x86_64" on this host).
// No spoofed Chrome string, no copied literal anywhere in the repo.
// Fixture: loopback `http` server only (no live network).
// Exit 0 = all 8 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node puppeteer-navigator-user-agent-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// The ONE shared identity (must match `VEYRA_USER_AGENT` in
// veyra-core/src/config.rs exactly).
const UA = 'Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)';
// The host value: this gate runs on Linux x86_64, and the engine
// derives `platform` from the host at compile time — so the GATE is
// host-specific, not the engine. On another host this literal changes.
const PLATFORM = 'Linux x86_64';

const pageHtml =
  '<!DOCTYPE html><html><head><title>Navigator Page</title></head><body></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[navigator-user-agent-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(t); resolve(m[1]); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  // On the unmodified tree `navigator.userAgent` / `.platform` read
  // `undefined` (no accessors); a throwing evaluate must fail its
  // check, not abort the script — the negative control needs
  // per-check results. Every evaluate races a 10 s watchdog so a hung
  // engine fails the check instead of hanging the gate. NOTE (negctl):
  // checks 5, 6, 8 are written so they fail on the unmodified tree
  // WITHOUT a guard — `maxTouchPoints === 0` and `window.navigator
  // === navigator` are BOTH true there, so each check also asserts
  // the presence/value of the new accessors (`'userAgent' in
  // navigator`, the exact UA string); check 4 throws on `undefined`.
  const evalSafe = async (fn) => {
    try {
      const value = await Promise.race([
        page.evaluate(fn),
        new Promise((_, rej) => setTimeout(() => rej(new Error('evaluate watchdog 10s')), 10_000)),
      ]);
      return { ok: true, value };
    } catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  await page.goto(fixtureUrl);

  // 1. userAgent is the exact shared identity.
  const r1 = await evalSafe(() => navigator.userAgent);
  check('1 userAgent exact wire string',
    r1.ok && r1.value === UA,
    r1.ok ? JSON.stringify(r1.value) : `threw: ${JSON.stringify(r1.error)}`);

  // 2. platform is the exact host value.
  const r2 = await evalSafe(() => navigator.platform);
  check('2 platform exact host value',
    r2.ok && r2.value === PLATFORM,
    r2.ok ? JSON.stringify(r2.value) : `threw: ${JSON.stringify(r2.error)}`);

  // 3. Both are strings.
  const r3 = await evalSafe(() => ({
    ua: typeof navigator.userAgent,
    platform: typeof navigator.platform,
  }));
  const v3 = r3.value || {};
  check('3 userAgent + platform are strings',
    r3.ok && v3.ua === 'string' && v3.platform === 'string',
    r3.ok ? JSON.stringify(v3) : `threw: ${JSON.stringify(r3.error)}`);

  // 4. No spoof: neither Chrome nor Mozilla appears in the UA.
  const r4 = await evalSafe(() => ({
    chrome: navigator.userAgent.includes('Chrome'),
    mozilla: navigator.userAgent.includes('Mozilla'),
  }));
  const v4 = r4.value || {};
  check('4 userAgent contains no Chrome/Mozilla',
    r4.ok && v4.chrome === false && v4.mozilla === false,
    r4.ok ? JSON.stringify(v4) : `threw: ${JSON.stringify(r4.error)}`);

  // 5. maxTouchPoints is still 0 (unchanged surface) AND the new
  // accessors are present (so this fails on the unmodified tree).
  const r5 = await evalSafe(() => ({
    maxTouch: navigator.maxTouchPoints,
    hasUA: 'userAgent' in navigator,
    hasPlatform: 'platform' in navigator,
  }));
  const v5 = r5.value || {};
  check('5 maxTouchPoints still 0, accessors present',
    r5.ok && v5.maxTouch === 0 && v5.hasUA === true && v5.hasPlatform === true,
    r5.ok ? JSON.stringify(v5) : `threw: ${JSON.stringify(r5.error)}`);

  // 6. navigator is a non-null object AND carries userAgent.
  const r6 = await evalSafe(() => ({
    type: typeof navigator,
    isNull: navigator === null,
    hasUA: 'userAgent' in navigator,
  }));
  const v6 = r6.value || {};
  check('6 navigator is a non-null object with userAgent',
    r6.ok && v6.type === 'object' && v6.isNull === false && v6.hasUA === true,
    r6.ok ? JSON.stringify(v6) : `threw: ${JSON.stringify(r6.error)}`);

  // 7. Read-only: a sloppy assignment leaves the value unchanged.
  const r7 = await evalSafe(() => {
    navigator.userAgent = 'x';
    return navigator.userAgent;
  });
  check('7 userAgent read-only (sloppy assign is a no-op)',
    r7.ok && r7.value === UA,
    r7.ok ? JSON.stringify(r7.value) : `threw: ${JSON.stringify(r7.error)}`);

  // 8. Same singleton per realm, carrying the exact UA.
  const r8 = await evalSafe(() => ({
    same: window.navigator === navigator,
    ua: window.navigator.userAgent,
  }));
  const v8 = r8.value || {};
  check('8 window.navigator === navigator, same exact UA',
    r8.ok && v8.same === true && v8.ua === UA,
    r8.ok ? JSON.stringify(v8) : `threw: ${JSON.stringify(r8.error)}`);

  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
if (passed !== results.length) code = 1;
process.exit(code);
