// M159 gate: meter / progress / output value IDL (HTML §4.10.12-14).
// CDP, Playwright 1.65.0. Same 12 checks as
// puppeteer-meter-progress-output-bidi.mjs.
//
// Fixture: bare + fully-specified + inverted-range meters,
// an invalid-attribute meter, indeterminate + determinate
// + max<=0 progresses, two outputs, one label for m0.
// Checks 1-12 mutate in order in one evaluate (state traced
// in the comments); every `take` is guarded so one throwing
// step cannot hide the rest, and every evaluate is total
// (the M157 §4.1 lesson).
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node playwright-meter-progress-output.mjs
// Exit 0 = all 12 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>Meter Progress Output Fixture</title></head><body>
<meter id="m0"></meter>
<meter id="m1" min="0" max="60" value="23.2" low="10" high="50" optimum="40"></meter>
<meter id="m2" min="5" max="3" value="99"></meter>
<meter id="m3" value="abc" min="xx" max="yy" low="zz" high="ww" optimum="qq"></meter>
<progress id="p0"></progress>
<progress id="p1" max="100" value="30"></progress>
<progress id="p2" max="0" value="5"></progress>
<output id="o0">42</output>
<output id="o1"></output>
<label id="lab1" for="m0">Gauge</label>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

// Checks 1-12 run in order in one evaluate; `var`
// throughout: one evaluate, one realm — no cross-evaluate
// const clash (M133/M134/M151 trap).
const COLLECT = () => {
  const obs = {};
  const take = (k, fn) => {
    try { obs[k] = { ok: true, v: fn() }; }
    catch (e) { obs[k] = { ok: false, err: String((e && e.message) || e) }; }
  };
  const byId = (id) => document.getElementById(id);
  const m0 = byId('m0');
  const m1 = byId('m1');
  const m2 = byId('m2');
  const m3 = byId('m3');
  const p0 = byId('p0');
  const p1 = byId('p1');
  const p2 = byId('p2');
  const o0 = byId('o0');
  const o1 = byId('o1');

  // 1: meter defaults (no attributes): value 0, min 0,
  // max 1, low 0, high 1, optimum 0.5.
  take('c1', () => {
    return [m0.value, m0.min, m0.max, m0.low, m0.high, m0.optimum].join(',');
  });
  // 2: meter reflection — the six attributes read back
  // exactly.
  take('c2', () => {
    return [m1.value, m1.min, m1.max, m1.low, m1.high, m1.optimum].join(',');
  });
  // 3: meter setters write through to the attributes (best
  // representation); the read-back stays in range.
  take('c3', () => {
    var m = document.createElement('meter');
    document.body.appendChild(m);
    m.min = 5;
    m.max = 10;
    m.value = 7.5;
    return [m.value, m.getAttribute('value'), m.getAttribute('min'), m.getAttribute('max')].join(',');
  });
  // 4: meter clamping — value above max reads max, below
  // min reads min; an inverted range (min 5, max 3) reads
  // max === min === value === 5.
  take('c4', () => {
    m1.value = 99;
    var hi = m1.value;
    m1.value = -5;
    var lo = m1.value;
    return [hi, lo, m2.value, m2.max].join(',');
  });
  // 5: meter invalid/missing attributes → the spec default
  // for that member.
  take('c5', () => {
    return [m3.value, m3.min, m3.max, m3.low, m3.high, m3.optimum].join(',');
  });
  // 6: progress indeterminate (no `value` attr): value 0,
  // position -1, max 1.
  take('c6', () => {
    return [p0.value, p0.position, p0.max].join(',');
  });
  // 7: progress determinate — value/max reflect, position
  // === value / max; max <= 0 means the maximum is 1.0
  // and the value caps at it.
  take('c7', () => {
    return [p1.value, p1.max, p1.position, p2.max, p2.value, p2.position].join(',');
  });
  // 8: progress setter — setting value makes an
  // indeterminate bar determinate.
  take('c8', () => {
    p0.value = 0.5;
    return [p0.value, p0.position, p0.getAttribute('value')].join(',');
  });
  // 9: output `type === "output"`, readonly (assignment is
  // a no-op in sloppy mode — the read-back is pinned, not
  // a throw).
  take('c9', () => {
    var before = o0.type;
    try { o0.type = 'x'; } catch (e) {}
    return [before, o0.type].join(',');
  });
  // 10: output `defaultValue` reflects text content;
  // setting it (in default mode) replaces the text, and a
  // later direct text change moves the default with it.
  take('c10', () => {
    o1.defaultValue = 'hi';
    var a = [o1.defaultValue, o1.value, o1.textContent].join(',');
    o1.textContent = 'yo';
    var b = [o1.defaultValue, o1.value].join(',');
    return [a, b].join(',');
  });
  // 11: output `value` follows the value mode — setting it
  // reads back the set value while `defaultValue` stays
  // frozen; setting `defaultValue` in value mode touches
  // only the default.
  take('c11', () => {
    o0.value = '7';
    var a = [o0.value, o0.defaultValue, o0.textContent].join(',');
    o0.defaultValue = '9';
    var b = [o0.defaultValue, o0.value].join(',');
    return [a, b].join(',');
  });
  // 12: instanceof / prototype shape + `.labels` still
  // works (M154 regression guard).
  take('c12', () => {
    return [
      m0 instanceof HTMLMeterElement,
      p0 instanceof HTMLProgressElement,
      o0 instanceof HTMLOutputElement,
      m0.labels.length,
    ].join(',');
  });
  return obs;
};

