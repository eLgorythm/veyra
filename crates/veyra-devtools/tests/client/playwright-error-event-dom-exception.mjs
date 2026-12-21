// M175 gate (CDP twin) — `ErrorEvent` + `DOMException`
// constructors (window + worker), `window.onerror` dispatches a
// real `ErrorEvent` (M128 behavior preserved),
// `window.reportError`, worker `onerror` as an `ErrorEvent`, and
// every DOMException-named throw site converted to a real
// `DOMException` (chain item 19). Same 21 checks as the BiDi
// twin `puppeteer-error-event-dom-exception-bidi.mjs`; only the
// driver differs.
//
// Fixture: loopback `http` server only (no live network).
// `/page` (main page: records every `error` event into
// `localStorage['err-report']`), `/page-cancel` (its inline
// script sets `window.onerror = () => true` before adding its
// listener, so the listener observes `defaultPrevented`),
// `/ew.js` (worker that records its own `error` event and
// postMessages the observation to the page).
//
// Checks (21), same names as the CDP twin
// `puppeteer-error-event-dom-exception-bidi.mjs`; each check passes
// only when the behavior holds on its driver. Summary JSON on
// stdout, per-check lines on stderr, exit 0/1, all checks run
// even if an earlier one fails (every evaluate total,
// try/catch — M157 gate-totality).
//
// Negctl vs the M174 binary — TO BE VERIFIED by live probe.
// Plan expectation: discriminating 20 checks {1–13, 15–21};
// nondiscriminating [14] (the M128 5-argument `window.onerror`
// call shape passes on the old binary too). The summary JSON
// counts `passed` over discriminating checks only;
// `nondiscriminatingPassed` carries check 14.
//
// Usage: node playwright-error-event-dom-exception.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!doctype html><html><head><title>ErrorEvent</title>' +
  '<script>window.__rec = function(e) { ' +
  'try { localStorage.setItem(\'err-report\', JSON.stringify({ ' +
  'isErrorEvent: (typeof ErrorEvent !== \'undefined\' && e instanceof ErrorEvent), isEvent: e instanceof Event, ' +
  'message: e.message, filename: e.filename, lineno: e.lineno, colno: e.colno, ' +
  'errorIsUndef: e.error === undefined, ' +
  'errorIsThrown: e.error === window.__thrown, ' +
  'errorIsBoom: e.error === window.__boom, ' +
  'cancelable: e.cancelable, defaultPrevented: e.defaultPrevented, type: e.type })); ' +
  '} catch (err) {} }; ' +
  'window.addEventListener(\'error\', window.__rec);</script>' +
  '</head><body><div id="a">x</div><table id="t"><tr><td>c</td></tr></table></body></html>';

const pageCancelHtml =
  '<!doctype html><html><head><title>Cancel</title>' +
  '<script>window.onerror = function() { return true; }; ' +
  'window.addEventListener(\'error\', function(e) { ' +
  'try { localStorage.setItem(\'err-report-cancel\', JSON.stringify({ ' +
  'defaultPrevented: e.defaultPrevented, isErrorEvent: (typeof ErrorEvent !== \'undefined\' && e instanceof ErrorEvent) })); ' +
  '} catch (err) {} });</script>' +
  '</head><body><script>throw new Error(\'boom-cancel\');</script></body></html>';

