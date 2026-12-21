// Gate 1 (M105): Puppeteer over BiDi — `script.callFunction`
// with `awaitPromise: true` waits in real time, so
// `waitForSelector` on a late node resolves.
//
// M103 §7.4 proved the gap: over BiDi, `waitForSelector` on a
// not-yet-present node failed for ALL selectors (CSS and
// `::-p-xpath`), while the same wait worked over CDP. The cause
// was `await_promise_value` doing 10 rounds of drain+tick with
// NO real-time wait: a 500 ms timer never became due, so it
// errored "promise did not settle after draining jobs" and the
// WaitTask terminated. M105 adds a sleep-sliced wait (BiDi
// only, 30 s bound) to the await path.
//
// Fixture: `#early` exists at load; `#late` is added after
// 500 ms, `#late2` after 1500 ms, `#late3` after 2500 ms,
// `#late4` after 3500 ms; a 100 ms `setInterval` counter runs
// throughout (it must keep firing during waits). All waits run
// on ONE page load, sequentially — see the NOTE below.
//
// Assertions:
//   (1) existing `#early` resolves fast;
//   (2) `waitForSelector('#late')` (default `mutation`
//       polling) resolves with elapsed ≈500 ms;
//   (3) `waitForSelector('::-p-xpath(//div[@id="late2"])')`
//       resolves;
//   (4) `waitForSelector('#late3', {polling: 100})` resolves;
//   (5) `waitForSelector('#late4', {polling: 'raf'})` resolves;
//   (6) `waitForSelector('#never', {timeout: 2000})` rejects
//       with `TimeoutError` after ≈2 s;
//   (7) a subsequent `page.evaluate(() => 1)` returns 1 — the
//       server stays responsive (note: the timed-out server
//       command runs to its 30 s bound — there is no BiDi
//       cancellation for in-flight commands — so this evaluate
//       takes ~28 s; it must still return 1, not wedge);
//   (8) the interval counter advanced (timers kept firing
//       during the waits).
//
// NOTE (pre-existing BiDi gap, NOT an M105 issue — proven by
// a raw-WS probe + temporary Puppeteer instrumentation during
// this milestone, then reverted): `waitForSelector` after a
// NAVIGATION fails with "Could not find object with given
// id". Puppeteer runs WaitTasks in its isolated realm
// (sandbox `__puppeteer_internal_*`, id never set — Veyra
// has one realm per context and never emits a sandboxed
// `realmCreated`), so the isolated realm's cached
// `puppeteerUtil` handle is never refreshed on navigation
// and dies with the old realm (a pre-navigation root handle
// is dead after the reload, proven raw). The main realm DOES
// get the destroy+create pair. So this gate does NOT reload
// between polling variants — one load, four late nodes. The
// isolated-realm lifecycle is a separate milestone's work.
//
// Timing windows are deliberately wide: the engine's timer
// clock (`state.now`) only moves on `tick`, so it can lag real
// time by the navigate + the gap before the call (M99) — a
// 500 ms timer may fire after ~350 ms of real waiting. The
// windows prove real waiting (not instant, not bound-limited)
// without pinning the exact millisecond.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-wait-for-selector-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Wait Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="early">early</div>' +
  '<script>window.__ticks = 0; setInterval(() => { window.__ticks++; }, 100);</script>' +
  '<script>setTimeout(() => { const d = document.createElement("div"); d.id = "late"; d.textContent = "late"; document.body.appendChild(d); }, 500);</script>' +
  '<script>setTimeout(() => { const d = document.createElement("div"); d.id = "late2"; d.textContent = "late2"; document.body.appendChild(d); }, 1500);</script>' +
  '<script>setTimeout(() => { const d = document.createElement("div"); d.id = "late3"; d.textContent = "late3"; document.body.appendChild(d); }, 2500);</script>' +
  '<script>setTimeout(() => { const d = document.createElement("div"); d.id = "late4"; d.textContent = "late4"; document.body.appendChild(d); }, 3500);</script>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const ok = (step, detail = '') => {
  console.error(
    `[puppeteer-wait-for-selector-bidi] ${step} OK${detail ? ` (${detail})` : ''}`,
  );
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  ok(step);
};
// Elapsed must show real waiting: not instant (the timer had
// to fire) and nowhere near the 30 s server bound.
const waited = (ms, step) => {
  if (ms < 250) {
    fail(step, `resolved in ${ms} ms — too fast to have waited for the timer`);
  }
  if (ms >= 15_000) {
    fail(step, `took ${ms} ms — must resolve near the timer, not the bound`);
  }
  ok(step, `${ms} ms`);
};

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk
        .toString()
        .match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
