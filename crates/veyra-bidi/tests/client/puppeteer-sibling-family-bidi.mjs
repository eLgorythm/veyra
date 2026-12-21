// M171 gate — sibling family (chain item 15):
// `lastElementChild` / `childElementCount` /
// `previousElementSibling` / `nextElementSibling`.
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet via BOTH drivers
// and passes only when both agree. Local HTTP fixture
// in-script (M146/M165 pattern): `/page` serves the test DOM.
// Mutating checks reset their subtree via `innerHTML` first,
// so the BiDi run and the CDP run see the identical starting
// DOM on the same tab.
//
// Checks (18): (1) lastElementChild mixed content → last
// element; (2) lastElementChild all-text children → null;
// (3) lastElementChild no children → null; (4)
// document.lastElementChild === documentElement; (5)
// lastElementChild identity === children[len-1]; (6)
// childElementCount counts elements only; (7)
// childElementCount 0 for text-only / empty +
// document.childElementCount === 1; (8)
// previousElementSibling skips text + comment; (9)
// nextElementSibling skips text + comment; (10) first
// element previousElementSibling → null + lone element both
// null; (11) last element nextElementSibling → null; (12) a
// text node between two elements reads both siblings
// (CharacterData has the pair, DOM §4.2.7); (13) a comment
// node likewise; (14) liveness A: appendChild moves
// lastElementChild + count; (15) liveness B: removeChild
// falls through, then null + 0; (16) liveness C:
// insertBefore changes sibling pointers; (17) placement pin:
// all four getters are own accessors of Node.prototype
// (get fn, no setter, enumerable + configurable), NOT own on
// Element.prototype, and the D1 values:
// document.previousElementSibling === null,
// doctype.previousElementSibling === null,
// doctype.nextElementSibling === documentElement; (18)
// get-only: assigning any of the four does not stick.
//
// Negctl vs the M170 binary: 0/18 expected (every check
// touches one of the four accessors, none of which exists
// there — `undefined === null` is false and property reads
// on `undefined` throw inside the total snippets).
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-sibling-family-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const pageHtml =
  '<!DOCTYPE html><html><head><title>Sibling Family Page</title></head><body>' +
  '<div id="mixed">text<span id="m1"></span><!--c--><span id="m2"></span>tail</div>' +
  '<p id="textonly">only text</p>' +
  '<div id="empty"></div>' +
  '<div id="row"><span id="r1"></span>sep<span id="r2"></span><!--x--><span id="r3"></span></div>' +
  '<div id="single"><span id="only"></span></div>' +
  '<div id="live"><span id="l1"></span><span id="l2"></span></div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    res.end(pageHtml);
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

