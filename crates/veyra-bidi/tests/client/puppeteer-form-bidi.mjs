// Gate 2 (M66): Puppeteer over BiDi — form submission.
// The same assertions as Gate 1 (playwright-form.mjs), driven
// over BiDi. The driver surface is deliberately evaluate-only:
// BiDi has NO `input.performActions` (verified by grep of
// crates/veyra-bidi/src/dispatch.rs — no `input.` arm at all),
// so Puppeteer's `page.click` / `keyboard.press` / `type` (all
// `browsingContext.performActions` -> `input.performActions`)
// cannot run. Clicks go through `el.click()` in evaluate (the
// JS binding runs the default action), selects through
// `page.select()` (JS injection, works over BiDi), and values
// through the `.value` setter in evaluate. The Enter rule is
// therefore CDP-only in Gate 1 — implementing
// `input.performActions` is its own milestone, not M66.
//
// Steps: (1) POST form: set values + click() checkbox/radio/
// submit in evaluate, selectOption via page.select() -> navigation
// -> /form-echo shows method=POST and every successful control's
// pair; (2) GET form: set + click submit -> URL query holds the
// urlencoded pairs; (3) requestSubmit() fires the submit event
// (counting + preventing listener); (4) form.submit() does NOT
// fire it (same listener, navigation proceeds anyway); (5)
// [Enter — NOT covered over BiDi, see header] (6) a submit
// listener calling preventDefault() -> no navigation; (7) reset
// button restores defaults; (8) form reflections.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-form-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const urlDecode = (s) => decodeURIComponent(s.replace(/\+/g, ' '));

