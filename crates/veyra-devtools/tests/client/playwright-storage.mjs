// Gate 1 (M49): Playwright over CDP — `localStorage` + `sessionStorage`
// (Web Storage). Two local origins (two ports — 127.0.0.1:A vs
// 127.0.0.1:B are different origins), the full API, quota boundary,
// persistence across reload, per-context / per-tab / cross-origin
// isolation, `context.storageState()` collect (closes M42 F2's read
// side), and the StorageScript restore lines evaluated verbatim.
//
// One documented deviation from the plan's §2 as written: the
// `browser.newContext({ storageState })` restore path is BLOCKED by a
// pre-existing gap OUTSIDE storage — Playwright's restore page needs
// request interception, and Veyra's CDP server returns -32601 for
// `Network.setCacheDisabled` (the first method in that flow; `Fetch.enable`
// would be next) before any storage JS runs. The script ATTEMPTS it,
// logs the exact error, and does NOT fail the gate on it; the storage
// engine's restore semantics are proven by evaluating the restore
// lines directly (step 10). See docs/STORAGE_EVALUATION.md §5.
//
// Usage: node playwright-storage.mjs
// Exit 0 = all storage assertions passed. Note: Playwright's
// `browser.close()` on a connectOverCDP browser only disconnects —
// it does NOT shut the server down; the script kills the server
// child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml = '<html><body>storage fixture</body></html>';

