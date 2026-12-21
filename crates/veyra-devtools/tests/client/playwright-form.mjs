// Gate 1 (M66): Playwright over CDP — form submission.
// Local fixture server (the page + the echo endpoint live here,
// not in the Rust TestServer — the CDP gates are self-contained):
//   1. POST form: fill + check + selectOption (single + multi),
//      click submit -> navigation -> /form-echo shows method=POST
//      and every successful control's pair (unchecked box / radio
//      absent, submitter pair present);
//   2. GET form: fill + click submit -> URL query holds the
//      urlencoded pairs (space -> +), echo shows method=GET;
//   3. requestSubmit() via evaluate: the `submit` listener fires;
//   4. form.submit() via evaluate: the `submit` listener does NOT fire;
//   5. Enter in the single text input of the GET form submits;
//   6. a `submit` listener calling preventDefault() -> no navigation;
//   7. reset button restores defaults (value + checked + selection);
//   8. form reflections: action (resolved), method, enctype,
//      select.value / options.length / option.selected.
// Note (M66 deviation): VeyraUrl drops fragments at parse, so the
// GET step asserts the query string only, never the fragment.
//
// Usage: VEYRA_BIN=/path/to/veyra node playwright-form.mjs
// (default binary is target/debug/veyra, like the other gate scripts.)
// Exit 0 = all assertions passed. Note: Playwright's `browser.close()`
// on a connectOverCDP browser only disconnects — it does NOT shut the
// server down; the script kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin =
  process.env.VEYRA_BIN ||
  new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const urlDecode = (s) =>
  decodeURIComponent(s.replace(/\+/g, ' '));

const FORM_HTML = `<!DOCTYPE html><html><head><title>Form page</title></head><body style="margin:0"><form id="fpost" action="/form-echo" method="post"><input type="text" id="q" name="q" value="default-q"><input type="hidden" id="hid" name="hid" value="secret"><input type="checkbox" id="agree" name="agree" value="yes" checked><input type="radio" id="r-red" name="color" value="red"><input type="radio" id="r-blue" name="color" value="blue"><select id="pick" name="pick"><option value="a">A</option><option value="b" selected>B</option><option value="c">C</option></select><select id="multi" name="multi" multiple><option value="m1">M1</option><option value="m2">M2</option><option value="m3">M3</option></select><textarea id="bio" name="bio">hello</textarea><input type="submit" id="go" name="send" value="Go"><input type="reset" id="rst" value="Reset"></form><form id="fget" action="/form-echo" method="get"><input type="text" id="gq" name="gq" value=""><input type="submit" id="ggo" value="Search"></form></body></html>`;

const fixture = http.createServer((req, res) => {
  const [path] = req.url.split('?');
  if (path === '/page-form.html') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(FORM_HTML);
    return;
  }
  if (path === '/form-echo') {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const raw =
        req.method === 'GET'
          ? req.url.split('?')[1] || ''
          : Buffer.concat(chunks).toString('utf8');
      const lines = [`method=${req.method}`];
      for (const pair of raw.split('&')) {
        if (!pair) continue;
        const [k, v = ''] = pair.split('=');
        lines.push(`${urlDecode(k)}=${urlDecode(v)}`);
      }
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(
        `<!DOCTYPE html><html><head><title>Echo</title></head><body style="margin:0"><div id="t">${lines.join('\n')}</div></body></html>`,
      );
    });
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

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
  fixture.close();
  process.exit(1);
};