const FORM_HTML = `<!DOCTYPE html><html><head><title>Form page</title></head><body style="margin:0"><form id="fpost" action="/form-echo" method="post"><input type="text" id="q" name="q" value="default-q"><input type="hidden" id="hid" name="hid" value="secret"><input type="checkbox" id="agree" name="agree" value="yes" checked><input type="radio" id="r-red" name="color" value="red"><input type="radio" id="r-blue" name="color" value="blue"><select id="pick" name="pick"><option value="a">A</option><option value="b" selected>B</option><option value="c">C</option></select><select id="multi" name="multi" multiple><option value="m1">M1</option><option value="m2">M2</option><option value="m3">M3</option></select><textarea id="bio" name="bio">hello</textarea><input type="submit" id="go" name="send" value="Go"><input type="reset" id="rst" value="Reset"></form><form id="fget" action="/form-echo" method="get"><input type="text" id="gq" name="gq" value=""><input type="submit" id="ggo" value="Search"></form></body></html>`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-form-bidi] ${step} OK`);
};
const has = (text, needle, step) => {
  if (!text.includes(needle)) {
    fail(step, `expected text to include ${JSON.stringify(needle)}, got ${JSON.stringify(text)}`);
  }
  console.error(`[puppeteer-form-bidi] ${step} OK`);
};
const lacks = (text, needle, step) => {
  if (text.includes(needle)) {
    fail(step, `expected text NOT to include ${JSON.stringify(needle)}, got ${JSON.stringify(text)}`);
  }
  console.error(`[puppeteer-form-bidi] ${step} OK`);
};

async function main() {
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

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = '';
  server.stderr.on('data', (chunk) => {
    serverOut += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverOut}`));
    });
  });

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });

    // 1. POST form: values + toggles via evaluate, selects via
    // page.select(), submit via el.click() in evaluate.
    {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-form.html`);
      await page.evaluate(() => {
        document.getElementById('q').value = 'hello world';
        document.getElementById('bio').value = 'line one';
        document.getElementById('agree').click(); // checked -> unchecked
        document.getElementById('agree').click(); // unchecked -> checked
        document.getElementById('r-blue').click();
      });
      await page.select('#pick', 'c');
      await page.select('#multi', 'm1', 'm3');
      await Promise.all([
        page.waitForNavigation({ waitUntil: 'load', timeout: 10_000 }),
        page.evaluate(() => document.getElementById('go').click()),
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
      await page.close();
    }

    // 2. GET form: set + click submit -> query string.
    {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-form.html`);
      await page.evaluate(() => {
        document.getElementById('gq').value = 'search me';
      });
      await Promise.all([
        page.waitForNavigation({ waitUntil: 'load', timeout: 10_000 }),
        page.evaluate(() => document.getElementById('ggo').click()),
      ]);
      eq(page.url(), `${origin}/form-echo?gq=search+me`, '2 GET query urlencoded (space -> +)');
      const echo = await page.evaluate(() => document.getElementById('t').textContent);
      has(echo, 'method=GET', '2 echo method is GET');
      has(echo, 'gq=search me', '2 GET field echoed');
      await page.close();
    }

    // 3. requestSubmit() fires the submit event (counting +
    // preventing listener: count 1, no navigation).
    {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-form.html`);
      await page.evaluate(() => {
        window.__submits = 0;
        document.getElementById('fpost').addEventListener('submit', (e) => {
          window.__submits += 1;
          e.preventDefault();
        });
      });
      await page.evaluate(() => document.getElementById('fpost').requestSubmit());
      await new Promise((r) => setTimeout(r, 500));
      eq(await page.evaluate(() => window.__submits), 1, '3 requestSubmit fires the submit event');
      eq(page.url(), `${origin}/page-form.html`, '3 prevented requestSubmit does not navigate');
      await page.close();
    }

    // 3b. requestSubmit() without prevention navigates with POST.
    {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-form.html`);
      await Promise.all([
        page.waitForNavigation({ waitUntil: 'load', timeout: 10_000 }),
        page.evaluate(() => document.getElementById('fpost').requestSubmit()),
      ]);
      const echo = await page.evaluate(() => document.getElementById('t').textContent);
      has(echo, 'method=POST', '3b requestSubmit navigates with POST');
      has(echo, 'q=default-q', '3b requestSubmit sends the defaults');
      await page.close();
    }

    // 4. form.submit() does NOT fire the submit event (same
    // counting + preventing listener, navigation proceeds anyway).
    {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-form.html`);
      await page.evaluate(() => {
        window.__submits = 0;
        document.getElementById('fpost').addEventListener('submit', (e) => {
          window.__submits += 1;
          e.preventDefault();
        });
      });
      await Promise.all([
        page.waitForNavigation({ waitUntil: 'load', timeout: 10_000 }),
        page.evaluate(() => document.getElementById('fpost').submit()),
      ]);
      const echo = await page.evaluate(() => document.getElementById('t').textContent);
      has(echo, 'method=POST', '4 form.submit() navigates with POST');
      lacks(echo, 'send=Go', '4 form.submit() has no submitter pair');
      await page.close();
    }

    // 5. [Enter — NOT covered over BiDi: no input.performActions.
    // The Enter rule is proven CDP-side in Gate 1 step 5 and at
    // runtime level in Gate 0 (`enter_rule_*`).]

    // 6. A submit listener calling preventDefault() -> no navigation.
    {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-form.html`);
      await page.evaluate(() => {
        document.getElementById('fpost').addEventListener('submit', (e) => e.preventDefault());
      });
      await page.evaluate(() => document.getElementById('go').click());
      await new Promise((r) => setTimeout(r, 800));
      eq(page.url(), `${origin}/page-form.html`, '6 prevented submit does not navigate');
      await page.close();
    }

    // 7. Reset button restores defaults.
    {
      const page = await browser.newPage();
      await page.goto(`${origin}/page-form.html`);
      await page.evaluate(() => {
        document.getElementById('q').value = 'changed';
        document.getElementById('agree').checked = false;
        document.getElementById('pick').value = 'a';
      });
      await page.evaluate(() => document.getElementById('rst').click());
      eq(await page.evaluate(() => document.getElementById('q').value), 'default-q', '7 reset restores text value');
      eq(await page.evaluate(() => document.getElementById('agree').checked), true, '7 reset restores checked');
      eq(await page.evaluate(() => document.getElementById('pick').value), 'b', '7 reset restores selection');
      await page.close();
    }

    // 8. Form reflections + select/option surface.
    {
      const page = await browser.newPage();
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
      await page.close();
    }

    console.error('[puppeteer-form-bidi] ALL STEPS OK');
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill('SIGTERM');
    fixture.close();
  }
}

main().catch((e) => {
  console.error(e && e.stack ? e.stack : e);
  process.exit(1);
});