const fixtureA = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
const fixtureB = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixtureA.listen(0, '127.0.0.1', resolve));
await new Promise((resolve) => fixtureB.listen(0, '127.0.0.1', resolve));
const originA = `http://127.0.0.1:${fixtureA.address().port}`;
const originB = `http://127.0.0.1:${fixtureB.address().port}`;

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
const port = await new Promise((resolve, reject) => {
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
    }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

const fail = (step, message) => {
  console.error(`FAIL ${step}: ${message}\nserver stdout: ${serverOut}\nserver stderr=${serverErr}`);
  server.kill('SIGTERM');
  fixtureA.close();
  fixtureB.close();
  process.exit(1);
};

const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-storage] ${step} OK`);
};

let browser;
let restoredViaPlaywright = false;
let restoreBlocker = null;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);

  const ctx1 = await browser.newContext();
  const page = await ctx1.newPage();
  await page.goto(originA);

  // 1. Full API: set/get/length/key/removeItem/clear.
  await page.evaluate(() => {
    localStorage.setItem('k1', 'v1');
    localStorage.setItem('k2', 'v2');
  });
  eq(await page.evaluate(() => localStorage.getItem('k1')), 'v1', '1 getItem');
  eq(await page.evaluate(() => localStorage.length), 2, '1 length');
  eq(await page.evaluate(() => localStorage.key(0)), 'k1', '1 key(0)');
  eq(await page.evaluate(() => localStorage.key(1)), 'k2', '1 key(1)');
  eq(await page.evaluate(() => localStorage.key(2)), null, '1 key(2) null');
  eq(await page.evaluate(() => localStorage.getItem('missing')), null, '1 getItem missing null');
  await page.evaluate(() => localStorage.removeItem('k2'));
  eq(await page.evaluate(() => localStorage.length), 1, '1 removeItem length');
  eq(await page.evaluate(() => localStorage.getItem('k2')), null, '1 removeItem get');
  await page.evaluate(() => localStorage.clear());
  eq(await page.evaluate(() => localStorage.length), 0, '1 clear length');

  // 2. Object.keys enumeration (insertion order) — the StorageScript
  // collect path depends on this.
  await page.evaluate(() => {
    localStorage.setItem('a', '1');
    localStorage.setItem('b', '2');
  });
  eq(
    await page.evaluate(() => JSON.stringify(Object.keys(localStorage))),
    '["a","b"]',
    '2 Object.keys',
  );

  // 3. Indexed assignment + indexed read.
  await page.evaluate(() => {
    localStorage.c = '3';
  });
  eq(await page.evaluate(() => localStorage.getItem('c')), '3', '3 indexed assignment');
  eq(await page.evaluate(() => localStorage.c), '3', '3 indexed read');
  eq(await page.evaluate(() => localStorage.length), 3, '3 indexed length');
  eq(
    await page.evaluate(() => JSON.stringify(Object.keys(localStorage))),
    '["a","b","c"]',
    '3 Object.keys after indexed set',
  );

  // 4. Quota boundary: exactly 5 MiB succeeds, one byte more throws.
  await page.evaluate(() => localStorage.clear());
  eq(
    await page.evaluate(() => {
      localStorage.setItem('ok', 'x'.repeat(5 * 1024 * 1024 - 2));
      return localStorage.getItem('ok').length;
    }),
    5 * 1024 * 1024 - 2,
    '4 exactly-5MiB value stored',
  );
  eq(
    await page.evaluate(() => {
      try {
        localStorage.setItem('one', 'y');
        return 'no-throw';
      } catch (e) {
        return e.name + ': ' + e.message;
      }
    }),
    'QuotaExceededError: localStorage quota exceeded',
    '4 one byte over quota throws',
  );
  await page.evaluate(() => localStorage.clear());

  // 5. Persistence across reload — including Object.keys after the
  // reload (the new realm must re-sync the per-key accessors).
  await page.evaluate(() => {
    localStorage.setItem('persist', 'yes');
    localStorage.setItem('k', 'v');
  });
  await page.reload();
  eq(await page.evaluate(() => localStorage.getItem('persist')), 'yes', '5 survives reload');
  eq(
    await page.evaluate(() => JSON.stringify(Object.keys(localStorage))),
    '["persist","k"]',
    '5 Object.keys after reload',
  );

  // 6. sessionStorage survives reload in the same tab.
  await page.evaluate(() => sessionStorage.setItem('s1', 'sv1'));
  await page.reload();
  eq(await page.evaluate(() => sessionStorage.getItem('s1')), 'sv1', '6 session survives reload');
  eq(await page.evaluate(() => localStorage.getItem('persist')), 'yes', '6 local still there');

  // 7. New tab, same context: sessionStorage empty, localStorage shared.
  const page2 = await ctx1.newPage();
  await page2.goto(originA);
  eq(await page2.evaluate(() => sessionStorage.length), 0, '7 session empty in new tab');
  eq(await page2.evaluate(() => localStorage.getItem('persist')), 'yes', '7 local shared in new tab');

  // 8. Cross-origin isolation.
  const pageB = await ctx1.newPage();
  await pageB.goto(originB);
  eq(await pageB.evaluate(() => localStorage.length), 0, '8 B starts empty');
  await pageB.evaluate(() => localStorage.setItem('bk', 'bv'));
  eq(await page.evaluate(() => localStorage.getItem('bk')), null, '8 A cannot see B key');
  eq(await page.evaluate(() => localStorage.getItem('persist')), 'yes', '8 A keys intact');

  // 9. storageState collect on the navigated context (M42 F2, read side).
  await page.evaluate(() => {
    localStorage.clear();
    localStorage.setItem('sa', '1');
    localStorage.setItem('sb', '2');
  });
  const state = await ctx1.storageState();
  const entryA = state.origins.find((o) => o.origin === originA);
  const entryB = state.origins.find((o) => o.origin === originB);
  if (!entryA) fail('9 collect', `no origin entry for A in ${JSON.stringify(state.origins)}`);
  eq(JSON.stringify(entryA.localStorage), '[{"name":"sa","value":"1"},{"name":"sb","value":"2"}]', '9 collect A');
  if (!entryB) fail('9 collect', `no origin entry for B in ${JSON.stringify(state.origins)}`);
  eq(JSON.stringify(entryB.localStorage), '[{"name":"bk","value":"bv"}]', '9 collect B');
  console.error('[playwright-storage] 9 collect OK');

  // 10. Restore semantics: the StorageScript restore lines, evaluated
  // verbatim (minus the IndexedDB prologue, which is a separate
  // missing API — see step 11 / Gate 2), in a fresh context.
  const ctx2 = await browser.newContext();
  const pageR = await ctx2.newPage();
  await pageR.goto(originA);
  await pageR.evaluate((originState) => {
    globalThis.sessionStorage.clear();
    globalThis.localStorage.clear();
    for (const { name, value } of (originState == null ? void 0 : originState.localStorage) || [])
      globalThis.localStorage.setItem(name, value);
  }, entryA);
  eq(await pageR.evaluate(() => localStorage.getItem('sa')), '1', '10 restore sa');
  eq(await pageR.evaluate(() => localStorage.getItem('sb')), '2', '10 restore sb');
  eq(
    await pageR.evaluate(() => JSON.stringify(Object.keys(localStorage))),
    '["sa","sb"]',
    '10 restore Object.keys',
  );

  // 11. The Playwright restore path itself: ATTEMPTED, outcome logged,
  // never fatal to this gate. It needs request interception
  // (Network.setCacheDisabled + Fetch.enable), which Veyra does not
  // implement — the error below is that gap, not a storage failure.
  try {
    const ctx3 = await browser.newContext({ storageState: state });
    const page3 = await ctx3.newPage();
    await page3.goto(originA);
    eq(await page3.evaluate(() => localStorage.getItem('sa')), '1', '11 playwright restore sa');
    restoredViaPlaywright = true;
    console.error('[playwright-storage] 11 newContext(storageState) restored via Playwright OK');
    await ctx3.close();
  } catch (e) {
    restoreBlocker = e.message.split('\n')[0];
    console.error(`[playwright-storage] 11 newContext(storageState) BLOCKED: ${restoreBlocker}`);
  }

  // 12. Opaque origin (about:blank): access throws SecurityError.
  // NOTE: the page must be navigated to about:blank first — a
  // never-navigated blank tab has no JS realm yet, so Playwright's
  // evaluate waits forever for an execution context (pre-existing
  // Veyra behavior, not storage: the same happens for any
  // evaluate on a fresh tab).
  const pageBlank = await ctx2.newPage();
  await pageBlank.goto('about:blank');
  eq(
    await pageBlank.evaluate(() => {
      try {
        void window.localStorage;
        return 'no-throw';
      } catch (e) {
        return e.name + ': ' + e.message;
      }
    }),
    'SecurityError: localStorage is not available for opaque origins',
    '12 opaque localStorage',
  );
  eq(
    await pageBlank.evaluate(() => {
      try {
        void window.sessionStorage;
        return 'no-throw';
      } catch (e) {
        return e.name + ': ' + e.message;
      }
    }),
    'SecurityError: sessionStorage is not available for opaque origins',
    '12 opaque sessionStorage',
  );

  await ctx1.close();
  await ctx2.close();
} finally {
  await browser?.close().catch(() => {});
  server.kill('SIGTERM');
  fixtureA.close();
  fixtureB.close();
}

console.log(JSON.stringify({
  ok: true,
  origins: 2,
  restoredViaPlaywright,
  restoreBlocker,
}));
