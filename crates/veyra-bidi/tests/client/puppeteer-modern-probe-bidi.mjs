// Probe (M71): Puppeteer over BiDi against MODERN websites — DIAGNOSTIC ONLY.
// Measures how far Veyra gets on modern JS-heavy sites; fixes NOTHING.
// The server is spawned here (debug `veyra bidi --port 0`; the port is
// parsed from its stdout) and killed in `finally` — `browser.close()`
// sends BiDi `browser.close`, which shuts the server down, but the kill
// is belt-and-braces. One fresh page per site, sequential.
// Per site: goto (domcontentloaded, 60s) -> load poll via readyState
// (30s; a hang is a load-state gap, not a total failure) -> title ->
// body innerText -> framework mount root (read from DOM at runtime) ->
// screenshot bytes -> pageerror/console errors (first 3) -> network counts.
// Then ONE API-existence checklist per driver (evaluate, existence only).
// A site step failing is RECORDED, not fatal: the run continues to the
// next site. Exit 0 = all 36 sites were attempted and results recorded
// (even if sites failed); exit 1 = infra failure (server did not start /
// browser could not connect). stdout = one JSON object per site plus one
// checklist object (lines starting with `{`); progress goes to stderr.
//
// Usage: node puppeteer-modern-probe-bidi.mjs
// Timeouts: 60_000 ms per goto, 30_000 ms per evaluate / load poll.

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const SITES = [
  // === MODERN FRAMEWORKS & SPA (6) ===
  { key: 'react-dev', url: 'https://react.dev/' },
  { key: 'vuejs-org', url: 'https://vuejs.org/' },
  { key: 'nextjs-org', url: 'https://nextjs.org/' },
  { key: 'svelte-dev', url: 'https://svelte.dev/' },
  { key: 'angular-dev', url: 'https://angular.dev/' },
  { key: 'todomvc', url: 'https://todomvc.com/' },
  // === WEB STANDARDS & ENGINE COMPLIANCE (6) ===
  { key: 'wpt-live', url: 'https://wpt.live/' },
  { key: 'acid3', url: 'https://acid3.acidtests.org/' },
  { key: 'html5test', url: 'https://html5test.co/' },
  { key: 'caniuse', url: 'https://caniuse.com/' },
  { key: 'web-dev', url: 'https://web.dev/' },
  { key: 'mdn', url: 'https://developer.mozilla.org/en-US/' },
  // === CDP / BIDI AUTOMATION & DOM EDGE-CASES (9 probed; books-pwakit dead, 404 — excluded) ===
  { key: 'the-internet', url: 'https://the-internet.herokuapp.com/' },
  { key: 'playwright-todomvc', url: 'https://demo.playwright.dev/todomvc' },
  { key: 'pptr-dev', url: 'https://pptr.dev/' },
  { key: 'pptr-guides-page-interactions', url: 'https://pptr.dev/guides/page-interactions' },
  { key: 'pptr-api-page', url: 'https://pptr.dev/api/puppeteer.page' },
  { key: 'pptr-api-elementhandle', url: 'https://pptr.dev/api/puppeteer.elementhandle' },
  { key: 'pptr-api-keyboard', url: 'https://pptr.dev/api/puppeteer.keyboard' },
  { key: 'pptr-api-mouse', url: 'https://pptr.dev/api/puppeteer.mouse' },
  { key: 'uitestingplayground', url: 'https://uitestingplayground.com/' },
  // === GRAPHICS, CANVAS, WEBGL, & WASM (4 — Veyra has no WebGL/WASM yet; expected gaps, not regressions) ===
  { key: 'webglsamples', url: 'https://webglsamples.org/' },
  { key: 'threejs-examples', url: 'https://threejs.org/examples/' },
  { key: 'squoosh', url: 'https://squoosh.app/' },
  { key: 'excalidraw', url: 'https://excalidraw.com/' },
  // === NETWORK, TLS, & STATIC/TEXT HEAVY (7) ===
  { key: 'example', url: 'https://example.com/' },
  { key: 'httpbin', url: 'https://httpbin.org/' },
  { key: 'badssl', url: 'https://badssl.com/' },
  // Negative TLS test: this cert MUST be rejected; a correct rejection reads as PASS.
  { key: 'badssl-expired', url: 'https://expired.badssl.com/', expectTlsReject: true },
  { key: 'wikipedia', url: 'https://en.wikipedia.org/wiki/Internet' },
  { key: 'hackernews', url: 'https://news.ycombinator.com/' },
  { key: 'freek-dev', url: 'https://freek.dev/3244-this-blog-now-runs-on-laravel-rust' },
  // === REAL-WORLD HEAVY SITES (4) ===
  { key: 'github', url: 'https://github.com/' },
  { key: 'google', url: 'https://www.google.com/' },
  { key: 'reddit', url: 'https://www.reddit.com/' },
  { key: 'youtube', url: 'https://www.youtube.com/' },
];

