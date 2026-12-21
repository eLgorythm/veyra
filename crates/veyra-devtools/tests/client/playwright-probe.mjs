// Probe (M43): Playwright over CDP against REAL websites — DIAGNOSTIC ONLY.
// Measures how far Veyra gets on real sites; fixes NOTHING.
// One server (`veyra devtools --port 0`), one fresh page per site, sequential.
// Per site: goto (domcontentloaded) -> networkidle attempt -> title ->
// body innerText/textContent -> screenshot -> localStorage probe.
// A site step failing is RECORDED, not fatal: the run continues to the
// next site. Exit 0 = all three sites were attempted and results recorded
// (even if sites failed); exit 1 = infra failure (server did not start /
// browser could not connect). stdout = one JSON object per site (lines
// starting with `{`); progress goes to stderr.
//
// Usage: node playwright-probe.mjs
// Timeout per step: 10_000 ms (plan §2).

import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const SITES = [
  { key: 'example', url: 'https://example.com' },
  { key: 'hackernews', url: 'https://news.ycombinator.com' },
  { key: 'wikipedia', url: 'https://en.wikipedia.org/wiki/Internet' },
];

const STEP_TIMEOUT = 10_000;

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
console.error(`[playwright-probe] server on 127.0.0.1:${port}`);

const results = [];
let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });

  for (const site of SITES) {
    const result = { site: site.key, url: site.url, steps: {}, firstFailure: null };
    const recordFail = (step, error) => {
      const msg = String(error?.message ?? error);
      if (!result.firstFailure) result.firstFailure = { step, error: msg };
      result.steps[step] = { ok: false, error: msg };
    };
    console.error(`[playwright-probe] --- ${site.key}: ${site.url}`);
    const page = await browser.newPage();
    try {
      // 1. goto, domcontentloaded.
      let t0 = Date.now();
      try {
        await page.goto(site.url, { waitUntil: 'domcontentloaded', timeout: STEP_TIMEOUT });
        result.steps.goto = { ok: true, ms: Date.now() - t0, waitUntil: 'domcontentloaded' };
      } catch (e) {
        recordFail('goto', e);
      }

      if (result.steps.goto?.ok) {
        // 2. networkidle attempt (a timeout here is a load-state gap,
        // not a total failure — still recorded as the step result).
        t0 = Date.now();
        try {
          await page.waitForLoadState('networkidle', { timeout: STEP_TIMEOUT });
          result.steps.networkidle = { ok: true, ms: Date.now() - t0 };
        } catch (e) {
          recordFail('networkidle', e);
        }

        // 3. title.
        t0 = Date.now();
        try {
          const title = await page.title({ timeout: STEP_TIMEOUT });
          result.steps.title = { ok: true, ms: Date.now() - t0, title };
        } catch (e) {
          recordFail('title', e);
        }

        // 4. body text: innerText primary, textContent as labelled fallback.
        t0 = Date.now();
        try {
          const body = await page.evaluate(
            () => {
              const b = document.body;
              if (!b) return { bodyExists: false };
              const it = b.innerText;
              const tc = b.textContent;
              return {
                bodyExists: true,
                innerTextPresent: typeof it === 'string',
                innerTextLength: typeof it === 'string' ? it.length : null,
                innerTextFirst200: typeof it === 'string' ? it.slice(0, 200) : null,
                textContentLength: typeof tc === 'string' ? tc.length : null,
                textContentFirst200: typeof tc === 'string' ? tc.slice(0, 200) : null,
              };
            },
            { timeout: STEP_TIMEOUT },
          );
          result.steps.body = { ok: true, ms: Date.now() - t0, ...body };
        } catch (e) {
          recordFail('body', e);
        }

        // 5. screenshot (viewport only; no fullPage — needs scrolling).
        t0 = Date.now();
        try {
          const shot = await page.screenshot({ timeout: STEP_TIMEOUT });
          result.steps.screenshot = { ok: true, ms: Date.now() - t0, bytes: shot.length };
        } catch (e) {
          recordFail('screenshot', e);
        }

        // 6. localStorage probe: typeof (never throws) + direct access.
        t0 = Date.now();
        try {
          const ls = await page.evaluate(
            () => {
              const out = { typeofResult: null, access: null };
              try {
                out.typeofResult = typeof localStorage;
              } catch (e) {
                out.typeofResult = `THREW: ${String(e?.message ?? e)}`;
              }
              try {
                void localStorage;
                out.access = 'present';
              } catch (e) {
                out.access = `${e?.constructor?.name ?? 'Error'}: ${String(e?.message ?? e)}`;
              }
              return out;
            },
            { timeout: STEP_TIMEOUT },
          );
          result.steps.localStorage = { ok: true, ms: Date.now() - t0, ...ls };
        } catch (e) {
          recordFail('localStorage', e);
        }
      } else {
        for (const s of ['networkidle', 'title', 'body', 'screenshot', 'localStorage']) {
          result.steps[s] = { ok: false, skipped: true, error: 'skipped: goto failed' };
        }
      }
    } finally {
      await page.close().catch(() => {});
    }
    console.error(`[playwright-probe] ${site.key} firstFailure: ${JSON.stringify(result.firstFailure)}`);
    console.log(JSON.stringify(result));
    results.push(result);
  }

  await browser.close();
  server.kill('SIGTERM');
  process.exit(0);
} catch (error) {
  // Infra failure (server/connect) OR a per-site harness failure.
  console.error(`[playwright-probe] FATAL: ${String(error?.message ?? error)}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  try {
    if (browser) await browser.close();
  } catch { /* ignore */ }
  server.kill('SIGTERM');
  process.exit(1);
}