const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-form] ${step} OK`);
};

const has = (text, needle, step) => {
  if (!text.includes(needle)) {
    fail(step, `expected text to include ${JSON.stringify(needle)}, got ${JSON.stringify(text)}`);
  }
  console.error(`[playwright-form] ${step} OK`);
};

const lacks = (text, needle, step) => {
  if (text.includes(needle)) {
    fail(step, `expected text NOT to include ${JSON.stringify(needle)}, got ${JSON.stringify(text)}`);
  }
  console.error(`[playwright-form] ${step} OK`);
};

let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);

  // 1. POST form: fill + check + selectOption, click submit.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await page.fill('#q', 'hello world');
    await page.check('#agree');
    // The fixture checkbox starts checked; uncheck then re-check
    // so the toggle path is exercised both ways.
    await page.uncheck('#agree');
    await page.check('#agree');
    await page.check('#r-blue');
    await page.selectOption('#pick', 'c');
    await page.selectOption('#multi', ['m1', 'm3']);
    await page.fill('#bio', 'line one');
    await Promise.all([
      page.waitForURL('**/form-echo*', { timeout: 10_000 }),
      page.click('#go'),
    ]);
    eq(page.url(), `${origin}/form-echo`, '1 landed on /form-echo');
    const echo = await page.evaluate(() => document.getElementById('t').textContent);
    has(echo, 'method=POST', '1 echo method is POST');
    has(echo, 'q=hello world', '1 text field submitted (space decoded)');
    has(echo, 'hid=secret', '1 hidden field submitted');
    has(echo, 'agree=yes', '1 checked checkbox submitted');
    has(echo, 'color=blue', '1 checked radio submitted');
    lacks(echo, 'color=red', '1 unchecked radio absent');
    has(echo, 'pick=c', '1 single select submitted');
    has(echo, 'multi=m1', '1 multi select first value');
    has(echo, 'multi=m3', '1 multi select second value');
    lacks(echo, 'multi=m2', '1 multi select unselected absent');
    has(echo, 'bio=line one', '1 textarea submitted');
    has(echo, 'send=Go', '1 submitter pair submitted');
    await ctx.close();
  }

  // 2. GET form: fill + click submit -> query string.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await page.fill('#gq', 'search me');
    await Promise.all([
      page.waitForURL('**/form-echo?*', { timeout: 10_000 }),
      page.click('#ggo'),
    ]);
    eq(page.url(), `${origin}/form-echo?gq=search+me`, '2 GET query urlencoded (space -> +)');
    const echo = await page.evaluate(() => document.getElementById('t').textContent);
    has(echo, 'method=GET', '2 echo method is GET');
    has(echo, 'gq=search me', '2 GET field echoed');
    await ctx.close();
  }

  // 3. requestSubmit() fires the submit event, then navigates.
  // Proof shape: a listener that counts AND prevents. If the
  // event fires, the count is 1 and the navigation is blocked.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await page.evaluate(() => {
      window.__submits = 0;
      document.getElementById('fpost').addEventListener('submit', (e) => {
        window.__submits += 1;
        e.preventDefault();
      });
    });
    await page.evaluate(() => document.getElementById('fpost').requestSubmit());
    await page.waitForTimeout(500);
    eq(await page.evaluate(() => window.__submits), 1, '3 requestSubmit fires the submit event');
    eq(page.url(), `${origin}/page-form.html`, '3 prevented requestSubmit does not navigate');
    await ctx.close();
  }

  // 3b. requestSubmit() without prevention navigates with POST.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await Promise.all([
      page.waitForURL('**/form-echo*', { timeout: 10_000 }),
      page.evaluate(() => document.getElementById('fpost').requestSubmit()),
    ]);
    const echo = await page.evaluate(() => document.getElementById('t').textContent);
    has(echo, 'method=POST', '3b requestSubmit navigates with POST');
    has(echo, 'q=default-q', '3b requestSubmit sends the defaults');
    await ctx.close();
  }

  // 4. form.submit() does NOT fire the submit event.
  // Proof shape: the same counting + preventing listener. If the
  // event fired, preventDefault would block the navigation — but
  // the navigation proceeds, so the listener never ran.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await page.evaluate(() => {
      window.__submits = 0;
      document.getElementById('fpost').addEventListener('submit', (e) => {
        window.__submits += 1;
        e.preventDefault();
      });
    });
    await Promise.all([
      page.waitForURL('**/form-echo*', { timeout: 10_000 }),
      page.evaluate(() => document.getElementById('fpost').submit()),
    ]);
    const echo = await page.evaluate(() => document.getElementById('t').textContent);
    has(echo, 'method=POST', '4 form.submit() navigates with POST');
    lacks(echo, 'send=Go', '4 form.submit() has no submitter pair');
    await ctx.close();
  }

  // 5. Enter in the single text input of the GET form submits.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await page.fill('#gq', 'enter test');
    await Promise.all([
      page.waitForURL('**/form-echo?*', { timeout: 10_000 }),
      page.keyboard.press('Enter'),
    ]);
    eq(page.url(), `${origin}/form-echo?gq=enter+test`, '5 Enter submits the GET form');
    await ctx.close();
  }

  // 6. A submit listener calling preventDefault() -> no navigation.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await page.evaluate(() => {
      document.getElementById('fpost').addEventListener('submit', (e) => e.preventDefault());
    });
    await page.click('#go');
    await page.waitForTimeout(800);
    eq(page.url(), `${origin}/page-form.html`, '6 prevented submit does not navigate');
    await ctx.close();
  }

  // 7. Reset button restores defaults.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    await page.fill('#q', 'changed');
    await page.uncheck('#agree');
    await page.selectOption('#pick', 'a');
    await page.click('#rst');
    eq(await page.evaluate(() => document.getElementById('q').value), 'default-q', '7 reset restores text value');
    eq(await page.evaluate(() => document.getElementById('agree').checked), true, '7 reset restores checked');
    eq(await page.evaluate(() => document.getElementById('pick').value), 'b', '7 reset restores selection');
    await ctx.close();
  }

  // 8. Form reflections + select/option surface.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(`${origin}/page-form.html`);
    const refl = await page.evaluate(() => {
      const f = document.getElementById('fpost');
      const pick = document.getElementById('pick');
      return {
        action: f.action,
        method: f.method,
        enctype: f.enctype,
        pickValue: pick.value,
        optionsLength: pick.options.length,
        optionBSelected: pick.options[1].selected,
        optionBValue: pick.options[1].value,
        optionBLabel: pick.options[1].label,
      };
    });
    eq(refl.action, `${origin}/form-echo`, '8 form.action is the resolved URL');
    eq(refl.method, 'post', '8 form.method is lowercased');
    eq(refl.enctype, 'application/x-www-form-urlencoded', '8 form.enctype is normalised');
    eq(refl.pickValue, 'b', '8 select.value is the selected option');
    eq(refl.optionsLength, 3, '8 select.options.length');
    eq(refl.optionBSelected, true, '8 option.selected reads back');
    eq(refl.optionBValue, 'b', '8 option.value');
    eq(refl.optionBLabel, 'B', '8 option.label falls back to text');
    await ctx.close();
  }

  console.error('[playwright-form] ALL STEPS OK');
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail('top-level', String(e && e.stack ? e.stack : e));
}
