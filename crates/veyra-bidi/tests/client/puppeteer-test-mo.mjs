// Gate 1 (PRIMARY, M23): the REAL puppeteer-core client against
// the REAL BiDi server — connect (WebDriver BiDi) -> newPage ->
// goto the local fixture -> evaluate an async function that
// installs a MutationObserver, mutates the DOM, awaits two
// microtasks (NO setTimeout — the observer job runs in the drain),
// and returns the collected records as plain data.
//
// The Rust tests pin record identity precisely; this gate proves
// the whole path works through the real BiDi wire: `script.
// evaluate` -> `evaluate_js_awaited` -> drain -> observer job
// -> callback -> serialized result.
//
// Strict: ANY step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line JSON
// summary.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-test-mo.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Veyra MO Fixture</title>' +
  '<body style="margin:0"><div id="a">hello</div><p id="b">world</p></body>';

function fail(message) {
  throw new Error(message);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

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
  console.error(`[puppeteer-test-mo] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const page = await browser.newPage();
    await page.goto(fixtureUrl, { timeout: 10000, waitUntil: 'domcontentloaded' });
    const title = await page.title();
    if (title !== 'Veyra MO Fixture') fail(`title is ${JSON.stringify(title)}`);

    // The observer must CONSTRUCT (no ReferenceError) and deliver
    // records for all three mutation kinds before the async
    // function returns. Two awaits: the first lets the promise
    // continuation run, the second lets the function observe the
    // callback having run (see the Rust test
    // `callback_runs_during_eval_awaited`).
    const records = await page.evaluate(async () => {
      const collected = [];
      const obs = new MutationObserver((recs) => {
        for (const r of recs) {
          collected.push({
            type: r.type,
            targetTag: r.target.nodeName,
            added: r.addedNodes.length,
            addedTag: r.addedNodes.length ? r.addedNodes[0].nodeName : null,
            removed: r.removedNodes.length,
            attributeName: r.attributeName,
            oldValue: r.oldValue,
          });
        }
      });
      obs.observe(document.body, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeOldValue: true,
      });
      const div = document.createElement('div');
      div.id = 'new';
      document.body.appendChild(div);
      document.getElementById('a').setAttribute('id', 'a2');
      document.getElementById('b').setAttribute('data-x', '1');
      document.getElementById('b').textContent = 'changed';
      await Promise.resolve();
      await Promise.resolve();
      return collected;
    });

    if (!Array.isArray(records)) fail(`evaluate returned a non-array: ${JSON.stringify(records)}`);
    if (records.length !== 4) {
      fail(`expected 4 records, got ${records.length}: ${JSON.stringify(records)}`);
    }
    const [append, rename, datax, text] = records;
    if (append.type !== 'childList' || append.targetTag !== 'BODY' || append.added !== 1 || append.addedTag !== 'DIV') {
      fail(`append record wrong: ${JSON.stringify(append)}`);
    }
    if (rename.type !== 'attributes' || rename.targetTag !== 'DIV' || rename.attributeName !== 'id' || rename.oldValue !== 'a') {
      fail(`rename record wrong: ${JSON.stringify(rename)}`);
    }
    if (datax.type !== 'attributes' || datax.targetTag !== 'P' || datax.attributeName !== 'data-x' || datax.oldValue !== null) {
      fail(`data-x record wrong: ${JSON.stringify(datax)}`);
    }
    if (text.type !== 'childList' || text.targetTag !== 'P' || text.added !== 1 || text.addedTag !== '#text' || text.removed !== 1) {
      fail(`textContent record wrong: ${JSON.stringify(text)}`);
    }
    console.log(JSON.stringify({ ok: true, records: records.length }));
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {
        // The server may already be gone (browser.close shuts
        // it down); the child kill below covers the rest.
      }
    }
    server.kill('SIGKILL');
    fixture.close();
  }
}

main().catch((err) => {
  console.error(`[puppeteer-test-mo] FAILED: ${err.message}`);
  process.exit(1);
});
