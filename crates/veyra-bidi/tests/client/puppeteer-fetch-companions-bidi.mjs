// Gate 1 (M83): Puppeteer over BiDi — `URLSearchParams` /
// `Blob` / `FormData` / `AbortController` / `FileReader`
// (the fetch companions), plus the fetch()/XHR body wiring.
// The same assertions as Gate 1 (cdp-fetch-companions.mjs),
// driven over BiDi.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture server (127.0.0.1, no live sites) serves the page
// and /echo2, which returns JSON { ct, body } of the request
// it received (content-type header + raw body).
//
// Assertions (plan §4, 86 total):
//   (1) typeof/instanceof for all five + ArrayBuffer +
//       createObjectURL/revokeObjectURL present since M198 (10);
//   (2) URLSearchParams parse/serialize/get/getAll/set/delete/
//       sort/iteration/size/record+sequence+copy init (16);
//   (3) URL.searchParams live both directions (5);
//   (4) Blob parts/size/type/slice + text()/arrayBuffer()
//       async (9);
//   (5) FormData append/set/get/getAll/has/delete/iteration,
//       ctor errors, FormData(form) (13);
//   (6) fetch() bodies: urlencoded / multipart / Blob +
//       caller CT wins (8);
//   (7) XHR send() bodies + responseType blob/arraybuffer (7);
//   (8) AbortController abort-once/reason/throwIfAborted/
//       onabort + abort-before-fetch rejects (10);
//   (9) FileReader readAsText ordering + readAsDataURL +
//       readAsArrayBuffer (7);
//   (10) M71 payoff: all five flip to "function", `crypto`
//       present (M84).
//
// Usage: node puppeteer-fetch-companions-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Fetch Companions Fixture</title></head>' +
  '<body style="margin:0"><form id="f"><input name="user" value="El">' +
  '<input name="n" value="1"><input name="n" value="2"></form>' +
  'fetch companions fixture</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
    return;
  }
  if (url.pathname === '/echo2') {
    const chunks = [];
    req.on('data', (c) => {
      chunks.push(c);
    });
    req.on('end', () => {
      const body = Buffer.concat(chunks).toString('utf8');
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(
        JSON.stringify({
          ct: req.headers['content-type'] || null,
          body,
        }),
      );
    });
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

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
    // Puppeteer's goto waits for `document.readyState ===
    // "complete"` (M80).
    await page.goto(fixtureUrl, { timeout: 30_000 });

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-fetch-companions-bidi] ${step} OK`);
};
const includes = (got, needle, step) => {
  if (typeof got !== 'string' || !got.includes(needle)) {
    fail(step, `expected ${JSON.stringify(got)} to include ${JSON.stringify(needle)}`);
  }
  console.error(`[puppeteer-fetch-companions-bidi] ${step} OK`);
};

    // Poll helper: async results (fetch / Blob / FileReader)
    // land in page globals from a job-drained evaluate; poll
    // until the probe function returns non-null.
    const waitFor = async (step, fn, timeout = 30_000) => {
      const start = Date.now();
      for (;;) {
        const v = await page.evaluate(fn);
        if (v !== null && v !== undefined) return v;
        if (Date.now() - start > timeout) fail(step, 'timed out waiting for result');
        await new Promise((r) => setTimeout(r, 50));
      }
    };
    const waitForResult = (step) => waitFor(step, () => window.__r);

    // (1) presence / shape.
    const presence = await page.evaluate(() => [
      typeof URLSearchParams,
      typeof Blob,
      typeof FormData,
      typeof AbortController,
      typeof AbortSignal,
      typeof FileReader,
      typeof ArrayBuffer,
      typeof URL.createObjectURL,
      typeof URL.revokeObjectURL,
      new Blob(['x']) instanceof Blob,
    ]);
    eq(presence[0], 'function', 'typeof URLSearchParams');
    eq(presence[1], 'function', 'typeof Blob');
    eq(presence[2], 'function', 'typeof FormData');
    eq(presence[3], 'function', 'typeof AbortController');
    eq(presence[4], 'function', 'typeof AbortSignal');
    eq(presence[5], 'function', 'typeof FileReader');
    eq(presence[6], 'function', 'typeof ArrayBuffer');
    eq(presence[7], 'function', 'URL.createObjectURL present (M198)');
    eq(presence[8], 'function', 'URL.revokeObjectURL present (M198)');
    eq(presence[9], true, 'Blob instanceof Blob');

    // (2) URLSearchParams.
    const p = await page.evaluate(() => {
      const p = new URLSearchParams('a=1&b=2&b=3&c=x+y&d=%41%42&e=%');
      const out = [];
      out.push(p.toString());
      out.push(p.get('b'));
      out.push(p.getAll('b').join(','));
      out.push(p.get('c'));
      out.push(p.get('d'));
      out.push(p.get('e'));
      out.push(p.has('a'));
      p.set('a', '9');
      p.delete('b');
      p.append('z', 'a b&c=d');
      out.push(p.toString());
      p.sort();
      out.push(p.toString());
      out.push(p.size);
      out.push([...p.keys()].join(','));
      out.push([...p.entries()].map(([k, v]) => k + '=' + v).join(';'));
      out.push(new URLSearchParams('?x=1').toString());
      out.push(new URLSearchParams([['k', 'v']]).toString());
      out.push(new URLSearchParams({ m: 'n' }).toString());
      out.push(new URLSearchParams(new URLSearchParams('u=v')).toString());
      return out;
    });
    eq(p[0], 'a=1&b=2&b=3&c=x+y&d=AB&e=%25', 'params toString');
    eq(p[1], '2', 'params get first');
    eq(p[2], '2,3', 'params getAll');
    eq(p[3], 'x y', 'params + decodes to space');
    eq(p[4], 'AB', 'params %XX decodes');
    eq(p[5], '%', 'params malformed % kept literally');
    eq(p[6], true, 'params has');
    eq(p[7], 'a=9&c=x+y&d=AB&e=%25&z=a+b%26c%3Dd', 'params set/delete/append');
    eq(p[8], 'a=9&c=x+y&d=AB&e=%25&z=a+b%26c%3Dd', 'params sort');
    eq(p[9], 5, 'params size');
    eq(p[10], 'a,c,d,e,z', 'params keys()');
    eq(p[11], 'a=9;c=x y;d=AB;e=%;z=a b&c=d', 'params entries()');
    eq(p[12], 'x=1', 'params leading ? stripped');
    eq(p[13], 'k=v', 'params sequence init');
    eq(p[14], 'm=n', 'params record init');
    eq(p[15], 'u=v', 'params copy init');

    // (3) URL.searchParams is live both directions.
    const live = await page.evaluate(() => {
      const u = new URL('https://example.com/p?a=1&b=2');
      const out = [];
      u.searchParams.append('c', '3');
      out.push(u.href);
      u.searchParams.set('a', '9');
      out.push(u.href);
      u.search = '?x=1';
      out.push(u.searchParams.toString());
      out.push(u.searchParams.get('a'));
      out.push(u.searchParams === u.searchParams);
      return out;
    });
    eq(live[0], 'https://example.com/p?a=1&b=2&c=3', 'searchParams append updates href');
    eq(live[1], 'https://example.com/p?a=9&b=2&c=3', 'searchParams set updates href');
    eq(live[2], 'x=1', 'search= refreshes params');
    eq(live[3], null, 'search= drops old params');
    eq(live[4], true, 'searchParams is the same object');

    // (4) Blob (sync shape + async text()/arrayBuffer()).
    const b = await page.evaluate(() => {
      const b = new Blob(['hello', ' ', new Blob(['world']), '!'], { type: 'TEXT/Plain' });
      const out = [];
      out.push(b.size);
      out.push(b.type);
      out.push(b.slice(0, 5).size);
      out.push(b.slice(99, 200).size);
      out.push(b.slice(-5).size);
      out.push(new Blob(['x'], { type: 'text/html; charset=utf-8' }).type);
      out.push(new Blob().size);
      return out;
    });
    eq(b[0], 12, 'blob size flattens parts');
    eq(b[1], 'text/plain', 'blob type lowercased');
    eq(b[2], 5, 'blob slice size');
    eq(b[3], 0, 'blob slice past end is empty');
    eq(b[4], 5, 'blob slice negative start');
    eq(b[5], 'text/html; charset=utf-8', 'blob type keeps parameters');
    eq(b[6], 0, 'empty blob size 0');
    await page.evaluate(() => {
      window.__t = null;
      window.__l = null;
      const blob = new Blob(['héllo']);
      blob.text().then((t) => {
        window.__t = t;
      });
      blob.arrayBuffer().then((a) => {
        window.__l = new Uint8Array(a).length;
      });
    });
    const blobAsync = await waitFor('blob text()/arrayBuffer()', () =>
      window.__t !== null && window.__l !== null ? [window.__t, window.__l] : null,
    );
    eq(blobAsync[0], 'héllo', 'blob text() resolves UTF-8');
    eq(blobAsync[1], 6, 'blob arrayBuffer() byte length');

    // (5) FormData.
    const fd = await page.evaluate(() => {
      const fd = new FormData();
      fd.append('a', '1');
      fd.append('a', '2');
      fd.set('a', '3');
      fd.append('b', new Blob(['data'], { type: 'text/plain' }), 'file.txt');
      fd.append('c', new Blob(['x']));
      const out = [];
      out.push(fd.get('a'));
      out.push(fd.getAll('a').join(','));
      out.push(fd.get('b') instanceof Blob);
      out.push(fd.get('b').size);
      out.push(fd.has('b'));
      fd.delete('a');
      out.push(fd.has('a'));
      out.push([...fd.keys()].join(','));
      out.push(
        [...fd.entries()]
          .map(([k, v]) => k + '=' + (v instanceof Blob ? 'BLOB' : v))
          .join(';'),
      );
      return out;
    });
    eq(fd[0], '3', 'formdata get after set');
    eq(fd[1], '3', 'formdata getAll after set');
    eq(fd[2], true, 'formdata blob value is a Blob');
    eq(fd[3], 4, 'formdata blob value size');
    eq(fd[4], true, 'formdata has');
    eq(fd[5], false, 'formdata delete removes');
    eq(fd[6], 'b,c', 'formdata keys()');
    eq(fd[7], 'b=BLOB;c=BLOB', 'formdata entries()');
    const fdErrs = await page.evaluate(() => {
      const out = [];
      const t = (f) => {
        try {
          f();
          out.push('no-throw');
        } catch (e) {
          out.push(e.name + ': ' + e.message);
        }
      };
      t(() => new FormData({}));
      t(() => new FormData(document.createElement('div')));
      t(() =>
        new FormData(document.createElement('form'), document.createElement('div')),
      );
      return out;
    });
    includes(fdErrs[0], 'first argument is not a form element', 'FormData({}) throws');
    includes(fdErrs[1], 'first argument is not a form element', 'FormData(div) throws');
    includes(fdErrs[2], 'submitter is not a submit button', 'FormData(form, div) throws');
    const fdForm = await page.evaluate(() => {
      const fd = new FormData(document.getElementById('f'));
      return [fd.get('user'), fd.getAll('n').join(',')];
    });
    eq(fdForm[0], 'El', 'FormData(form) reads named controls');
    eq(fdForm[1], '1,2', 'FormData(form) duplicate names');

    // (6) fetch() bodies.
    await page.evaluate(() => {
      window.__r = null;
      const results = [];
      const push = () => {
        if (results.length === 4) window.__r = results;
      };
      const p = new URLSearchParams('a=1&b=x y');
      fetch('/echo2', { method: 'POST', body: p })
        .then((r) => r.json())
        .then((j) => {
          results.push(j);
          push();
        });
      const fd = new FormData();
      fd.append('name', 'El');
      fd.append('file', new Blob(['hello'], { type: 'text/plain' }), 'a.txt');
      fetch('/echo2', { method: 'POST', body: fd })
        .then((r) => r.json())
        .then((j) => {
          results.push(j);
          push();
        });
      fetch('/echo2', {
        method: 'POST',
        body: new Blob(['raw'], { type: 'text/csv' }),
        headers: { 'Content-Type': 'application/custom' },
      })
        .then((r) => r.json())
        .then((j) => {
          results.push(j);
          push();
        });
      fetch('/echo2', { method: 'POST', body: new Blob(['raw2']) })
        .then((r) => r.json())
        .then((j) => {
          results.push(j);
          push();
        });
    });
    const fb = await waitForResult('fetch bodies');
    const byCt = (ct) => fb.find((r) => r.ct === ct);
    const paramsEcho = byCt('application/x-www-form-urlencoded');
    eq(paramsEcho.body, 'a=1&b=x+y', 'fetch URLSearchParams body');
    const formEcho = fb.find((r) => typeof r.ct === 'string' && r.ct.startsWith('multipart/form-data'));
    includes(formEcho.ct, 'boundary=----VeyraFormBoundary', 'fetch FormData boundary CT');
    includes(formEcho.body, 'Content-Disposition: form-data; name="name"', 'fetch FormData text part');
    includes(
      formEcho.body,
      'Content-Disposition: form-data; name="file"; filename="a.txt"',
      'fetch FormData file part + filename',
    );
    includes(formEcho.body, 'Content-Type: text/plain', 'fetch FormData blob CT');
    includes(formEcho.body, 'hello', 'fetch FormData blob bytes');
    const customEcho = byCt('application/custom');
    eq(customEcho.body, 'raw', 'fetch Blob body with caller CT');
    const plainEcho = fb.find((r) => r.ct === null);
    eq(plainEcho.body, 'raw2', 'fetch Blob body without CT sends none');

    // (7) XHR send() bodies + responseType blob/arraybuffer.
    await page.evaluate(() => {
      window.__r = null;
      const out = {};
      const x1 = new XMLHttpRequest();
      x1.open('POST', '/echo2');
      x1.responseType = 'blob';
      x1.onload = () => {
        const blob = x1.response;
        out.blobType = blob.type;
        out.blobSize = blob.size;
        out.isBlob = blob instanceof Blob;
        blob.text().then((t) => {
          out.blobText = t;
          if (out.bufText !== undefined) window.__r = out;
        });
      };
      x1.send(new URLSearchParams('a=1'));
      const x2 = new XMLHttpRequest();
      x2.open('POST', '/echo2');
      x2.responseType = 'arraybuffer';
      x2.onload = () => {
        out.isBuf = x2.response instanceof ArrayBuffer;
        const u = new Uint8Array(x2.response);
        out.bufText = String.fromCharCode(...u);
        if (out.blobText !== undefined) window.__r = out;
      };
      x2.send(new FormData());
    });
    const xr = await waitForResult('xhr bodies');
    eq(xr.blobType, 'application/json', 'xhr blob response type from CT');
    eq(xr.isBlob, true, 'xhr responseType blob is a Blob');
    includes(xr.blobText, '"ct":"application/x-www-form-urlencoded"', 'xhr blob text CT');
    includes(xr.blobText, '"body":"a=1"', 'xhr blob text body');
    eq(xr.blobSize, xr.blobText.length, 'xhr blob size matches text length');
    eq(xr.isBuf, true, 'xhr responseType arraybuffer is an ArrayBuffer');
    includes(xr.bufText, 'multipart/form-data; boundary=----VeyraFormBoundary', 'xhr arraybuffer multipart');

    // (8) AbortController.
    await page.evaluate(() => {
      window.__r = null;
      const out = {};
      const c = new AbortController();
      out.sameSignal = c.signal === c.signal;
      out.abortedBefore = c.signal.aborted;
      out.reasonName = c.signal.reason.name;
      let fired = 0;
      c.signal.addEventListener('abort', () => {
        fired++;
      });
      c.signal.onabort = () => {
        fired += 10;
      };
      c.abort();
      out.abortedAfter = c.signal.aborted;
      out.fired = fired;
      c.abort();
      out.fired2 = fired;
      try {
        c.signal.throwIfAborted();
        out.threw = 'no-throw';
      } catch (e) {
        out.threw = e.name;
      }
      const c2 = new AbortController();
      c2.abort(new Error('custom'));
      out.customReason = c2.signal.reason.message;
      const c3 = new AbortController();
      c3.abort();
      fetch('/echo2', { signal: c3.signal })
        .then(() => {
          out.fetchOutcome = 'resolved';
          window.__r = out;
        })
        .catch((e) => {
          out.fetchOutcome = 'rejected:' + e.name;
          window.__r = out;
        });
    });
    const ab = await waitForResult('abort');
    eq(ab.sameSignal, true, 'controller .signal is the same object');
    eq(ab.abortedBefore, false, 'signal not aborted before abort()');
    eq(ab.reasonName, 'AbortError', 'default reason name is AbortError');
    eq(ab.abortedAfter, true, 'signal aborted after abort()');
    eq(ab.fired, 11, 'abort fires listener + onabort once');
    eq(ab.fired2, 11, 'second abort() is a no-op');
    eq(ab.threw, 'AbortError', 'throwIfAborted throws AbortError');
    eq(ab.customReason, 'custom', 'abort(reason) stores the reason');
    eq(ab.fetchOutcome, 'rejected:AbortError', 'abort-before-fetch rejects');
    eq(
      await page.evaluate(() => {
        try {
          new AbortSignal();
          return 'no-throw';
        } catch (e) {
          return e.name;
        }
      }),
      'TypeError',
      'new AbortSignal() throws TypeError',
    );

    // (9) FileReader.
    const fr1 = await page.evaluate(() => {
      window.__r = null;
      const r = new FileReader();
      const events = [];
      r.onloadstart = () => events.push('loadstart');
      r.addEventListener('load', () => events.push('load'));
      r.onloadend = () => {
        events.push('loadend');
        window.__r = { rs: r.readyState, result: r.result, events: events.join(',') };
      };
      r.readAsText(new Blob(['hello world']));
      window.__reader = r;
      window.__events = events;
      return { rs: r.readyState, result: r.result };
    });
    eq(fr1.rs, 1, 'readAsText: readyState 1 immediately');
    eq(fr1.result, null, 'readAsText: result null immediately');
    const fr2 = await waitForResult('file reader text');
    eq(fr2.rs, 2, 'readAsText: readyState 2 after drain');
    eq(fr2.result, 'hello world', 'readAsText: result after drain');
    eq(fr2.events, 'loadstart,load,loadend', 'readAsText: event order');
    await page.evaluate(() => {
      window.__r = null;
      const r = new FileReader();
      const r2 = new FileReader();
      r.readAsDataURL(new Blob(['AB'], { type: 'text/plain' }));
      r2.readAsArrayBuffer(new Blob(['AB']));
      // r2's job runs second, so its loadend sees both results.
      r2.onloadend = () => {
        window.__r = {
          dataUrl: r.result,
          buf: r2.result ? Array.from(new Uint8Array(r2.result)).join(',') : null,
        };
      };
    });
    const fr3 = await waitForResult('file reader data url');
    eq(fr3.dataUrl, 'data:text/plain;base64,QUI=', 'readAsDataURL prefix + base64');
    eq(fr3.buf, '65,66', 'readAsArrayBuffer bytes');

    // (10) M71 payoff: all five flip to "function", `crypto`
    // present (M84).
    eq(
      await page.evaluate(() => [
        typeof URLSearchParams,
        typeof Blob,
        typeof FormData,
        typeof AbortController,
        typeof FileReader,
        typeof crypto,
      ].join('|')),
      'function|function|function|function|function|object',
      'M71 checklist: five flip, crypto present (M84)',
    );

    console.error('[puppeteer-fetch-companions-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-fetch-companions-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
