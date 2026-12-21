// Gate (testgaps T-01, CDP): IndexedDB data plane — put/get/delete,
// openCursor iteration, index.get, transaction commit + abort.
// The M51 gate (cdp-indexeddb.mjs) covers only open/upgradeneeded/
// success ordering, databases() shape, deleteDatabase, lower-version
// error and the opaque-origin SecurityError; it has ZERO assertions
// on the data plane. This gate covers the data plane.
//
// Data-plane facts pinned here (all from
// `veyra-js/src/indexed_db_bindings.rs`):
// - put/add/get/delete/getAll/count/openCursor/createIndex/index
//   are real methods; put returns the key, get of a missing key
//   succeeds with undefined, add of a duplicate key errors.
//   Error shape (M24 precedent, `indexed_db_bindings.rs:73-75`):
//   Veyra has no `DOMException`, so the spec name travels in
//   the message of a `TypeError` — e.g. request.error is a
//   TypeError with message "ConstraintError: A record with this
//   key already exists". Assertions read `error.name` +
//   `error.message` (or the thrown message), never the bare
//   error name.
// - A cursor iterates in key order (cursor.key / cursor.value /
//   cursor.continue()), and is null when exhausted.
// - Transaction commit: oncomplete fires after the last request's
//   success, and the data is readable in a new transaction.
// - Transaction abort: onabort (+ onerror) fire, the transaction
//   goes inactive (a further request throws InvalidStateError),
//   and there is NO rollback — a put made before abort stays
//   visible (the abort path only dispatches the events; the
//   store write already applied). That is a documented deviation
//   from Chrome; this gate pins it, it does not hide it.
//
// Usage: node playwright-indexeddb-data-plane.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra IndexedDB Data Plane Fixture</title></head>' +
  '<body style="margin:0">idb fixture</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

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
  console.error(`[playwright-indexeddb-data-plane] ${step} OK`);
};