// Load-time throw pages (M128 pattern — a throw in a page
// script at load is what the engine reports as a window
// `error` event; a `setTimeout` throw never reaches
// `report_window_error` — that is gap-chain item 20, out of
// M175 scope — and a driver evaluate never fires
// `window.onerror` at all).
const pageThrowHtml =
  '<!doctype html><html><head><title>Throw</title>' +
  '<script>window.__rec = function(e) { ' +
  'try { localStorage.setItem(\'err-report\', JSON.stringify({ ' +
  'isErrorEvent: (typeof ErrorEvent !== \'undefined\' && e instanceof ErrorEvent), isEvent: e instanceof Event, ' +
  'message: e.message, filename: e.filename, lineno: e.lineno, colno: e.colno, ' +
  'errorIsUndef: e.error === undefined, ' +
  'errorIsThrown: e.error === window.__thrown, ' +
  'errorIsBoom: e.error === window.__boom, ' +
  'cancelable: e.cancelable, defaultPrevented: e.defaultPrevented, type: e.type })); ' +
  '} catch (err) {} }; ' +
  'window.addEventListener(\'error\', window.__rec);</script>' +
  '</head><body><script>window.__thrown = new Error(\'boom-12\'); throw window.__thrown;</script></body></html>';

const pageArgsHtml =
  '<!doctype html><html><head><title>Args</title>' +
  '<script>window.onerror = function(m, s, l, c, e) { ' +
  'try { localStorage.setItem(\'onerror-args\', JSON.stringify([m, s, typeof l, typeof c, e instanceof Error])); } catch (err) {} };' +
  '</script></head><body><script>throw new Error(\'boom-14\');</script></body></html>';

