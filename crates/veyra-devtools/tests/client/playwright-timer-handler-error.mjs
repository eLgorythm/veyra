// M176 gate (CDP twin) — timer / inline-handler / listener
// throws via
// `window.onerror` (chain item 20, M175 finding N2): uncaught
// throws from timers, rAF, queueMicrotask, inline handlers, and
// addEventListener listeners fire the window `error` event
// (real `ErrorEvent`, bare message, identical thrown object,
// cancelable, 5-argument `onerror` call), recorded exactly
// once, dispatch continues, re-entrancy stays closed, worker
// timer throws surface exactly once inside the worker.
//
// Fixture: loopback `http` server only (no live network).
// `/page` (recorder page), `/page-body` (body onload inline
// handler throws), `/page-throw` (load-time page-script throw,
// M128 pattern), `/tw.js` (worker whose timer throws; records
// its own `error` events and postMessages each observation).
//
// Checks (16), same names as the CDP twin
// `puppeteer-timer-handler-error-bidi.mjs`; each check passes only
// when the behavior holds on its driver. Summary JSON on
// stdout, per-check lines on stderr, exit 0/1, all checks run
// even if an earlier one fails (every evaluate total,
// try/catch — M157 gate-totality).
//
// Negctl vs the M175 binary: discriminating checks {1–12}
// fail there for the right reason (no error event recorded —
// the throw is only recorded as a script error);
// nondiscriminating [13, 14, 15, 16] pass there too (13: the
// worker tick diff already surfaced worker timer throws
// inside the worker since M120; 14: M128 load-time reporting;
// 15: a non-throwing timer fires nothing on either binary;
// 16: the script error was already recorded exactly once —
// M176 must not double it). The summary JSON counts `passed`
// over discriminating checks only; `nondiscriminatingPassed`
// carries the rest.
//
// Usage: node playwright-timer-handler-error.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const recorder =
  '<script>window.__errs = []; window.__args = []; ' +
  'window.__rec = function(e) { try { window.__errs.push({ ' +
  'isErrorEvent: (typeof ErrorEvent !== \'undefined\' && e instanceof ErrorEvent), ' +
  'isEvent: e instanceof Event, message: e.message, filename: e.filename, ' +
  'lineno: e.lineno, colno: e.colno, cancelable: e.cancelable, ' +
  'defaultPrevented: e.defaultPrevented, ' +
  'errorIsThrown: e.error === window.__thrown, ' +
  'errorIsObj: e.error === window.__obj, ' +
  'errorVal: (typeof e.error === \'string\' ? e.error : null), ' +
  'errorUndef: e.error === undefined }); } catch (err) {} }; ' +
  'window.addEventListener(\'error\', window.__rec);</script>';

const pageHtml =
  '<!doctype html><html><head><title>TimerHandlerError</title>' + recorder +
  '</head><body><div id="parent"><button id="b">x</button></div>' +
  '<button id="inline" onclick="throw new Error(\'inline boom\')">y</button>' +
  '</body></html>';

const pageBodyHtml =
  '<!doctype html><html><head><title>BodyInline</title>' + recorder +
  '</head><body onload="throw new Error(\'body boom\')"><p>x</p></body></html>';

const pageThrowHtml =
  '<!doctype html><html><head><title>LoadThrow</title>' + recorder +
  '</head><body><script>window.__thrown = new Error(\'boom-load\'); ' +
  'throw window.__thrown;</script></body></html>';