let code = 0;
let passed = 0;
const count = () => {
  passed += 1;
};
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // 1. Open + upgrade: createObjectStore + index in upgradeneeded.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        await req(indexedDB.deleteDatabase('t01'));
        const open = indexedDB.open('t01', 1);
        open.onupgradeneeded = () => {
          const store = open.result.createObjectStore('people');
          store.createIndex('byName', 'name');
        };
        const db = await req(open);
        const out = db.name + ':' + db.version;
        db.close();
        return out;
      }),
      't01:1',
      '1 open + createObjectStore + createIndex in upgradeneeded',
    );
    count();

    // 2. put three records (explicit keys); put returns the key.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readwrite');
        // Attach oncomplete BEFORE awaiting the requests: the
        // complete job is queued when the pending count hits
        // zero, and a late listener could miss it.
        const done = new Promise((res) => {
          tx.oncomplete = res;
        });
        const store = tx.objectStore('people');
        const k1 = await req(store.put({ name: 'Ann', age: 31 }, 1));
        const k2 = await req(store.put({ name: 'Bob', age: 30 }, 2));
        const k3 = await req(store.put({ name: 'Cid', age: 29 }, 3));
        await done;
        db.close();
        return [k1, k2, k3].join(',');
      }),
      '1,2,3',
      '2 put returns the explicit keys',
    );
    count();

    // 3. get round-trips the record; get of a missing key is undefined.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readonly');
        const store = tx.objectStore('people');
        const bob = await req(store.get(2));
        const missing = await req(store.get(99));
        db.close();
        return JSON.stringify(bob) + '|' + String(missing);
      }),
      '{"name":"Bob","age":30}|undefined',
      '3 get round-trips; missing key is undefined',
    );
    count();

    // 4. add of a duplicate key errors with ConstraintError —
    // a real DOMException since M175 (name + bare message).
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readwrite');
        const store = tx.objectStore('people');
        const outcome = await new Promise((resolve) => {
          const rq = store.add({ name: 'Dupe', age: 0 }, 1);
          rq.onsuccess = () => resolve('no-throw');
          rq.onerror = () => resolve(rq.error.name + '|' + rq.error.message);
        });
        db.close();
        return outcome;
      }),
      'ConstraintError|A record with this key already exists',
      '4 add of a duplicate key errors ConstraintError DOMException',
    );
    count();

    // 5. getAll + count.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readonly');
        const store = tx.objectStore('people');
        const all = await req(store.getAll());
        const n = await req(store.count());
        db.close();
        return all.length + ':' + n + ':' + all.map((r) => r.name).join(',');
      }),
      '3:3:Ann,Bob,Cid',
      '5 getAll + count',
    );
    count();

    // 6. openCursor iterates in key order; null when exhausted.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readonly');
        const store = tx.objectStore('people');
        const seen = [];
        // Standard cursor loop: continue() reuses the original
        // request — its onsuccess fires again with the advanced
        // cursor (null when exhausted).
        await new Promise((resolve, reject) => {
          const rq = store.openCursor();
          rq.onsuccess = () => {
            const c = rq.result;
            if (!c) {
              resolve();
              return;
            }
            seen.push(c.key + '=' + c.value.name);
            c.continue();
          };
          rq.onerror = () => reject(new Error(String(rq.error)));
        });
        db.close();
        return seen.join(',');
      }),
      '1=Ann,2=Bob,3=Cid',
      '6 openCursor iterates in key order',
    );
    count();

    // 7. index.get resolves by the indexed property.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readonly');
        const index = tx.objectStore('people').index('byName');
        const bob = await req(index.get('Bob'));
        const missing = await req(index.get('Nobody'));
        db.close();
        return JSON.stringify(bob) + '|' + String(missing);
      }),
      '{"name":"Bob","age":30}|undefined',
      '7 index.get by name',
    );
    count();

    // 8. delete removes the record.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readwrite');
        const done = new Promise((res) => {
          tx.oncomplete = res;
        });
        await req(tx.objectStore('people').delete(2));
        await done;
        const tx2 = db.transaction('people', 'readonly');
        const gone = await req(tx2.objectStore('people').get(2));
        const n = await req(tx2.objectStore('people').count());
        db.close();
        return String(gone) + ':' + n;
      }),
      'undefined:2',
      '8 delete removes the record',
    );
    count();

    // 9. Transaction commit: oncomplete fires, data readable in a
    // new transaction afterwards.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readwrite');
        const done = new Promise((res) => {
          tx.oncomplete = () => res('complete');
        });
        await req(tx.objectStore('people').put({ name: 'Dee', age: 25 }, 4));
        const fired = await done;
        const tx2 = db.transaction('people', 'readonly');
        const dee = await req(tx2.objectStore('people').get(4));
        db.close();
        return fired + ':' + JSON.stringify(dee);
      }),
      'complete:{"name":"Dee","age":25}',
      '9 commit: oncomplete fires, data readable afterwards',
    );
    count();

    // 10. Transaction abort: onabort (+ onerror) fire, the
    // transaction goes inactive, and there is NO rollback — the
    // put made before abort stays visible.
    eq(
      await page.evaluate(async () => {
        function req(r) {
          return new Promise((res, rej) => {
            r.onsuccess = () => res(r.result);
            r.onerror = () => rej(new Error(String(r.error)));
          });
        }
        const db = await req(indexedDB.open('t01', 1));
        const tx = db.transaction('people', 'readwrite');
        const store = tx.objectStore('people');
        const events = [];
        tx.onerror = () => events.push('error');
        const aborted = new Promise((res) => {
          tx.onabort = () => {
            events.push('abort');
            res('aborted');
          };
        });
        await req(store.put({ name: 'Zed', age: 40 }, 99));
        tx.abort();
        await aborted;
        let inactive;
        try {
          store.put({ name: 'No', age: 0 }, 100);
          inactive = 'no-throw';
        } catch (e) {
          // M175: the throw is a real DOMException now — the bare
          // message no longer carries the name, so pin name + message.
          inactive = e.name + ': ' + e.message;
        }
        const tx2 = db.transaction('people', 'readonly');
        const zed = await req(tx2.objectStore('people').get(99));
        db.close();
        return events.join(',') + '|' + inactive + '|' + JSON.stringify(zed);
      }),
      'error,abort|InvalidStateError: The transaction is not active|{"name":"Zed","age":40}',
      '10 abort: events fire, tx inactive, no rollback (deviation pinned)',
    );
    count();

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-indexeddb-data-plane] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