// Each check is a snippet string evaluated in the page; it
// returns { ok, detail } and never throws (total by
// construction). NOTE: `\\n` inside a snippet is a newline
// escape IN THE SNIPPET — write it doubled in this file.
const CHECKS = [
  {
    name: '1 lastElementChild mixed content is last element',
    src: `(async () => {
      try {
        const el = document.getElementById('mixed');
        const f = el.lastElementChild;
        const ok = f !== null && f !== undefined && f.id === 'm2' && f.tagName === 'SPAN';
        return { ok, detail: ok ? '' : 'lastElementChild=' + (f && f.id) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '2 lastElementChild all-text children is null',
    src: `(async () => {
      try {
        const ok = document.getElementById('textonly').lastElementChild === null;
        return { ok, detail: ok ? '' : 'not null' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '3 lastElementChild no children is null',
    src: `(async () => {
      try {
        const ok = document.getElementById('empty').lastElementChild === null;
        return { ok, detail: ok ? '' : 'not null' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '4 document.lastElementChild is documentElement',
    src: `(async () => {
      try {
        const ok = document.lastElementChild === document.documentElement
          && document.lastElementChild.tagName === 'HTML';
        return { ok, detail: ok ? '' : 'tag=' + (document.lastElementChild && document.lastElementChild.tagName) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '5 lastElementChild identity with children[len-1]',
    src: `(async () => {
      try {
        const el = document.getElementById('mixed');
        const ok = el.lastElementChild === el.children[el.children.length - 1];
        return { ok, detail: ok ? '' : 'not identical' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '6 childElementCount counts elements only',
    src: `(async () => {
      try {
        const a = document.getElementById('mixed').childElementCount;
        const b = document.getElementById('row').childElementCount;
        const ok = a === 2 && b === 3;
        return { ok, detail: ok ? '' : 'mixed=' + a + ' row=' + b };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '7 childElementCount 0 text-only/empty, document is 1',
    src: `(async () => {
      try {
        const t = document.getElementById('textonly').childElementCount;
        const e = document.getElementById('empty').childElementCount;
        const d = document.childElementCount;
        const ty = typeof document.getElementById('mixed').childElementCount;
        const ok = t === 0 && e === 0 && d === 1 && ty === 'number';
        return { ok, detail: ok ? '' : 'textonly=' + t + ' empty=' + e + ' doc=' + d + ' typeof=' + ty };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '8 previousElementSibling skips text and comment',
    src: `(async () => {
      try {
        const r2 = document.getElementById('r2');
        const r3 = document.getElementById('r3');
        const ok = r2.previousElementSibling.id === 'r1'
          && r3.previousElementSibling.id === 'r2';
        return { ok, detail: ok ? '' : 'r2.prev=' + (r2.previousElementSibling && r2.previousElementSibling.id) + ' r3.prev=' + (r3.previousElementSibling && r3.previousElementSibling.id) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '9 nextElementSibling skips text and comment',
    src: `(async () => {
      try {
        const r1 = document.getElementById('r1');
        const r2 = document.getElementById('r2');
        const ok = r1.nextElementSibling.id === 'r2'
          && r2.nextElementSibling.id === 'r3';
        return { ok, detail: ok ? '' : 'r1.next=' + (r1.nextElementSibling && r1.nextElementSibling.id) + ' r2.next=' + (r2.nextElementSibling && r2.nextElementSibling.id) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '10 first element prev is null, lone element both null',
    src: `(async () => {
      try {
        const r1 = document.getElementById('r1');
        const only = document.getElementById('only');
        const ok = r1.previousElementSibling === null
          && only.previousElementSibling === null
          && only.nextElementSibling === null;
        return { ok, detail: ok ? '' : 'r1.prev=' + r1.previousElementSibling + ' only.prev=' + only.previousElementSibling + ' only.next=' + only.nextElementSibling };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '11 last element next is null',
    src: `(async () => {
      try {
        const ok = document.getElementById('r3').nextElementSibling === null;
        return { ok, detail: ok ? '' : 'not null' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '12 text node between elements reads both siblings',
    src: `(async () => {
      try {
        const row = document.getElementById('row');
        const text = row.childNodes[1];
        const ok = text.nodeType === 3
          && text.previousElementSibling.id === 'r1'
          && text.nextElementSibling.id === 'r2';
        return { ok, detail: ok ? '' : 'nodeType=' + text.nodeType + ' prev=' + (text.previousElementSibling && text.previousElementSibling.id) + ' next=' + (text.nextElementSibling && text.nextElementSibling.id) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '13 comment node between elements reads both siblings',
    src: `(async () => {
      try {
        const row = document.getElementById('row');
        const comment = row.childNodes[3];
        const ok = comment.nodeType === 8
          && comment.previousElementSibling.id === 'r2'
          && comment.nextElementSibling.id === 'r3';
        return { ok, detail: ok ? '' : 'nodeType=' + comment.nodeType + ' prev=' + (comment.previousElementSibling && comment.previousElementSibling.id) + ' next=' + (comment.nextElementSibling && comment.nextElementSibling.id) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '14 liveness A: appendChild moves lastElementChild and count',
    src: `(async () => {
      try {
        const live = document.getElementById('live');
        live.innerHTML = '<span id="l1"></span><span id="l2"></span>';
        const n = document.createElement('em');
        n.id = 'new';
        live.appendChild(n);
        const ok = live.lastElementChild === n && live.childElementCount === 3
          && n.previousElementSibling.id === 'l2';
        return { ok, detail: ok ? '' : 'last=' + (live.lastElementChild && live.lastElementChild.id) + ' count=' + live.childElementCount };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '15 liveness B: removeChild falls through, then null and 0',
    src: `(async () => {
      try {
        const live = document.getElementById('live');
        live.innerHTML = '<span id="l1"></span><span id="l2"></span>';
        live.removeChild(live.firstElementChild);
        const midLast = live.lastElementChild.id;
        const midCount = live.childElementCount;
        live.removeChild(live.firstElementChild);
        const ok = midLast === 'l2' && midCount === 1
          && live.lastElementChild === null && live.childElementCount === 0;
        return { ok, detail: ok ? '' : 'midLast=' + midLast + ' midCount=' + midCount + ' last=' + live.lastElementChild + ' count=' + live.childElementCount };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '16 liveness C: insertBefore changes sibling pointers',
    src: `(async () => {
      try {
        const live = document.getElementById('live');
        live.innerHTML = '<span id="l1"></span><span id="l2"></span>';
        const m = document.createElement('strong');
        m.id = 'pre';
        live.insertBefore(m, live.firstChild);
        const l1 = document.getElementById('l1');
        const ok = m.nextElementSibling === l1
          && l1.previousElementSibling === m
          && live.lastElementChild.id === 'l2'
          && live.childElementCount === 3;
        return { ok, detail: ok ? '' : 'm.next=' + (m.nextElementSibling && m.nextElementSibling.id) + ' l1.prev=' + (l1.previousElementSibling && l1.previousElementSibling.id) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '17 placement pin: Node.prototype own accessors, D1 values',
    src: `(async () => {
      try {
        const names = ['lastElementChild', 'childElementCount', 'previousElementSibling', 'nextElementSibling'];
        let descOk = true;
        let descDetail = '';
        for (const n of names) {
          const d = Object.getOwnPropertyDescriptor(Node.prototype, n);
          const onElement = Object.getOwnPropertyDescriptor(Element.prototype, n);
          if (!d || typeof d.get !== 'function' || d.set !== undefined || d.enumerable !== true || d.configurable !== true || onElement !== undefined) {
            descOk = false;
            descDetail = n + ': node=' + JSON.stringify(d && { get: typeof d.get, set: d.set, enumerable: d.enumerable, configurable: d.configurable }) + ' elementOwn=' + (onElement !== undefined);
            break;
          }
        }
        const d1 = document.previousElementSibling === null
          && document.nextElementSibling === null
          && document.doctype.previousElementSibling === null
          && document.doctype.nextElementSibling === document.documentElement;
        const ok = descOk && d1;
        return { ok, detail: ok ? '' : 'descOk=' + descOk + ' ' + descDetail + ' d1=' + d1 };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '18 get-only: assigning the four does not stick',
    src: `(async () => {
      try {
        const el = document.getElementById('mixed');
        const before = el.lastElementChild.id;
        el.lastElementChild = null;
        el.childElementCount = 99;
        el.previousElementSibling = null;
        el.nextElementSibling = null;
        const ok = el.lastElementChild !== null && el.lastElementChild.id === before
          && el.childElementCount === 2
          && el.previousElementSibling === null;
        return { ok, detail: ok ? '' : 'last=' + (el.lastElementChild && el.lastElementChild.id) + ' count=' + el.childElementCount };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
];

const results = [];
const check = (name, bidi, cdp) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail });
  console.error(`[sibling-family] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M170 gate.)
async function startBoth() {
  const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  const urls = await new Promise((resolve, reject) => {
    const found = {};
    const timer = setTimeout(
      () => reject(new Error(`server did not print both ws URLs in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      for (const line of chunk.toString().split('\n')) {
        const m = line.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
        if (!m) continue;
        const url = m[1];
        if (url.includes('/devtools/browser/')) found.cdp = url;
        else if (/\/session\//.test(url)) found.bidi = url;
        if (found.cdp && found.bidi) { clearTimeout(timer); resolve(found); }
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });
  const cdpPort = Number(new URL(urls.cdp).port);
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort };
}

let code = 0;
let server = null;
let bidiBrowser = null;
let cdpBrowser = null;
try {
  const both = await startBoth();
  server = both.server;

  // Puppeteer over BiDi owns the main tab; Playwright over
  // CDP attaches to that same tab.
  bidiBrowser = await puppeteer.connect({ browserWSEndpoint: both.bidiWs, protocol: 'webDriverBiDi' });
  const page = await bidiBrowser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(`${origin}/page`, { timeout: 15_000 });

  cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${both.cdpPort}`, { timeout: 10_000 });
  const cdpCtx = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const cdpPage = cdpCtx.pages().find((p) => p.url().includes('/page'));
  if (!cdpPage) throw new Error(`Playwright CDP did not list the BiDi tab; pages: ${JSON.stringify(cdpCtx.pages().map((p) => p.url()))}`);
  cdpPage.setDefaultTimeout(30_000);

  // One evaluate per driver; a snippet that throws at the
  // driver level (not inside the snippet) is a failure with
  // the driver error as the detail.
  const runOne = async (pg, c) => {
    try {
      const r = await pg.evaluate(c.src);
      if (!r || typeof r !== 'object' || !('ok' in r)) {
        return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
      }
      return r;
    } catch (e) {
      return { ok: false, detail: `driver threw: ${e.message}` };
    }
  };

  for (const c of CHECKS) {
    const bidi = await runOne(page, c);
    const cdp = await runOne(cdpPage, c);
    check(c.name, bidi, cdp);
  }
} catch (error) {
  console.error(`[sibling-family] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  const raceClose = (p) => Promise.race([p.catch(() => {}), sleep(5000)]);
  if (cdpBrowser) await raceClose(cdpBrowser.close());
  if (bidiBrowser) await raceClose(bidiBrowser.disconnect());
  if (server && server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