const workerJs =
  'self.__n = 0; ' +
  'self.addEventListener(\'error\', function(e) { self.__n += 1; ' +
  'self.postMessage(JSON.stringify({ n: self.__n, message: e.message, ' +
  'isErrorEvent: (typeof ErrorEvent !== \'undefined\' && e instanceof ErrorEvent) })); });\n' +
  'setTimeout(function() { throw new Error(\'boom-worker-timer\'); }, 10);\n';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const routes = {
    '/page': ['text/html', pageHtml],
    '/page-body': ['text/html', pageBodyHtml],
    '/page-throw': ['text/html', pageThrowHtml],
    '/tw.js': ['text/javascript', workerJs],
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
const pageBodyUrl = `${origin}/page-body`;
const pageThrowUrl = `${origin}/page-throw`;
const workerUrl = `${origin}/tw.js`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
const check = (name, r, isDiscriminating) => {
  const ok = r?.ok === true;
  results.push({ name, ok, detail: ok ? '' : String(r?.detail ?? r), discriminating: isDiscriminating });
  console.error(`[timer-handler-error-cdp] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + String(r?.detail ?? r)}`);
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

// Driver-level pageerror counter (check 16): attached in the
// harness before any check runs.
let pageErrorCount = 0;
const pageErrorMessages = [];

const fresh = async (page, url = pageUrl) => {
  await page.goto(url, { timeout: 15_000 });
};

// One evaluate that must not throw out of the check: the page
// function itself is total (try/catch inside), this wrapper
// catches driver-level failures.
const ev = async (page, fn, arg) => {
  try {
    return await page.evaluate(fn, arg);
  } catch (e) {
    return { ok: false, detail: `evaluate threw: ${e.message}` };
  }
};

const CHECKS = [
  {
    name: '1 setTimeout throw: real ErrorEvent, bare message, identical error, cancelable',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.__thrown = new Error('timer boom');
          setTimeout(() => { throw window.__thrown; }, 10);
          return true;
        });
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs[0]);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        const ok = got.isErrorEvent === true && got.isEvent === true &&
          got.message === 'timer boom' && got.errorIsThrown === true &&
          got.cancelable === true;
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '2 setTimeout throw: onerror 5-arg call (message, filename=document URL, numeric lineno/colno, identical error)',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.__thrown = new Error('args boom');
          window.onerror = function (m, s, l, c, err) {
            window.__args.push([m, s, typeof l, typeof c, err === window.__thrown]);
          };
          setTimeout(() => { throw window.__thrown; }, 10);
          return true;
        });
        const got = await waitFor(page, () => window.__args.length >= 1 && window.__args[0]);
        if (!got) return { ok: false, detail: 'onerror never called' };
        const ok = got[0] === 'args boom' && got[1] === pageUrl &&
          got[2] === 'number' && got[3] === 'number' && got[4] === true;
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '3 onerror returning true cancels (defaultPrevented seen by later listener)',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.__cancelDP = null;
          window.onerror = function () { return true; };
          window.addEventListener('error', (e) => { window.__cancelDP = e.defaultPrevented; });
          setTimeout(() => { throw new Error('cancel boom'); }, 10);
          return true;
        });
        const got = await waitFor(page, () => window.__cancelDP !== null && { dp: window.__cancelDP });
        if (!got) return { ok: false, detail: 'no error event recorded' };
        return { ok: got.dp === true, detail: got.dp === true ? '' : `defaultPrevented=${got.dp}` };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '4 setInterval throw reports repeatedly, keeps firing, stops after clearInterval',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.__iv = setInterval(() => { throw new Error('interval boom'); }, 60);
          return true;
        });
        const two = await waitFor(page, () => window.__errs.length >= 2 && window.__errs.length);
        if (!two) return { ok: false, detail: 'fewer than 2 interval reports' };
        const atClear = await ev(page, () => {
          clearInterval(window.__iv);
          return window.__errs.length;
        });
        await sleep(400);
        const after = await ev(page, () => window.__errs.length);
        const ok = typeof atClear === 'number' && after === atClear && atClear >= 2;
        return { ok, detail: ok ? '' : `atClear=${atClear} after=${after}` };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '5 element inline handler (onclick attribute) throw reports at the window',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => { document.getElementById('inline').click(); return true; });
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs[0]);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        const ok = got.isErrorEvent === true && got.message === 'inline boom';
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '6 body inline handler (onload) throw reports at the window',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page, pageBodyUrl);
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs[0]);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        const ok = got.isErrorEvent === true && got.message === 'body boom';
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '7 addEventListener throw reports; sibling listeners and propagation continue',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        const r = await ev(page, () => {
          try {
            window.__sibling = 0;
            window.__parent = 0;
            const b = document.getElementById('b');
            b.addEventListener('click', () => { throw new Error('listener boom'); });
            b.addEventListener('click', () => { window.__sibling += 1; });
            document.getElementById('parent').addEventListener('click', () => { window.__parent += 1; });
            b.click();
            return { errs: window.__errs, sibling: window.__sibling, parent: window.__parent };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        if (!r || r.ok === false) return r ?? { ok: false, detail: 'no result' };
        const ok = r.errs.length === 1 && r.errs[0].isErrorEvent === true &&
          r.errs[0].message === 'listener boom' && r.sibling === 1 && r.parent === 1;
        return { ok, detail: ok ? '' : JSON.stringify(r) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '8 requestAnimationFrame throw reports',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          requestAnimationFrame(() => { throw new Error('raf boom'); });
          return true;
        });
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs[0]);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        const ok = got.isErrorEvent === true && got.message === 'raf boom';
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '9 queueMicrotask throw reports',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          queueMicrotask(() => { throw new Error('micro boom'); });
          return true;
        });
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs[0]);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        const ok = got.isErrorEvent === true && got.message === 'micro boom';
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '10 non-Error timer throws coerce message, keep error identity',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.__obj = { message: 'obj boom' };
          setTimeout(() => { throw 'str boom'; }, 10);
          setTimeout(() => { throw window.__obj; }, 30);
          return true;
        });
        const got = await waitFor(page, () => window.__errs.length >= 2 && window.__errs);
        if (!got) return { ok: false, detail: 'fewer than 2 error events recorded' };
        const ok = got[0].message === 'str boom' && got[0].errorVal === 'str boom' &&
          got[1].message === 'obj boom' && got[1].errorIsObj === true;
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '11 throwing onerror handler: exactly one error event, no re-dispatch, engine lives',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.onerror = () => { throw new Error('onerror boom'); };
          setTimeout(() => { throw new Error('first boom'); }, 10);
          return true;
        });
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs.length);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        await sleep(400);
        const r = await ev(page, () => ({ n: window.__errs.length, alive: 1 + 1 }));
        const ok = r.n === 1 && r.alive === 2;
        return { ok, detail: ok ? '' : JSON.stringify(r) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '12 throwing error listener: exactly one error event, sibling error listener runs',
    discriminating: true,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.__siblingErr = 0;
          window.addEventListener('error', () => { throw new Error('errlistener boom'); });
          window.addEventListener('error', () => { window.__siblingErr += 1; });
          setTimeout(() => { throw new Error('src boom'); }, 10);
          return true;
        });
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs.length);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        await sleep(400);
        const r = await ev(page, () => ({ n: window.__errs.length, sibling: window.__siblingErr }));
        const ok = r.n === 1 && r.sibling === 1;
        return { ok, detail: ok ? '' : JSON.stringify(r) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '13 worker setTimeout throw surfaces exactly once inside the worker, never at the page window',
    discriminating: false,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, (url) => {
          window.__workerMsgs = [];
          const w = new Worker(url);
          w.onmessage = (e) => { window.__workerMsgs.push(e.data); };
          return true;
        }, workerUrl);
        const got = await waitFor(page, () => window.__workerMsgs.length >= 1 && window.__workerMsgs[0]);
        if (!got) return { ok: false, detail: 'no worker error observation posted' };
        await sleep(500);
        const r = await ev(page, () => ({
          msgs: window.__workerMsgs.map((m) => JSON.parse(m)),
          pageErrs: window.__errs.length,
        }));
        const ok = r.msgs.length === 1 && r.msgs[0].n === 1 &&
          r.msgs[0].message === 'boom-worker-timer' &&
          r.msgs[0].isErrorEvent === true && r.pageErrs === 0;
        return { ok, detail: ok ? '' : JSON.stringify(r) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '14 load-time page-script throw still reports (M128/M175)',
    discriminating: false,
    run: async (page) => {
      try {
        await fresh(page, pageThrowUrl);
        const got = await waitFor(page, () => window.__errs.length >= 1 && window.__errs[0]);
        if (!got) return { ok: false, detail: 'no error event recorded' };
        const ok = got.isErrorEvent === true && got.message === 'boom-load' &&
          got.errorIsThrown === true && got.cancelable === true;
        return { ok, detail: ok ? '' : JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '15 a timer that does not throw fires no error event',
    discriminating: false,
    run: async (page) => {
      try {
        await fresh(page);
        await ev(page, () => {
          window.__fired = 0;
          setTimeout(() => { window.__fired += 1; }, 10);
          return true;
        });
        const fired = await waitFor(page, () => window.__fired >= 1 && window.__fired);
        if (!fired) return { ok: false, detail: 'timer never fired' };
        await sleep(300);
        const n = await ev(page, () => window.__errs.length);
        return { ok: n === 0, detail: n === 0 ? '' : `errs=${n}` };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
    },
  },
  {
    name: '16 exactly one driver pageerror per timer throw (no double recording)',
    discriminating: false,
    run: async (page) => {
      try {
        await fresh(page);
        await sleep(300);
        pageErrorCount = 0;
        pageErrorMessages.length = 0;
        await ev(page, () => {
          setTimeout(() => { throw new Error('pageerror boom'); }, 10);
          return true;
        });
        const deadline = Date.now() + 10_000;
        while (pageErrorCount < 1 && Date.now() < deadline) {
          await ev(page, () => 1);
          await sleep(100);
        }
        if (pageErrorCount < 1) return { ok: false, detail: 'no pageerror observed' };
        await sleep(500);
        await ev(page, () => 1);
        await sleep(300);
        const ok = pageErrorCount === 1;
        return { ok, detail: ok ? '' : `pageErrorCount=${pageErrorCount} messages=${JSON.stringify(pageErrorMessages)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.message}` }; }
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
    page.on('pageerror', (e) => {
      pageErrorCount += 1;
      pageErrorMessages.push(String(e?.message ?? e));
    });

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
  console.error(`[timer-handler-error-cdp] ERROR ${e?.message ?? e}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}

// Summary: `passed` counts DISCRIMINATING checks only (12);
// the non-discriminating checks (13–16) are reported
// separately. Exit 1 when any check failed (or the harness
// errored).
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