// M107 addendum to the NOTE above: the isolated-realm
// lifecycle gap is fixed — Veyra now emits a sandboxed
// `realmCreated` (learned on first use, plus destroy+create
// pairs on navigation), so `waitForSelector` survives a
// navigation (proven by `puppeteer-second-nav-bidi.mjs`).
// This gate still runs on ONE load: it proves the await path,
// the other gate proves the navigation lifecycle. One side
// effect of the fix: the FIRST isolated-realm call on a page
// now carries the realm-registration refresh (Puppeteer sets
// the realm id, clears the cached `puppeteerUtil`, reruns the
// task — ~280-340 ms measured), so step (1) can take ~300 ms
// and step (2)'s per-wait floor would measure step (1)'s
// slowness instead of the timer. Step (2) is therefore
// asserted against the LOAD timestamp, not the wait start:
// the node must resolve at >= 300 ms after load (the 500 ms
// timer may fire after ~350 ms of real waiting — engine-clock
// lag, see below) and well under the 15 s bound.
//
    await page.goto(`${base}/`, { timeout: 30_000 });
    const loadMs = Date.now();

    // (1) Existing node resolves fast.
    let t0 = Date.now();
    const early = await page.waitForSelector('#early');
    const earlyMs = Date.now() - t0;
    eq(await early.evaluate((el) => el.textContent), 'early', '1 existing node resolves');
    if (earlyMs >= 1000) {
      fail('1 existing node fast', `took ${earlyMs} ms`);
    }
    ok('1 existing node fast', `${earlyMs} ms`);

    // (2) Late node, default mutation polling. Asserted
    // against the LOAD timestamp (see the M107 addendum
    // above): the per-wait duration is step (1)'s leftover,
    // not the timer.
    t0 = Date.now();
    const late = await page.waitForSelector('#late');
    const lateMs = Date.now() - t0;
    eq(await late.evaluate((el) => el.textContent), 'late', '2 late node resolves');
    const lateAbsMs = Date.now() - loadMs;
    if (lateAbsMs < 300) {
      fail('2 late node waited', `resolved ${lateAbsMs} ms after load — too fast to have waited for the timer`);
    }
    if (lateAbsMs >= 15_000) {
      fail('2 late node waited', `took ${lateAbsMs} ms after load — must resolve near the timer, not the bound`);
    }
    ok('2 late node waited', `${lateAbsMs} ms after load (wait ${lateMs} ms)`);

    // (3) Late node via xpath.
    t0 = Date.now();
    const late2 = await page.waitForSelector('::-p-xpath(//div[@id="late2"])');
    const late2Ms = Date.now() - t0;
    eq(await late2.evaluate((el) => el.textContent), 'late2', '3 late xpath node resolves');
    waited(late2Ms, '3 late xpath node waited');

    // (4) Interval polling (no reload — see the NOTE above).
    t0 = Date.now();
    const latePoll = await page.waitForSelector('#late3', { polling: 100 });
    const latePollMs = Date.now() - t0;
    eq(await latePoll.evaluate((el) => el.textContent), 'late3', '4 interval polling resolves');
    waited(latePollMs, '4 interval polling waited');

    // (5) rAF polling (no reload — see the NOTE above).
    t0 = Date.now();
    const lateRaf = await page.waitForSelector('#late4', { polling: 'raf' });
    const lateRafMs = Date.now() - t0;
    eq(await lateRaf.evaluate((el) => el.textContent), 'late4', '5 raf polling resolves');
    waited(lateRafMs, '5 raf polling waited');

    // (6) Never-appearing selector still fails with the CLIENT
    // timeout — the server command lingers to its 30 s bound
    // (no BiDi cancellation), so the next step takes ~28 s.
    t0 = Date.now();
    let neverErr = null;
    try {
      await page.waitForSelector('#never', { timeout: 2000 });
    } catch (e) {
      neverErr = e;
    }
    const neverMs = Date.now() - t0;
    if (!neverErr) {
      fail('6 never-appearing rejects', 'waitForSelector resolved unexpectedly');
    }
    eq(neverErr.name, 'TimeoutError', '6 never-appearing rejects TimeoutError');
    if (!/Waiting for selector/.test(neverErr.message)) {
      fail('6 never-appearing message', `unexpected message: ${neverErr.message}`);
    }
    ok('6 never-appearing message');
    if (neverMs < 1500 || neverMs >= 3000) {
      fail('6 never-appearing timing', `client timeout took ${neverMs} ms, expected ~2000`);
    }
    ok('6 never-appearing timing', `${neverMs} ms`);

    // (7) The server stays responsive afterwards (the lingering
    // server command runs to its 30 s bound first).
    t0 = Date.now();
    eq(await page.evaluate(() => 1), 1, '7 server responsive after timeout');
    const respMs = Date.now() - t0;
    if (respMs >= 40_000) {
      fail('7 server responsive timing', `evaluate took ${respMs} ms`);
    }
    ok('7 server responsive timing', `${respMs} ms`);

    // (8) The interval kept firing through all the waits
    // (timers are pumped during the waits, not frozen).
    const ticks = await page.evaluate(() => window.__ticks);
    if (typeof ticks !== 'number' || ticks < 10) {
      fail('8 interval advanced', `__ticks = ${ticks}`);
    }
    ok('8 interval advanced', `__ticks = ${ticks}`);
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-wait-for-selector-bidi] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
