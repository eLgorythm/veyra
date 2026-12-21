// Gate 3 (M57): Puppeteer over BiDi — `browsingContext.traverseHistory`.
// `page.goBack()` / `page.goForward()` through the REAL
// puppeteer-core client against the REAL BiDi server, plus a
// JS `history.back()` evaluated over BiDi.
//
// The BiDi tab starts with ONE about:blank entry (unlike CDP's
// two), so goto A/B/C is length 4. A `goBack()` that lands on
// the blank returns null (no document navigation to wait for);
// a `goBack()` past the first entry throws `invalid argument`
// (the plan's §0 decision 3: out-of-range delta is an error,
// mirroring CDP `navigateToHistoryEntry` unknown id -> -32602)
// and the URL stays put. `page.url()` after pushState proves
// the new `browsingContext.historyUpdated` event (Puppeteer
// sets `BrowsingContext.#url` from it).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-traverse-history-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const pageHtml = (marker) =>
  `<html><head><title>Page ${marker}</title></head><body>` +
  `<div id="m">${marker}</div>` +
  `<script>document.getElementById('m').textContent = '${marker}-js';` +
  `window.__pop = [];` +
  `window.addEventListener('popstate', function(e) {` +
  `  window.__pop.push(JSON.stringify(e.state));` +
  `  var log = localStorage.getItem('pop-log') || '';` +
  `  localStorage.setItem('pop-log', log + JSON.stringify(e.state) + ';');` +
  `});</script>` +
  `</body></html>`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-traverse-history-bidi] ${step} OK`);
};

async function main() {
  const fixture = http.createServer((req, res) => {
    const marker = (req.url || '/').slice(1, 2).toUpperCase();
    if (!['A', 'B', 'C'].includes(marker)) {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('<html><body>not found</body></html>');
      return;
    }
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml(marker));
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
    const page = await browser.newPage();

    const marker = () => page.evaluate(() => document.getElementById('m').textContent);
    const histLen = () => page.evaluate(() => history.length);
    const stateP = () => page.evaluate(() => (history.state === null ? null : history.state.p));
    const popLog = () => page.evaluate(() => localStorage.getItem('pop-log'));
    const popJson = () => page.evaluate(() => JSON.stringify(window.__pop));

    // 1. Fresh BiDi tab: one blank entry. goto A/B/C -> length 4.
    eq(await histLen(), 1, '1 fresh length is 1');
    for (const m of ['a', 'b', 'c']) {
      await page.goto(`${origin}/${m}`, { timeout: 10000, waitUntil: 'domcontentloaded' });
    }
    eq(await page.title(), 'Page C', '1 title C');
    eq(await marker(), 'C-js', '1 marker C');
    eq(await histLen(), 4, '1 history.length after A/B/C');
    eq(await page.evaluate(() => history.state), null, '1 state is null');

    // 2. pushState / replaceState over BiDi: state round-trips,
    // and page.url() follows the push (historyUpdated event).
    await page.evaluate(() => history.pushState({ p: 'C1', n: 1 }, '', '/c1'));
    eq(await histLen(), 5, '2 length after pushState');
    eq(await stateP(), 'C1', '2 state.p after pushState');
    eq(await page.evaluate(() => history.state.n), 1, '2 state.n after pushState');
    eq(page.url().endsWith('/c1'), true, '2 url ends /c1 after pushState');
    await page.evaluate(() => history.replaceState({ p: 'C2' }, '', '/c2'));
    eq(await histLen(), 5, '3 length after replaceState');
    eq(await stateP(), 'C2', '3 state.p after replaceState');
    eq(page.url().endsWith('/c2'), true, '3 url ends /c2 after replaceState');

    // 4. page.goBack() over BiDi: lands on C, state null,
    // popstate fired with the null state.
    await page.evaluate(() => localStorage.removeItem('pop-log'));
    await page.goBack();
    eq(await page.title(), 'Page C', '4 title C after goBack');
    eq(await marker(), 'C-js', '4 marker C after goBack');
    eq(await stateP(), null, '4 state null after goBack');
    eq(await popJson(), '["null"]', '4 popstate logged null');
    eq(await popLog(), 'null;', '4 pop-log null');

    // 5. page.goForward() over BiDi: lands on C2 with its state.
    await page.goForward();
    eq(await page.title(), 'Page C', '5 title C after goForward');
    eq(await stateP(), 'C2', '5 state.p C2 after goForward');
    eq(await popLog(), 'null;{"p":"C2"};', '5 popstate logged C2');

    // 6. JS history.back() evaluated over BiDi: lands on C and
    // the popstate log shows it.
    await page.evaluate(() => history.back());
    eq(await page.title(), 'Page C', '6 title C after JS back()');
    eq(await stateP(), null, '6 state null after JS back()');
    eq(await popLog(), 'null;{"p":"C2"};null;', '6 popstate logged null');

    // 7. Walk back to the start: C -> B -> A -> blank (goBack
    // returns null for the blank landing), then one more goBack
    // throws `invalid argument` and the URL stays about:blank.
    await page.goBack();
    eq(await page.title(), 'Page B', '7 title B after goBack');
    await page.goBack();
    eq(await page.title(), 'Page A', '7 title A after goBack');
    const backToBlank = await page.goBack();
    eq(backToBlank, null, '7 goBack to blank returns null');
    eq(page.url(), 'about:blank', '7 url is about:blank');
    eq(await page.title(), '', '7 title blank');
    let threw = '';
    try {
      await page.goBack();
    } catch (e) {
      threw = e.message;
    }
    if (!threw.includes('invalid argument')) {
      fail('7 goBack past start', `expected an invalid argument error, got ${JSON.stringify(threw)}`);
    }
    console.error('[puppeteer-traverse-history-bidi] 7 goBack past start throws invalid argument OK');
    eq(page.url(), 'about:blank', '7 url stays about:blank after error');

    // 8. Walk forward to C again — then one more goForward
    // lands on the pushed C2 entry (step 2's pushState left it
    // in the forward stack) — and only the NEXT goForward,
    // past the last entry, throws.
    await page.goForward();
    eq(await page.title(), 'Page A', '8 title A after goForward');
    await page.goForward();
    eq(await page.title(), 'Page B', '8 title B after goForward');
    await page.goForward();
    eq(await page.title(), 'Page C', '8 title C after goForward');
    await page.goForward();
    eq(await page.title(), 'Page C', '8 title C after goForward to C2');
    eq(await page.evaluate(() => history.state.p), 'C2', '8 state.p C2 after goForward to C2');
    threw = '';
    try {
      await page.goForward();
    } catch (e) {
      threw = e.message;
    }
    if (!threw.includes('invalid argument')) {
      fail('8 goForward past end', `expected an invalid argument error, got ${JSON.stringify(threw)}`);
    }
    console.error('[puppeteer-traverse-history-bidi] 8 goForward past end throws invalid argument OK');

    // 9. Cross-origin pushState throws a SecurityError TypeError.
    const thrown = await page.evaluate(() => {
      try {
        history.pushState({}, '', 'http://example.com/x');
        return 'no-throw';
      } catch (e) {
        return `${e.name}:${e.message}`;
      }
    });
    if (!thrown.includes('SecurityError')) {
      fail('9 cross-origin pushState', `expected a SecurityError, got ${JSON.stringify(thrown)}`);
    }
    console.error('[puppeteer-traverse-history-bidi] 9 cross-origin pushState throws OK');

    // 10. window.onpopstate over BiDi: assignment fires (after
    // the addEventListener handler), assigning null clears it.
    await page.evaluate(() => {
      window.onpopstate = (e) => {
        window.__pop.push(`on:${JSON.stringify(e.state)}`);
      };
    });
    eq(await page.evaluate(() => window.onpopstate !== null), true, '10 onpopstate assigned');
    await page.evaluate(() => window.dispatchEvent(new Event('popstate')));
    eq(await page.evaluate(() => window.__pop.length), 3, '10 both handlers fired');
    eq(await page.evaluate(() => window.__pop[2]), 'on:undefined', '10 onpopstate fired second');
    await page.evaluate(() => {
      window.onpopstate = null;
    });
    eq(await page.evaluate(() => window.onpopstate), null, '10 onpopstate cleared');
    await page.evaluate(() => window.dispatchEvent(new Event('popstate')));
    eq(await page.evaluate(() => window.__pop.length), 4, '10 only addEventListener fired');

    // 11. page.reload() over BiDi waits for the new document
    // (M97, Puppeteer 25.18.1 #15746: reload now passes
    // ignoreSameDocumentNavigation to waitForNavigation, and
    // honours AbortSignal with a throwIfAborted up front).
    // The page is on /c2 (the pushed entry); the reload must
    // return a response, re-run the page script in a FRESH
    // document (the pre-reload window marker is gone), and
    // keep the history state.
    await page.evaluate(() => {
      window.__beforeReload = 1;
    });
    const reloadResp = await page.reload({ timeout: 10000 });
    eq(reloadResp !== null, true, '11 reload returns a response');
    eq(await page.title(), 'Page C', '11 title C after reload');
    eq(await marker(), 'C-js', '11 marker C after reload');
    eq(await page.evaluate(() => typeof window.__beforeReload), 'undefined', '11 fresh document after reload');
    eq(await stateP(), 'C2', '11 state.p C2 survives reload');
    eq(await histLen(), 5, '11 history.length unchanged by reload');
    const rc = new AbortController();
    rc.abort();
    threw = '';
    try {
      await page.reload({ signal: rc.signal });
    } catch (e) {
      threw = e.message;
    }
    if (!threw.toLowerCase().includes('abort')) {
      fail('11 reload with aborted signal', `expected an abort error, got ${JSON.stringify(threw)}`);
    }
    console.error('[puppeteer-traverse-history-bidi] 11 reload with aborted signal throws OK');
    eq(await page.title(), 'Page C', '11 title still C after aborted reload');

    // 12. goBack()/goForward() honour AbortSignal (M97,
    // Puppeteer 25.18.1 #15801: #go now throwIfAborted()s and
    // passes the caller's signal into waitForNavigation;
    // 25.16 ignored the caller's signal entirely and would
    // have navigated). An already-aborted signal must throw
    // before any navigation happens.
    const ac = new AbortController();
    ac.abort();
    threw = '';
    try {
      await page.goBack({ signal: ac.signal });
    } catch (e) {
      threw = e.message;
    }
    if (!threw.toLowerCase().includes('abort')) {
      fail('12 goBack with aborted signal', `expected an abort error, got ${JSON.stringify(threw)}`);
    }
    console.error('[puppeteer-traverse-history-bidi] 12 goBack with aborted signal throws OK');
    eq(await page.title(), 'Page C', '12 title still C after aborted goBack');
    eq(await stateP(), 'C2', '12 state still C2 after aborted goBack');
    threw = '';
    try {
      await page.goForward({ signal: ac.signal });
    } catch (e) {
      threw = e.message;
    }
    if (!threw.toLowerCase().includes('abort')) {
      fail('12 goForward with aborted signal', `expected an abort error, got ${JSON.stringify(threw)}`);
    }
    console.error('[puppeteer-traverse-history-bidi] 12 goForward with aborted signal throws OK');
    eq(await page.title(), 'Page C', '12 title still C after aborted goForward');

    console.log(JSON.stringify({ ok: true, steps: 12 }));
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
  console.error(`[puppeteer-traverse-history-bidi] FAILED: ${err.message}`);
  process.exit(1);
});