const workerJs =
  'self.addEventListener(\'error\', function(e) { ' +
  'self.postMessage(JSON.stringify({ ' +
  'isErrorEvent: (typeof ErrorEvent !== \'undefined\' && e instanceof ErrorEvent), isEvent: e instanceof Event, ' +
  'message: e.message, filename: e.filename, lineno: e.lineno, colno: e.colno, ' +
  'errorUndef: e.error === undefined, type: e.type })); });\n' +
  'throw new Error(\'boom-worker\');\n';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml);
    return;
  }
  if (url.pathname === '/page-cancel') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageCancelHtml);
    return;
  }
  if (url.pathname === '/page-throw') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageThrowHtml);
    return;
  }
  if (url.pathname === '/page-args') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageArgsHtml);
    return;
  }
  if (url.pathname === '/ew.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(workerJs);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const pageUrl = `${origin}/page`;
const pageCancelUrl = `${origin}/page-cancel`;
const pageThrowUrl = `${origin}/page-throw`;
const pageArgsUrl = `${origin}/page-args`;
const workerUrl = `${origin}/ew.js`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
const nondiscriminating = [];
const check = (name, r, isDiscriminating) => {
  const ok = r?.ok === true;
  results.push({ name, ok, detail: ok ? '' : String(r?.detail ?? r), discriminating: isDiscriminating });
  if (!isDiscriminating) nondiscriminating.push(name);
  console.error(`[error-event-dom-exception-cdp] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + String(r?.detail ?? r)}`);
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
const errReport = (page) => page.evaluate(() => {
  const raw = localStorage.getItem('err-report');
  return raw ? JSON.parse(raw) : null;
});

const CHECKS = [
  {
    name: '1 ErrorEvent defaults: message/filename "", lineno/colno 0, error undefined',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const e = new ErrorEvent('error');
            return { ok: e.message === '' && e.filename === '' && e.lineno === 0 && e.colno === 0 && e.error === undefined, detail: JSON.stringify([e.message, e.filename, e.lineno, e.colno, String(e.error)]) };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '2 ErrorEvent init round-trips: message/filename/lineno/colno/error',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const err = new Error('x');
            const e = new ErrorEvent('error', { message: 'm', filename: 'f.js', lineno: 3, colno: 7, error: err });
            const ok = e.message === 'm' && e.filename === 'f.js' && e.lineno === 3 && e.colno === 7 && e.error === err;
            return { ok, detail: ok ? '' : JSON.stringify([e.message, e.filename, e.lineno, e.colno, e.error === err]) };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '3 ErrorEvent instanceof Event + ErrorEvent',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const e = new ErrorEvent('error');
            const ok = e instanceof Event && e instanceof ErrorEvent;
            return { ok, detail: ok ? '' : `instanceof Event=${e instanceof Event} ErrorEvent=${e instanceof ErrorEvent}` };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '4 ErrorEvent attributes are readonly (sloppy assignment ignored)',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const e = new ErrorEvent('error', { message: 'm', lineno: 5 });
            e.message = 'changed';
            e.lineno = 99;
            const ok = e.message === 'm' && e.lineno === 5;
            return { ok, detail: ok ? '' : `message=${e.message} lineno=${e.lineno}` };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '5 ErrorEvent honors EventInit: bubbles true, cancelable true',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const e = new ErrorEvent('error', { bubbles: true, cancelable: true });
            const ok = e.bubbles === true && e.cancelable === true && e.type === 'error';
            return { ok, detail: ok ? '' : `bubbles=${e.bubbles} cancelable=${e.cancelable}` };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '6 DOMException defaults: name "Error", message "", code 0',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const d = new DOMException();
            const ok = d.name === 'Error' && d.message === '' && d.code === 0;
            return { ok, detail: ok ? '' : JSON.stringify([d.name, d.message, d.code]) };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '7 DOMException("m", "IndexSizeError"): name/message/code 1',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const d = new DOMException('m', 'IndexSizeError');
            const ok = d.name === 'IndexSizeError' && d.message === 'm' && d.code === 1;
            return { ok, detail: ok ? '' : JSON.stringify([d.name, d.message, d.code]) };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '8 full 25-name legacy table: each name maps to its code',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const names = ['IndexSizeError', 'DOMStringSizeError', 'HierarchyRequestError', 'WrongDocumentError', 'InvalidCharacterError', 'NoDataAllowedError', 'NoModificationAllowedError', 'NotFoundError', 'NotSupportedError', 'InUseAttributeError', 'InvalidStateError', 'SyntaxError', 'InvalidModificationError', 'NamespaceError', 'InvalidAccessError', 'ValidationError', 'TypeMismatchError', 'SecurityError', 'NetworkError', 'AbortError', 'URLMismatchError', 'QuotaExceededError', 'TimeoutError', 'InvalidNodeTypeError', 'DataCloneError'];
            const bad = [];
            names.forEach((n, i) => {
              if (new DOMException('', n).code !== i + 1) bad.push(n);
            });
            return { ok: bad.length === 0, detail: bad.length ? `wrong code: ${bad.join(',')}` : '' };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '9 unknown DOMException name: code 0',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const d = new DOMException('m', 'NoSuchError');
            const ok = d.name === 'NoSuchError' && d.message === 'm' && d.code === 0;
            return { ok, detail: ok ? '' : JSON.stringify([d.name, d.message, d.code]) };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '10 all 25 *_ERR constants on the DOMException constructor',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const want = { INDEX_SIZE_ERR: 1, DOMSTRING_SIZE_ERR: 2, HIERARCHY_REQUEST_ERR: 3, WRONG_DOCUMENT_ERR: 4, INVALID_CHARACTER_ERR: 5, NO_DATA_ALLOWED_ERR: 6, NO_MODIFICATION_ALLOWED_ERR: 7, NOT_FOUND_ERR: 8, NOT_SUPPORTED_ERR: 9, INUSE_ATTRIBUTE_ERR: 10, INVALID_STATE_ERR: 11, SYNTAX_ERR: 12, INVALID_MODIFICATION_ERR: 13, NAMESPACE_ERR: 14, INVALID_ACCESS_ERR: 15, VALIDATION_ERR: 16, TYPE_MISMATCH_ERR: 17, SECURITY_ERR: 18, NETWORK_ERR: 19, ABORT_ERR: 20, URL_MISMATCH_ERR: 21, QUOTA_EXCEEDED_ERR: 22, TIMEOUT_ERR: 23, INVALID_NODE_TYPE_ERR: 24, DATA_CLONE_ERR: 25 };
            const bad = Object.keys(want).filter((k) => DOMException[k] !== want[k]);
            return { ok: bad.length === 0, detail: bad.length ? `wrong constants: ${bad.join(',')}` : '' };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '11 DOMException instanceof DOMException true, instanceof Error false',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const d = new DOMException('m', 'AbortError');
            const ok = d instanceof DOMException && !(d instanceof Error);
            return { ok, detail: ok ? '' : `instanceof DOMException=${d instanceof DOMException} Error=${d instanceof Error}` };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '12 window.onerror: uncaught throw dispatches a real ErrorEvent with the five attributes',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageThrowUrl, { timeout: 15_000 });
        const rep = await waitFor(page, () => {
          const raw = localStorage.getItem('err-report');
          return raw ? JSON.parse(raw) : null;
        });
        if (!rep) return { ok: false, detail: 'no err-report recorded' };
        const ok = rep.isErrorEvent === true && rep.isEvent === true && rep.message === 'boom-12' &&
          rep.filename === pageThrowUrl && rep.lineno >= 1 && rep.colno >= 1 &&
          rep.errorIsThrown === true && rep.errorIsUndef === false &&
          rep.cancelable === true && rep.type === 'error';
        return { ok, detail: ok ? '' : `rep=${JSON.stringify(rep)} want filename=${pageThrowUrl}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '13 window.onerror return true cancels: listener sees defaultPrevented',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageCancelUrl, { timeout: 15_000 });
        const rep = await waitFor(page, () => {
          const raw = localStorage.getItem('err-report-cancel');
          return raw ? JSON.parse(raw) : null;
        });
        if (!rep) return { ok: false, detail: 'no err-report-cancel recorded' };
        const ok = rep.defaultPrevented === true && rep.isErrorEvent === true;
        return { ok, detail: ok ? '' : `rep=${JSON.stringify(rep)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '14 window.onerror 5-arg call shape still works (M128 pin)',
    discriminating: false,
    run: async (page) => {
      try {
        await page.goto(pageArgsUrl, { timeout: 15_000 });
        const args = await waitFor(page, () => {
          const raw = localStorage.getItem('onerror-args');
          return raw ? JSON.parse(raw) : null;
        });
        if (!args) return { ok: false, detail: 'no onerror-args recorded' };
        const ok = args[0].includes('boom-14') && args[1] === pageArgsUrl && args[2] === 'number' && args[3] === 'number' && args[4] === true;
        return { ok, detail: ok ? '' : `args=${JSON.stringify(args)} want source=${pageArgsUrl}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '15 window.reportError(new Error("boom")) fires the error event with message "boom" and the same object',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageUrl, { timeout: 15_000 });
        const r = await page.evaluate((url) => {
          try {
            localStorage.removeItem('err-report');
            window.__boom = new Error('boom');
            window.reportError(window.__boom);
            const raw = localStorage.getItem('err-report');
            if (!raw) return { ok: false, detail: 'no err-report recorded' };
            const rep = JSON.parse(raw);
            const ok = rep.isErrorEvent === true && rep.message === 'boom' && rep.errorIsBoom === true &&
              rep.filename === url && rep.lineno >= 1 && rep.colno >= 1;
            return { ok, detail: ok ? '' : `rep=${JSON.stringify(rep)}` };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        }, pageUrl);
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '16 insertCell out of range throws IndexSizeError DOMException',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const row = document.getElementById('t').rows[0];
            row.insertCell(5);
            return { ok: false, detail: 'no throw' };
          } catch (e) {
            const ok = e instanceof DOMException && !(e instanceof Error) && e.name === 'IndexSizeError' && e.code === 1 && e.message === 'index is out of range';
            return { ok, detail: ok ? '' : `name=${e.name} code=${e.code} msg=${e.message} instanceof DOMException=${e instanceof DOMException} Error=${e instanceof Error}` };
          }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '17 classList.add("a b") throws InvalidCharacterError DOMException',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            document.getElementById('a').classList.add('a b');
            return { ok: false, detail: 'no throw' };
          } catch (e) {
            const ok = e instanceof DOMException && !(e instanceof Error) && e.name === 'InvalidCharacterError' && e.code === 5;
            return { ok, detail: ok ? '' : `name=${e.name} code=${e.code} instanceof DOMException=${e instanceof DOMException} Error=${e instanceof Error}` };
          }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '18 outerHTML setter on a Document child throws NoModificationAllowedError DOMException',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            document.documentElement.outerHTML = '<p>x</p>';
            return { ok: false, detail: 'no throw' };
          } catch (e) {
            const ok = e instanceof DOMException && !(e instanceof Error) && e.name === 'NoModificationAllowedError' && e.code === 7;
            return { ok, detail: ok ? '' : `name=${e.name} code=${e.code} instanceof DOMException=${e instanceof DOMException} Error=${e instanceof Error}` };
          }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '19 document.evaluate with an unbound prefix throws NamespaceError DOMException',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            document.evaluate('//x:foo', document, null, 0, null);
            return { ok: false, detail: 'no throw' };
          } catch (e) {
            const ok = e instanceof DOMException && !(e instanceof Error) && e.name === 'NamespaceError' && e.code === 14;
            return { ok, detail: ok ? '' : `name=${e.name} code=${e.code} instanceof DOMException=${e instanceof DOMException} Error=${e instanceof Error}` };
          }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '20 AbortController.abort() default reason is an AbortError DOMException',
    discriminating: true,
    run: async (page) => {
      try {
        const r = await page.evaluate(() => {
          try {
            const c = new AbortController();
            c.abort();
            const reason = c.signal.reason;
            const ok = reason instanceof DOMException && !(reason instanceof Error) && reason.name === 'AbortError' && reason.code === 20 && reason.message === 'The operation was aborted';
            return { ok, detail: ok ? '' : `name=${reason.name} code=${reason.code} msg=${reason.message} instanceof DOMException=${reason instanceof DOMException} Error=${reason instanceof Error}` };
          } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
        });
        return r;
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
    },
  },
  {
    name: '21 worker uncaught throw: onerror event is an ErrorEvent with the message set',
    discriminating: true,
    run: async (page) => {
      try {
        await page.goto(pageUrl, { timeout: 15_000 });
        await page.evaluate((url) => {
          window.__workerErr = null;
          const w = new Worker(url);
          w.onmessage = (e) => { window.__workerErr = e.data; };
        }, workerUrl);
        const raw = await waitFor(page, () => window.__workerErr, 15_000);
        if (!raw) return { ok: false, detail: 'no worker error observation posted' };
        const rep = JSON.parse(raw);
        const ok = rep.isErrorEvent === true && rep.isEvent === true && rep.message === 'boom-worker' &&
          rep.filename === '' && rep.lineno === 0 && rep.colno === 0 && rep.errorUndef === true && rep.type === 'error';
        return { ok, detail: ok ? '' : `rep=${JSON.stringify(rep)}` };
      } catch (e) { return { ok: false, detail: `threw ${e.name}: ${e.message}` }; }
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
  console.error(`[error-event-dom-exception-cdp] ERROR ${e?.message ?? e}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}

// Summary: `passed` counts DISCRIMINATING checks only (20);
// the non-discriminating check (14) is reported separately.
// Exit 1 when any check failed (or the harness errored).
const disc = results.filter((r) => r.discriminating);
const discFailed = disc.filter((r) => !r.ok);
const nonDisc = results.filter((r) => !r.discriminating);
const nonDiscPassed = nonDisc.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: disc.filter((r) => r.ok).length,
  total: 21,
  discriminating: disc.length,
  failed: discFailed.map((r) => r.name),
  nondiscriminating: CHECKS.map((c, i) => (c.discriminating ? null : i + 1)).filter((n) => n !== null),
  nondiscriminatingPassed: nonDiscPassed,
}));
if (failed.length > 0) code = 1;
process.exit(code);
