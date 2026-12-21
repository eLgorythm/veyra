// M174 gate — `location.hash` setter + `location.assign` /
// `replace` / `reload`, chain item 18: the last missing
// `Location` surface. `hash` was getter-only since M100;
// `assign`, `replace` and `reload` did not exist at all.
// The hash setter strips one leading `#`, parses the rest in
// fragment state against a copy of the current URL (so `"a b"`
// becomes `"a%20b"`), bails out when the fragment is unchanged
// (spec step 8 — setter-only, not `href` / `assign`), and
// queues a `NavigateAction` for the drain (fragment push +
// `hashchange` via `apply_fragment_only`). `assign` is the
// M125 `href` setter as a method (push); `replace` navigates
// with REPLACEMENT (no new entry, length unchanged — the
// fragment-only case replaces in place); `reload` re-fetches /
// re-runs the current document via the CDP `Page.reload` path
// (no push, no hashchange, fragment preserved).
//
// Fixture: loopback `http` server only (no live network).
// `/page` (Page One), `/page2` (Page Two), `/page3` (Page
// Three). Every page logs `hashchange` to
// `localStorage['hash-log']` (the M57 pattern — window globals
// do not survive a reload, localStorage does), so checks 2/3/4/
// 13/15 can assert on the event across navigations and reloads.
//
// Checks (16), same names as the CDP twin
// `playwright-location-hash-reload.mjs`; each check passes only
// when the behavior holds on its driver. Summary JSON on
// stdout, per-check lines on stderr, exit 0/1, all checks run
// even if an earlier one fails (every evaluate total,
// try/catch — M157 gate-totality).
//
// Negctl vs the M173 binary — TO BE VERIFIED by live probe
// (the M173 lesson: the plan's negctl set was wrong twice).
// Plan expectation: discriminating 15 checks {1, 2, 4–16};
// nondiscriminating [3] (same-fragment set is a silent
// sloppy-mode no-op on the old binary too, so it passes
// vacuously there). Check 3 is self-contained — it navigates
// to #section3 first: the first live probe showed it failing
// on the old binary for the wrong reason (it asserted #section3
// while checks 1–2 had never moved the fragment there; the
// no-op behavior itself held — len/log unchanged). The summary
// JSON counts `passed` over discriminating checks only;
// `nondiscriminatingPassed` carries check 3.
//
// NOTE (builder correction, check 10): the plan's input
// `"http://bad url"` does NOT throw on the new binary —
// Veyra's URL parser accepts a space in the host (the M170
// open follow-up "URL parser space-in-host"), so
// `resolve_url_input` parses it and the assignment queues a
// navigation that fails at fetch instead of throwing
// `SyntaxError`. The check therefore uses the M125-proven
// unparseable input `'http://'` (missing host), which is the
// same behavior (SyntaxError on unparseable input) the plan
// meant to pin. See eval §5.
//
// Usage: node puppeteer-location-hash-reload-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml = (title) =>
  '<!doctype html><html><head><title>' + title + '</title>' +
  '<script>window.addEventListener(\'hashchange\', function(e) { ' +
  'var log = JSON.parse(localStorage.getItem(\'hash-log\') || \'[]\'); ' +
  'log.push([e.oldURL, e.newURL]); ' +
  'localStorage.setItem(\'hash-log\', JSON.stringify(log)); });</script>' +
  '</head><body><div id="sec1">section 1</div><div id="sec2">section 2</div></body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml('Page One'));
    return;
  }
  if (url.pathname === '/page2') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml('Page Two'));
    return;
  }
  if (url.pathname === '/page3') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml('Page Three'));
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const pageUrl = `${origin}/page`;
const page2Url = `${origin}/page2`;
const page3Url = `${origin}/page3`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
const nondiscriminating = [];
const check = (name, r, isDiscriminating) => {
  const ok = r?.ok === true;
  results.push({ name, ok, detail: ok ? '' : String(r?.detail ?? r), discriminating: isDiscriminating });
  if (!isDiscriminating) nondiscriminating.push(name);
  console.error(`[location-hash-reload-bidi] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + String(r?.detail ?? r)}`);
};