const GOTO_TIMEOUT = 60_000;
const EVAL_TIMEOUT = 30_000;
const LOAD_TIMEOUT = 30_000;

// The checklist function runs INSIDE the page (Boa). Every probe is
// individually guarded: a missing global must yield "undefined"/"threw",
// never abort the whole checklist.
const CHECKLIST_FN = () => {
  const t = (name) => {
    try {
      return typeof eval(name);
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  };
  const out = {};
  for (const name of [
    'XMLHttpRequest',
    'WebSocket',
    'fetch',
    'FormData',
    'URLSearchParams',
    'Blob',
    'FileReader',
    'AbortController',
    'IntersectionObserver',
    'ResizeObserver',
    'MutationObserver',
    'matchMedia',
    'crypto',
    'localStorage',
    'sessionStorage',
    'indexedDB',
    'SVGElement',
    'ShadowRoot',
  ]) out[`typeof ${name}`] = t(name);
  out['typeof crypto.subtle'] = (() => {
    try {
      return typeof crypto !== 'undefined' && crypto ? typeof crypto.subtle : 'no-crypto';
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out['typeof window.scrollTo'] = t('window.scrollTo');
  out['typeof Element.prototype.scrollIntoView'] = (() => {
    try {
      return typeof Element.prototype.scrollIntoView;
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out['typeof navigator.serviceWorker'] = (() => {
    try {
      return typeof navigator.serviceWorker;
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out['typeof Element.prototype.attachShadow'] = (() => {
    try {
      return typeof Element.prototype.attachShadow;
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out["typeof div.animate"] = (() => {
    try {
      return typeof document.createElement('div').animate;
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out['canvas 2d'] = (() => {
    try {
      return document.createElement('canvas').getContext('2d') !== null
        ? 'context'
        : 'null';
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out['svg element'] = (() => {
    try {
      const el = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
      return el ? `created:${el.tagName || el.nodeName}` : 'null';
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out["CSS.supports('width','calc(1px + 1px)')"] = (() => {
    try {
      if (typeof CSS === 'undefined' || !CSS.supports) return 'no-CSS.supports';
      return String(CSS.supports('width', 'calc(1px + 1px)'));
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  out['iframe contentDocument'] = (() => {
    try {
      const f = document.createElement('iframe');
      return f.contentDocument !== null ? 'present' : 'null';
    } catch (e) {
      return `threw:${String(e && e.message ? e.message : e)}`;
    }
  })();
  return out;
};

// Puppeteer has no waitForLoadState: poll document.readyState until
// 'complete' (or the deadline). Returns { ok, ms }.
async function waitForLoad(page, timeoutMs) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    try {
      const state = await page.evaluate(() => document.readyState);
      if (state === 'complete') return { ok: true, ms: Date.now() - t0 };
    } catch {
      // evaluate failing mid-load is not the load result; keep polling.
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  return { ok: false, ms: Date.now() - t0, error: `readyState did not reach 'complete' in ${timeoutMs}ms` };
}

async function main() {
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
  console.error(`[puppeteer-modern-probe-bidi] server at ${wsUrl}`);

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });

    for (const site of SITES) {
      const result = { site: site.key, url: site.url, steps: {}, firstFailure: null };
      const recordFail = (step, error) => {
        const msg = String(error?.message ?? error);
        if (!result.firstFailure) result.firstFailure = { step, error: msg };
        result.steps[step] = { ok: false, error: msg };
      };
      console.error(`[puppeteer-modern-probe-bidi] --- ${site.key}: ${site.url}`);
      const page = await browser.newPage();
      page.setDefaultTimeout(EVAL_TIMEOUT);
      const pageErrors = [];
      const consoleErrors = [];
      let reqCount = 0;
      let resCount = 0;
      let failedCount = 0;
      page.on('pageerror', (e) => {
        if (pageErrors.length < 3) pageErrors.push(String(e?.message ?? e));
      });
      page.on('console', (m) => {
        if (m.type() === 'error' && consoleErrors.length < 3) consoleErrors.push(m.text());
      });
      page.on('request', () => reqCount++);
      page.on('response', () => resCount++);
      page.on('requestfailed', () => failedCount++);
      try {
        // 1. goto, domcontentloaded, 60s.
        let t0 = Date.now();
        try {
          await page.goto(site.url, { waitUntil: 'domcontentloaded', timeout: GOTO_TIMEOUT });
          result.steps.goto = { ok: true, ms: Date.now() - t0, waitUntil: 'domcontentloaded' };
        } catch (e) {
          recordFail('goto', e);
        }

        // Negative TLS test (expectTlsReject): a goto failure whose error
        // is a TLS/certificate error is the CORRECT outcome and reads as
        // a pass; any other failure stays recorded as a real finding.
        if (site.expectTlsReject && !result.steps.goto?.ok) {
          const msg = result.firstFailure?.error ?? '';
          if (/cert|tls|ssl|handshake/i.test(msg)) {
            result.steps.goto = { ok: true, ms: Date.now() - t0, expected: 'tls-reject', error: msg };
            result.firstFailure = null;
            result.expectedTlsReject = true;
          }
        }

        if (result.steps.goto?.ok && !result.expectedTlsReject) {
          // 1b. final URL (redirects).
          result.finalUrl = page.url();
          // 2. load poll via readyState (30s; a hang is a load-state gap).
          t0 = Date.now();
          const load = await waitForLoad(page, LOAD_TIMEOUT);
          if (load.ok) {
            result.steps.load = { ok: true, ms: load.ms };
          } else {
            recordFail('load', new Error(load.error));
          }

          // 3. title.
          t0 = Date.now();
          try {
            const title = await page.title();
            result.steps.title = { ok: true, ms: Date.now() - t0, title };
          } catch (e) {
            recordFail('title', e);
          }

          // 4. body text + framework mount root (read from DOM at runtime).
          t0 = Date.now();
          try {
            const body = await page.evaluate(() => {
              const b = document.body;
              const roots = {};
              for (const id of ['__next', 'root', 'app', 'svelte', 'main']) {
                const el = document.getElementById(id);
                if (el) roots[id] = el.children.length;
              }
              return {
                bodyExists: !!b,
                innerTextLength: b && typeof b.innerText === 'string' ? b.innerText.length : null,
                innerTextFirst200:
                  b && typeof b.innerText === 'string' ? b.innerText.slice(0, 200) : null,
                bodyChildren: b ? b.children.length : null,
                roots,
              };
            });
            result.steps.body = { ok: true, ms: Date.now() - t0, ...body };
          } catch (e) {
            recordFail('body', e);
          }

          // 5. screenshot (viewport only; no fullPage — needs scrolling).
          t0 = Date.now();
          try {
            const shot = await page.screenshot();
            result.steps.screenshot = { ok: true, ms: Date.now() - t0, bytes: shot.length };
          } catch (e) {
            recordFail('screenshot', e);
          }

          // 6. TodoMVC only: follow ONE framework example link found at
          // runtime (prefer React). Never hardcode the example URL.
          if (site.key === 'todomvc') {
            try {
              const link = await page.evaluate(() => {
                const as = Array.from(document.querySelectorAll('a'));
                // NOTE: `a.href` (the IDL property) is undefined in Veyra
                // (M71 finding) — resolve from the attribute instead.
                const hit = as.find((a) => /react/i.test(a.textContent || '') || /react/i.test(a.getAttribute('href') || ''));
                return hit && hit.getAttribute('href')
                  ? { href: new URL(hit.getAttribute('href'), location.href).href, text: (hit.textContent || '').trim().slice(0, 80) }
                  : null;
              });
              if (!link) {
                result.steps.todomvcExample = { ok: false, error: 'no React example link found in DOM' };
                if (!result.firstFailure) {
                  result.firstFailure = { step: 'todomvcExample', error: 'no React example link found in DOM' };
                }
              } else {
                const t1 = Date.now();
                try {
                  await page.goto(link.href, { waitUntil: 'domcontentloaded', timeout: GOTO_TIMEOUT });
                  const exTitle = await page.title();
                  const exBody = await page.evaluate(() => {
                    const b = document.body;
                    return {
                      innerTextLength: b && typeof b.innerText === 'string' ? b.innerText.length : null,
                      innerTextFirst200:
                        b && typeof b.innerText === 'string' ? b.innerText.slice(0, 200) : null,
                    };
                  });
                  result.steps.todomvcExample = {
                    ok: true,
                    ms: Date.now() - t1,
                    link,
                    title: exTitle,
                    ...exBody,
                  };
                } catch (e) {
                  recordFail('todomvcExample', e);
                }
              }
            } catch (e) {
              recordFail('todomvcExample', e);
            }
          }
        } else {
          for (const s of ['load', 'title', 'body', 'screenshot']) {
            result.steps[s] = result.expectedTlsReject
              ? { ok: true, skipped: true, note: 'expected tls-reject: page never loads by design' }
              : { ok: false, skipped: true, error: 'skipped: goto failed' };
          }
          if (site.key === 'todomvc') {
            result.steps.todomvcExample = { ok: false, skipped: true, error: 'skipped: goto failed' };
          }
        }
      } finally {
        result.pageErrors = pageErrors;
        result.consoleErrors = consoleErrors;
        result.network = { requests: reqCount, responses: resCount, failed: failedCount };
        await page.close().catch(() => {});
      }
      console.error(`[puppeteer-modern-probe-bidi] ${site.key} firstFailure: ${JSON.stringify(result.firstFailure)}`);
      console.log(JSON.stringify(result));
    }

    // API-existence checklist (once per driver). NOTE: evaluating on a
    // never-navigated blank tab HANGS (known follow-up, not an M71 fix) —
    // navigate to example.com first, then evaluate.
    const cpage = await browser.newPage();
    cpage.setDefaultTimeout(EVAL_TIMEOUT);
    try {
      await cpage.goto('https://example.com/', { waitUntil: 'domcontentloaded', timeout: GOTO_TIMEOUT });
      const checklist = await cpage.evaluate(CHECKLIST_FN);
      console.log(JSON.stringify({ kind: 'api-checklist', driver: 'puppeteer-bidi', checklist }));
    } catch (e) {
      console.log(
        JSON.stringify({
          kind: 'api-checklist',
          driver: 'puppeteer-bidi',
          error: String(e?.message ?? e),
        }),
      );
    } finally {
      await cpage.close().catch(() => {});
    }

    console.error('[puppeteer-modern-probe-bidi] DONE');
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {
        // Already gone.
      }
    }
    server.kill();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