async function main() {
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
    } else {
      res.writeHead(404);
      res.end();
    }
  });
  const fixturePort = await new Promise((resolve) => {
    fixtureServer.listen(0, '127.0.0.1', () => resolve(fixtureServer.address().port));
  });

  const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  let serverOut = '';
  server.stdout.on('data', (d) => { serverOut += d.toString(); });
  const port = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
    const poll = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    };
    server.stdout.on('data', poll);
    server.on('exit', (c) => { clearTimeout(t); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    poll();
  });

  let browser;
  try {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const ctx = browser.contexts()[0] ?? (await browser.newContext());
    const page = await ctx.newPage();
    await page.goto(`http://127.0.0.1:${fixturePort}/`);

    const obs = await page.evaluate(COLLECT);
    const v = (k) => obs[k]?.v;
    const ok = (k) => obs[k]?.ok === true;

    check('1-meter-defaults', ok('c1') && v('c1') === '0,0,1,0,1,0.5', `v=${v('c1')} err=${obs.c1?.err}`);
    check('2-meter-reflection', ok('c2') && v('c2') === '23.2,0,60,10,50,40', `v=${v('c2')} err=${obs.c2?.err}`);
    check('3-meter-setters', ok('c3') && v('c3') === '7.5,7.5,5,10', `v=${v('c3')} err=${obs.c3?.err}`);
    check('4-meter-clamping', ok('c4') && v('c4') === '60,0,5,5', `v=${v('c4')} err=${obs.c4?.err}`);
    check('5-meter-invalid', ok('c5') && v('c5') === '0,0,1,0,1,0.5', `v=${v('c5')} err=${obs.c5?.err}`);
    check('6-progress-indeterminate', ok('c6') && v('c6') === '0,-1,1', `v=${v('c6')} err=${obs.c6?.err}`);
    check('7-progress-determinate', ok('c7') && v('c7') === '30,100,0.3,1,1,1', `v=${v('c7')} err=${obs.c7?.err}`);
    check('8-progress-setter', ok('c8') && v('c8') === '0.5,0.5,0.5', `v=${v('c8')} err=${obs.c8?.err}`);
    check('9-output-type', ok('c9') && v('c9') === 'output,output', `v=${v('c9')} err=${obs.c9?.err}`);
    check('10-output-defaultValue', ok('c10') && v('c10') === 'hi,hi,hi,yo,yo', `v=${v('c10')} err=${obs.c10?.err}`);
    check('11-output-value-mode', ok('c11') && v('c11') === '7,42,7,9,7', `v=${v('c11')} err=${obs.c11?.err}`);
    check('12-instanceof-labels', ok('c12') && v('c12') === 'true,true,true,1', `v=${v('c12')} err=${obs.c12?.err}`);
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixtureServer.close();
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok).map((r) => r.name);
  console.log(JSON.stringify({ ok: failed.length === 0, passed, failed, total: results.length }));
  if (failed.length) process.exitCode = 1;
}

main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
