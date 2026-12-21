// Gate 1 (M39): Playwright over CDP — network events.
// connectOverCDP -> newPage -> page.on('request' |
// 'response' | 'requestfinished' | 'requestfailed') ->
// goto('/', { waitUntil: 'networkidle' }) resolves,
// redirect goto resolves to /final, 404 goto resolves with
// a 404 response (NOT a failure), refused-host goto rejects
// with a requestfailed entry carrying a real `net::ERR_*`
// errorText, and waitForLoadState('networkidle') resolves.
//
// The point: the whole network-observability path runs
// through Veyra — the driver's in-flight tracking (which
// `networkidle` is built on) only works when every fetch
// produces the exact `requestWillBeSent` ->
// `responseReceived` -> `loadingFinished` triplet, a
// redirect reuses ONE requestId (with `redirectResponse` on
// the second `requestWillBeSent`), and a failed fetch
// produces `loadingFailed` with a Chrome `net::ERR_*`
// `errorText` the driver stores verbatim.
//
// Usage: node playwright-network.mjs
// Exit code 0 = the whole flow passed. Note: Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down (the server
// is not owned by the client); the script kills the server
// child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// 1x1 transparent PNG (the <img> subresource).
const png1x1 = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

const fixtureHtml =
  '<!doctype html><title>Veyra Network Fixture</title>' +
  '<head><link rel="stylesheet" href="/style.css"><script src="/app.js"></script></head>' +
  '<body style="margin:0"><img src="/img.png" style="display:block;width:10px;height:10px"><div id="t">NETWORK-MARKER</div></body>';
const fixtureFinal =
  '<!doctype html><title>Redirect target</title><body style="margin:0"><div id="t">FINAL</div></body>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/style.css') {
    res.writeHead(200, { 'content-type': 'text/css' });
    res.end('body { color: rgb(1, 2, 3); }');
  } else if (req.url === '/app.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("document.title = 'app-js-ran';");
  } else if (req.url === '/img.png') {
    res.writeHead(200, { 'content-type': 'image/png' });
    res.end(png1x1);
  } else if (req.url === '/redir') {
    res.writeHead(302, { location: '/final' });
    res.end();
  } else if (req.url === '/final') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureFinal);
  } else if (req.url === '/notfound') {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('nope');
  } else {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const base = `http://127.0.0.1:${fixture.address().port}`;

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
    () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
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

// Poll `cond` until true or the timeout (events arrive just
// after the goto promise settles, so a bare read right after
// `goto` can race the driver's event delivery).
const waitFor = async (cond, what, timeoutMs = 10_000) => {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (cond()) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  fail('waitFor', `timed out waiting for ${what}`);
};

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();

  const requests = [];
  const responses = [];
  const finished = [];
  const failed = [];
  page.on('request', (req) => requests.push(req.url()));
  page.on('response', (res) => responses.push({ url: res.url(), status: res.status(), res }));
  page.on('requestfinished', (req) => finished.push(req.url()));
  page.on('requestfailed', (req) => failed.push({ url: req.url(), errorText: req.failure()?.errorText }));

  // (3) Normal load with networkidle: document + css + js +
  // img, all 200, all finished, none failed.
  await page.goto(`${base}/`, { waitUntil: 'networkidle' });
  await waitFor(() => requests.length >= 4, '4 requests for /');
  await waitFor(() => finished.length >= 4, '4 requestfinished for /');
  const seen = (suffix) => requests.some((u) => u.endsWith(suffix));
  if (!seen('/')) fail('goto /', `document request missing: ${JSON.stringify(requests)}`);
  if (!seen('/style.css')) fail('goto /', `stylesheet request missing: ${JSON.stringify(requests)}`);
  if (!seen('/app.js')) fail('goto /', `script request missing: ${JSON.stringify(requests)}`);
  if (!seen('/img.png')) fail('goto /', `image request missing: ${JSON.stringify(requests)}`);
  if (responses.length < 4) fail('goto /', `4 responses expected, got ${JSON.stringify(responses.map((r) => [r.url, r.status]))}`);
  if (!responses.every((r) => r.status === 200)) {
    fail('goto /', `all responses 200, got ${JSON.stringify(responses.map((r) => [r.url, r.status]))}`);
  }
  if (finished.length !== requests.length) {
    fail('goto /', `requestfinished (${finished.length}) == requests (${requests.length})`);
  }
  if (failed.length !== 0) fail('goto /', `no requestfailed expected, got ${JSON.stringify(failed)}`);
  // response.body() for the document (via Network.getResponseBody).
  const docRes = responses.find((r) => r.url === `${base}/`);
  const docBody = await docRes.res.body();
  if (!docBody.toString().includes('NETWORK-MARKER')) {
    fail('goto /', `document body() has the marker: ${docBody.toString().slice(0, 100)}`);
  }

  // (4) Redirect: resolves to /final, /final seen, still no failures.
  const beforeRedir = requests.length;
  const redirRes = await page.goto(`${base}/redir`, { waitUntil: 'networkidle' });
  if (redirRes.url() !== `${base}/final`) {
    fail('goto /redir', `redirect lands on /final, got ${redirRes.url()}`);
  }
  await waitFor(() => requests.slice(beforeRedir).some((u) => u.endsWith('/final')), '/final request seen');
  if (failed.length !== 0) fail('goto /redir', `no requestfailed expected, got ${JSON.stringify(failed)}`);

  // (5) 404 is NOT a failure: goto resolves, the 404 response
  // is recorded, requestfailed stays empty.
  const nfRes = await page.goto(`${base}/notfound`);
  if (nfRes.status() !== 404) fail('goto /notfound', `status 404, got ${nfRes.status()}`);
  await waitFor(() => responses.some((r) => r.url.endsWith('/notfound') && r.status === 404), '404 response recorded');
  if (failed.length !== 0) fail('goto /notfound', `404 is not a failure: ${JSON.stringify(failed)}`);

  // (6) Refused host: goto rejects, and exactly one
  // requestfailed entry carries a real net::ERR_* text.
  const failedBefore = failed.length;
  let threw = false;
  try {
    await page.goto('http://127.0.0.1:1/', { timeout: 5000 });
  } catch {
    threw = true;
  }
  if (!threw) fail('goto refused', 'goto to a refused host must reject');
  await waitFor(() => failed.length > failedBefore, 'requestfailed entry for the refused host');
  const refused = failed[failed.length - 1];
  if (!refused.errorText || !refused.errorText.includes('ERR_')) {
    fail('goto refused', `errorText is a net::ERR_* name, got ${JSON.stringify(refused)}`);
  }

  // (7) waitForLoadState('networkidle') after a normal goto.
  await page.goto(`${base}/`, { waitUntil: 'domcontentloaded' });
  await page.waitForLoadState('networkidle');

  console.log(JSON.stringify({ ok: true }));
  await browser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail('outer', e.message);
}