// Helpers run on the driver side; every page-side snippet is
// total by construction (try/catch inside, {ok, detail} out).
const hashLog = (page) => page.evaluate(() => JSON.parse(localStorage.getItem('hash-log') || '[]'));
const waitFor = async (page, expr, want, ms = 10_000) => {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    try {
      const v = await page.evaluate(expr);
      if (v === want) return true;
    } catch (e) { /* mid-navigation */ }
    await sleep(100);
  }
  return false;
};

const CHECKS = [
  {
    name: '1 hash set pushes: location.hash = "section2" on #section1',
    discriminating: true,
    run: async (page) => {
      try {
        const before = await page.evaluate(() => ({ len: history.length, hash: location.hash }));
        if (before.hash !== '#section1') return { ok: false, detail: `setup hash=${before.hash} want #section1` };
        await page.evaluate(() => { location.hash = 'section2'; });
        const okHash = await waitFor(page, () => location.hash, '#section2');
        const after = await page.evaluate(() => ({ hash: location.hash, href: location.href, len: history.length }));
        const ok = okHash && after.hash === '#section2' && after.href.endsWith('#section2') && after.len === before.len + 1;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '2 hashchange fires with full-href oldURL/newURL',
    discriminating: true,
    run: async (page) => {
      try {
        const log0 = await hashLog(page);
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { location.hash = 'section3'; });
        const okHash = await waitFor(page, () => location.hash, '#section3');
        const log1 = await hashLog(page);
        const len1 = await page.evaluate(() => history.length);
        const last = log1[log1.length - 1];
        const ok = okHash && log1.length === log0.length + 1 &&
          last && last[0] === `${pageUrl}#section2` && last[1] === `${pageUrl}#section3` &&
          len1 === len0 + 1;
        return { ok, detail: ok ? '' : `log=${JSON.stringify(log1)} len=${len1} want len ${len0 + 1}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '3 same-fragment set is a no-op: no push, no hashchange (spec step 8)',
    discriminating: false,
    run: async (page) => {
      try {
        // Self-contained: navigate to #section3 first, so the
        // check does not depend on checks 1–2 having moved the
        // fragment (on the old binary they never do, and the
        // pin would fail for the wrong reason).
        await page.goto(`${pageUrl}#section3`, { timeout: 15_000 });
        const setup = await page.evaluate(() => location.hash);
        if (setup !== '#section3') return { ok: false, detail: `setup hash=${setup} want #section3` };
        const log0 = await hashLog(page);
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { location.hash = location.hash; });
        await sleep(600);
        const log1 = await hashLog(page);
        const after = await page.evaluate(() => ({ hash: location.hash, len: history.length }));
        const ok = after.hash === '#section3' && after.len === len0 && log1.length === log0.length;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)} log ${log0.length}->${log1.length}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '4 hash = "" removes the fragment and fires hashchange',
    discriminating: true,
    run: async (page) => {
      try {
        const log0 = await hashLog(page);
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { location.hash = ''; });
        const okHash = await waitFor(page, () => location.hash, '');
        await sleep(300);
        const log1 = await hashLog(page);
        const after = await page.evaluate(() => ({ hash: location.hash, href: location.href, len: history.length }));
        const ok = okHash && after.hash === '' && !after.href.includes('#') && after.len === len0 + 1 &&
          log1.length === log0.length + 1;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)} log ${log0.length}->${log1.length}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '5 hash = "a b" percent-encodes the fragment (#a%20b)',
    discriminating: true,
    run: async (page) => {
      try {
        await page.evaluate(() => { location.hash = 'a b'; });
        const okHash = await waitFor(page, () => location.hash, '#a%20b');
        const after = await page.evaluate(() => ({ hash: location.hash, href: location.href }));
        const ok = okHash && after.hash === '#a%20b' && after.href.endsWith('#a%20b');
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '6 hash without leading # gains one ("nohash" -> "#nohash")',
    discriminating: true,
    run: async (page) => {
      try {
        await page.evaluate(() => { location.hash = 'nohash'; });
        const okHash = await waitFor(page, () => location.hash, '#nohash');
        const after = await page.evaluate(() => ({ hash: location.hash, href: location.href }));
        const ok = okHash && after.hash === '#nohash' && after.href.endsWith('#nohash');
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '7 hash set keeps history.state set earlier via pushState',
    discriminating: true,
    run: async (page) => {
      try {
        const len0 = await page.evaluate(() => history.length);
        const r = await page.evaluate(() => {
          try {
            history.pushState({ x: 1 }, '', '/page#s1');
            location.hash = 's2';
            return { ok: true, detail: '' };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        if (!r.ok) return r;
        const okHash = await waitFor(page, () => location.hash, '#s2');
        const after = await page.evaluate(() => ({
          hash: location.hash, len: history.length,
          state: JSON.stringify(history.state),
        }));
        const ok = okHash && after.hash === '#s2' && after.state === '{"x":1}' && after.len === len0 + 2;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)} want len ${len0 + 2}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '8 assign("/page2") navigates, history +1, new document loaded',
    discriminating: true,
    run: async (page) => {
      try {
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { location.assign('/page2'); });
        const okTitle = await waitFor(page, () => document.title, 'Page Two');
        const after = await page.evaluate(() => ({ href: location.href, title: document.title, len: history.length }));
        const ok = okTitle && after.href === page2Url && after.title === 'Page Two' && after.len === len0 + 1;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '9 assign(location.href) byte-identical is a no-op: no reload, no push',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageUrl, { timeout: 15_000 });
        const len0 = await page.evaluate(() => history.length);
        const log0 = await hashLog(page);
        await page.evaluate(() => { document.title = 'Mutated'; });
        const r = await page.evaluate(() => {
          try {
            location.assign(location.href);
            return { ok: true, detail: '' };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        if (!r.ok) return r;
        await sleep(700);
        const after = await page.evaluate(() => ({
          href: location.href, title: document.title, len: history.length,
        }));
        const log1 = await hashLog(page);
        const ok = after.href === pageUrl && after.title === 'Mutated' && after.len === len0 &&
          log1.length === log0.length;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)} log ${log0.length}->${log1.length}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '10 assign("http://") throws SyntaxError and navigates nowhere',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          const before = { href: location.href, len: history.length };
          let err = null;
          try { location.assign('http://'); } catch (e) { err = e.name + ':' + e.message; }
          return { before, err, href: location.href, len: history.length };
        });
        const ok = r.err !== null && r.err.startsWith('SyntaxError') &&
          r.href === r.before.href && r.len === r.before.len;
        return { ok, detail: ok ? '' : `r=${JSON.stringify(r)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '11 assign("javascript:...") no navigation, no execution',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          window.__alerted = undefined;
          const before = { href: location.href, len: history.length };
          let err = null;
          try { location.assign('javascript:window.__alerted = true'); } catch (e) { err = e.name; }
          return { before, err, href: location.href, len: history.length };
        });
        if (r.err !== null) return { ok: false, detail: `threw ${r.err}` };
        await sleep(600);
        const after = await page.evaluate(() => ({
          alertedType: typeof window.__alerted, href: location.href, len: history.length,
        }));
        const ok = after.alertedType === 'undefined' && after.href === r.before.href && after.len === r.before.len;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '12 replace("/page3") navigates, length UNCHANGED, back() lands before the replaced entry',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageUrl, { timeout: 15_000 });
        await page.goto(page2Url, { timeout: 15_000 });
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { location.replace('/page3'); });
        const okTitle = await waitFor(page, () => document.title, 'Page Three');
        const after = await page.evaluate(() => ({ href: location.href, title: document.title, len: history.length }));
        if (!okTitle || after.href !== page3Url || after.title !== 'Page Three' || after.len !== len0) {
          return { ok: false, detail: `after replace=${JSON.stringify(after)} want len ${len0}` };
        }
        await page.evaluate(() => { history.back(); });
        const okBack = await waitFor(page, () => document.title, 'Page One');
        const back = await page.evaluate(() => ({ href: location.href, title: document.title }));
        const ok = okBack && back.href === pageUrl && back.title === 'Page One';
        return { ok, detail: ok ? '' : `after back=${JSON.stringify(back)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '13 replace("#frag") fragment-only: URL changes, length unchanged, hashchange fires',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageUrl, { timeout: 15_000 });
        const log0 = await hashLog(page);
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { location.replace('#frag'); });
        const okHash = await waitFor(page, () => location.hash, '#frag');
        const log1 = await hashLog(page);
        const after = await page.evaluate(() => ({ hash: location.hash, href: location.href, len: history.length }));
        const ok = okHash && after.hash === '#frag' && after.href === `${pageUrl}#frag` &&
          after.len === len0 && log1.length === log0.length + 1;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)} log ${log0.length}->${log1.length}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '14 replace("javascript:...") no navigation, no execution',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          window.__alerted2 = undefined;
          const before = { href: location.href, len: history.length };
          let err = null;
          try { location.replace('javascript:window.__alerted2 = true'); } catch (e) { err = e.name; }
          return { before, err, href: location.href, len: history.length };
        });
        if (r.err !== null) return { ok: false, detail: `threw ${r.err}` };
        await sleep(600);
        const after = await page.evaluate(() => ({
          alertedType: typeof window.__alerted2, href: location.href, len: history.length,
        }));
        const ok = after.alertedType === 'undefined' && after.href === r.before.href && after.len === r.before.len;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '15 reload() re-runs the document: title restored, length unchanged, no hashchange',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageUrl, { timeout: 15_000 });
        const log0 = await hashLog(page);
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { document.title = 'Mutated'; });
        await page.evaluate(() => { location.reload(); });
        const okTitle = await waitFor(page, () => document.title, 'Page One');
        const log1 = await hashLog(page);
        const after = await page.evaluate(() => ({ title: document.title, len: history.length, href: location.href }));
        const ok = okTitle && after.title === 'Page One' && after.len === len0 &&
          after.href === pageUrl && log1.length === log0.length;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)} log ${log0.length}->${log1.length}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '16 reload(true) behaves like reload() (extra arg ignored)',
    discriminating: true,
    run: async (page) => {
      try {
        const len0 = await page.evaluate(() => history.length);
        await page.evaluate(() => { document.title = 'Mutated'; });
        await page.evaluate(() => { location.reload(true); });
        const okTitle = await waitFor(page, () => document.title, 'Page One');
        const after = await page.evaluate(() => ({ title: document.title, len: history.length }));
        const ok = okTitle && after.title === 'Page One' && after.len === len0;
        return { ok, detail: ok ? '' : `after=${JSON.stringify(after)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
];

const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => { serverErr += d.toString(); });
let code = 0;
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

    // Checks 1–7 run on /page#section1.
    await page.goto(`${pageUrl}#section1`, { timeout: 15_000 });
    const setupHash = await page.evaluate(() => location.hash);
    if (setupHash !== '#section1') {
      console.error(`[location-hash-reload-bidi] setup hash=${setupHash} want #section1`);
      code = 1;
    }
    for (const c of CHECKS.slice(0, 7)) {
      let r;
      try { r = await c.run(page); } catch (e) { r = { ok: false, detail: `driver threw: ${e.message}` }; }
      check(c.name, r, c.discriminating);
    }
    // Checks 8–16 navigate on their own; each starts from the
    // page it needs (goto inside the check where needed).
    for (const c of CHECKS.slice(7)) {
      let r;
      try { r = await c.run(page); } catch (e) { r = { ok: false, detail: `driver threw: ${e.message}` }; }
      check(c.name, r, c.discriminating);
    }
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[location-hash-reload-bidi] ERROR ${e?.message ?? e}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}

// Summary: `passed` counts DISCRIMINATING checks only (15);
// the non-discriminating check (3) is reported separately.
// Exit 1 when any check failed (or the harness errored).
const disc = results.filter((r) => r.discriminating);
const discFailed = disc.filter((r) => !r.ok);
const nonDisc = results.filter((r) => !r.discriminating);
const nonDiscPassed = nonDisc.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: disc.filter((r) => r.ok).length,
  total: 16,
  discriminating: disc.length,
  failed: discFailed.map((r) => r.name),
  nondiscriminating: CHECKS.map((c, i) => (c.discriminating ? null : i + 1)).filter((n) => n !== null),
  nondiscriminatingPassed: nonDiscPassed,
}));
if (failed.length > 0) code = 1;
process.exit(code);
