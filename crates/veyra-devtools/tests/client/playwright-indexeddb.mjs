// Gate 1 (M51): Playwright over CDP — real in-memory IndexedDB.
// Steps 1–6 are the tier-1 API through a real driver; step 7 is
// THE HEADLINE: `browser.newContext({ storageState })` restore
// end-to-end for the M49 localStorage state (blocked before M50
// by request interception, before M51 by the missing `indexedDB`
// global); step 8 is the same restore with a state CARRYING
// IndexedDB data, collected via `storageState()`.
//
// Usage: node playwright-indexeddb.mjs
// Exit 0 = all assertions passed. Playwright's `browser.close()`
// on a connectOverCDP browser only disconnects — it does NOT shut
// the server down; the script kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/release/veyra',
  import.meta.url,
).pathname;

const fixtureHtml = '<html><body>indexeddb fixture</body></html>';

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
  console.error(`[playwright-indexeddb] ${step} OK`);
};

// The driver's `_idbRequestToPromise` shape, for the page-side
// flows below.
const REQ_HELPER = `
globalThis.req = function(r){return new Promise((res,rej)=>{r.onsuccess=()=>res(r.result);r.onerror=()=>rej(new Error(String(r.error)));});};
`;

let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);

  const ctx1 = await browser.newContext();
  const page = await ctx1.newPage();
  await page.goto(originA);
  await page.evaluate(REQ_HELPER);

  // 1. open + create store + add/get round-trip.
  eq(
    await page.evaluate(async () => {
      const open = indexedDB.open('t1', 1);
      open.onupgradeneeded = () => { open.result.createObjectStore('s1', { keyPath: 'id' }); };
      const db = await req(open);
      window.__t1db = db;
      const tx = db.transaction('s1', 'readwrite');
      await req(tx.objectStore('s1').add({ id: 1, name: 'one' }));
      await req(tx.objectStore('s1').add({ id: 2, name: 'two' }));
      const got = await req(db.transaction('s1').objectStore('s1').get(2));
      return JSON.stringify(got);
    }),
    '{"id":2,"name":"two"}',
    '1 add/get round-trip',
  );

  // 2. databases() lists the DB with the right version.
  eq(
    await page.evaluate(() => indexedDB.databases().then((l) => JSON.stringify(l))),
    '[{"name":"t1","version":1}]',
    '2 databases() lists t1 v1',
  );

  // 3. deleteDatabase removes it. M231: the check-1
  // connection must close first — a delete now correctly
  // blocks (versionchange/blocked) while it stays open.
  await page.evaluate(async () => {
    window.__t1db.close();
    await req(indexedDB.deleteDatabase('t1'));
  });
  eq(
    await page.evaluate(() => indexedDB.databases().then((l) => JSON.stringify(l))),
    '[]',
    '3 deleteDatabase removes t1',
  );

  // 4. Version bump fires upgradeneeded + second store.
  eq(
    await page.evaluate(async () => {
      const o1 = indexedDB.open('t4', 1);
      o1.onupgradeneeded = () => { o1.result.createObjectStore('s1'); };
      (await req(o1)).close();
      let seen = {};
      const o2 = indexedDB.open('t4', 2);
      o2.onupgradeneeded = (e) => {
        seen = { old: e.oldVersion, now: e.newVersion };
        o2.result.createObjectStore('s2');
      };
      const db = await req(o2);
      return JSON.stringify(seen) + '|' + JSON.stringify([...db.objectStoreNames]) + '|' + db.version;
    }),
    '{"old":1,"now":2}|["s1","s2"]|2',
    '4 version bump upgradeneeded',
  );

  // 5. getAllKeys + get return written records.
  eq(
    await page.evaluate(async () => {
      const open = indexedDB.open('t5', 1);
      open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
      const db = await req(open);
      const tx = db.transaction('s1', 'readwrite');
      const st = tx.objectStore('s1');
      await req(st.add('a', 10));
      await req(st.add('b', 20));
      await req(st.add('c', 30));
      const keys = await req(db.transaction('s1').objectStore('s1').getAllKeys());
      const vals = await req(db.transaction('s1').objectStore('s1').getAll());
      return JSON.stringify(keys) + '|' + JSON.stringify(vals);
    }),
    '[10,20,30]|["a","b","c"]',
    '5 getAllKeys + getAll',
  );

  // 6. Same context, second tab: visible. Different context: invisible.
  const page2 = await ctx1.newPage();
  await page2.goto(originA);
  eq(
    await page2.evaluate(() => indexedDB.databases().then((l) => JSON.stringify(l.map((d) => d.name).sort()))),
    '["t4","t5"]',
    '6 same-context second tab sees DBs',
  );
  const ctxOther = await browser.newContext();
  const pageOther = await ctxOther.newPage();
  await pageOther.goto(originA);
  eq(
    await pageOther.evaluate(() => indexedDB.databases().then((l) => JSON.stringify(l))),
    '[]',
    '6 different context sees nothing',
  );
  await ctxOther.close();

  // 7. HEADLINE (M49 state): a context with localStorage items
  // restores into a fresh context via browser.newContext({ storageState }).
  await page.evaluate(() => {
    localStorage.clear();
    localStorage.setItem('sa', '1');
    localStorage.setItem('sb', '2');
  });
  const state = await ctx1.storageState();
  const entryA = state.origins.find((o) => o.origin === originA);
  if (!entryA) fail('7 collect', `no origin entry for A in ${JSON.stringify(state.origins)}`);
  eq(
    JSON.stringify(entryA.localStorage),
    '[{"name":"sa","value":"1"},{"name":"sb","value":"2"}]',
    '7 collect localStorage',
  );
  const ctxR = await browser.newContext({ storageState: state });
  const pageR = await ctxR.newPage();
  await pageR.goto(originA);
  await pageR.waitForFunction(
    () => localStorage.getItem('sa') === '1' && localStorage.getItem('sb') === '2',
    null,
    { timeout: 10_000 },
  );
  eq(await pageR.evaluate(() => localStorage.getItem('sa')), '1', '7 restore sa');
  eq(await pageR.evaluate(() => localStorage.getItem('sb')), '2', '7 restore sb');
  console.error('[playwright-indexeddb] 7 newContext({ storageState }) localStorage restore OK');
  await ctxR.close();

  // 8. The same restore with a state CARRYING IndexedDB data:
  // one DB, one store, records — collected via storageState(),
  // restored into a fresh context.
  await page.evaluate(async () => {
    const open = indexedDB.open('shop', 1);
    open.onupgradeneeded = () => {
      const s = open.result.createObjectStore('items', { keyPath: 'id' });
      s.createIndex('byName', 'name', { unique: false });
    };
    const db = await req(open);
    const st = db.transaction('items', 'readwrite').objectStore('items');
    await req(st.add({ id: 7, name: 'widget' }));
    await req(st.add({ id: 8, name: 'gadget' }));
    db.close();
  });
  // IndexedDB collection is opt-in: storageState() defaults
  // to localStorage-only (`indexedDB: false`).
  const state2 = await ctx1.storageState({ indexedDB: true });
  const idbEntry = (state2.origins.find((o) => o.origin === originA) || {}).indexedDB;
  if (!idbEntry || !idbEntry.length) {
    fail('8 collect', `no indexedDB entry in storageState: ${JSON.stringify(state2.origins)}`);
  }
  console.error(`[playwright-indexeddb] 8 collect indexedDB: ${JSON.stringify(idbEntry)}`);
  const ctxR2 = await browser.newContext({ storageState: state2 });
  const pageR2 = await ctxR2.newPage();
  await pageR2.goto(originA);
  await pageR2.evaluate(REQ_HELPER);
  await pageR2.waitForFunction(
    async () => {
      const dbs = await indexedDB.databases();
      return dbs.some((d) => d.name === 'shop' && d.version === 1);
    },
    null,
    { timeout: 10_000 },
  );
  eq(
    await pageR2.evaluate(async () => {
      const db = await req(indexedDB.open('shop'));
      const st = db.transaction('items').objectStore('items');
      const vals = await req(st.getAll());
      const idx = st.index('byName');
      const byName = await req(idx.get('gadget'));
      return JSON.stringify(vals) + '|' + JSON.stringify(byName) + '|' + idx.keyPath;
    }),
    '[{"id":7,"name":"widget"},{"id":8,"name":"gadget"}]|{"id":8,"name":"gadget"}|name',
    '8 restore IndexedDB records + index',
  );
  console.error('[playwright-indexeddb] 8 newContext({ storageState }) IndexedDB restore OK');
  await ctxR2.close();

  await ctx1.close();
} finally {
  await browser?.close().catch(() => {});
  server.kill('SIGTERM');
  fixtureA.close();
  fixtureB.close();
}

console.log(JSON.stringify({ ok: true, steps: 8 }));
