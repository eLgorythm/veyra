// Gate (M182, CDP): frameset Tier 1. Twin of
// puppeteer-frameset-bidi.mjs (same fixture, same checks).
// Continue-on-failure recorder. Nondiscriminating: nd1
// title + nd2 querySelector typeof.
//
// Usage: node playwright-frameset.mjs
// Exit 0 = all assertions passed; exit 1 = failure.

import { chromium } from 'playwright-core';
import http from 'node:http';
import { spawn } from 'node:child_process';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const child = (name, msg) =>
  '<!doctype html><html><head><title>Frame ' + name + '</title></head><body>' +
  '<p id="msg">' + msg + '</p>' +
  '<script>window.__ran = "' + name + '";</script></body></html>';

function makeFixture(crossBase) {
  return http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    res.writeHead(200, { 'content-type': 'text/html' });
    if (url.pathname === '/a.html') return res.end(child('A', 'alpha'));
    if (url.pathname === '/b.html') return res.end(child('B', 'beta'));
    if (url.pathname === '/c.html') return res.end(child('C', 'gamma'));
    if (url.pathname === '/xo.html') {
      return res.end(
        '<!doctype html><html><head><title>XO Main</title></head>' +
        '<frameset cols="50%,50%">' +
        '<frame id="same" name="same" src="/a.html">' +
        `<frame id="xo" name="xo" src="${crossBase}/c.html">` +
        '</frameset></html>',
      );
    }
    res.end(
      '<!doctype html><html><head><title>Frameset Main</title></head>' +
      '<frameset cols="200,*">' +
      '<frame id="left" name="left" src="/a.html">' +
      '<frameset id="inner" rows="50%,50%">' +
      '<frame id="top" name="top" src="/b.html">' +
      '<frame id="bottom" name="bottom" src="/c.html">' +
      '</frameset>' +
      '<noframes id="nf">no frames here</noframes>' +
      '</frameset></html>',
    );
  });
}
const cross = makeFixture('');
await new Promise((r) => cross.listen(0, '127.0.0.1', r));
const crossBase = `http://127.0.0.1:${cross.address().port}`;
const fixture = makeFixture(crossBase);
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${fixture.address().port}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`no port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const poll = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    else setTimeout(poll, 50);
  };
  poll();
});

let passed = 0;
const failures = [];
const check = async (step, fn, expected) => {
  try {
    const got = await fn();
    if (got !== expected) {
      failures.push(step);
      console.error(`FAIL ${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      return;
    }
    passed += 1;
    console.error(`${step} OK`);
  } catch (e) {
    failures.push(step);
    console.error(`FAIL ${step}: ${e.message}`);
  }
};
const waitFor = async (page, fn) => {
  for (let i = 0; i < 50; i += 1) {
    try { if (await page.evaluate(fn)) return true; } catch { /* retry */ }
    await sleep(100);
  }
  return false;
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {

    await page.goto(`${base}/`, { timeout: 30_000 });
    await check('nd1 main title', async () => page.title(), 'Frameset Main');
    await check('nd2 querySelector typeof',
      () => page.evaluate(() => typeof document.querySelector), 'function');

    await check('1 document.body is the frameset',
      () => page.evaluate(() => [
        document.body.tagName,
        document.querySelectorAll('body').length,
        document.body instanceof HTMLFrameSetElement,
        document.body.cols,
        document.body.rows,
      ].join('|')), 'FRAMESET|0|true|200,*|');

    await check('2 frame src loads, contentDocument + script',
      () => page.evaluate(() => {
        const f = document.getElementById('left');
        const doc = f.contentDocument;
        if (!doc) return 'no-doc';
        return [
          doc.title,
          doc.getElementById('msg').textContent,
          f.contentWindow.__ran,
          f instanceof HTMLFrameElement,
          f.name,
          f.src.endsWith('/a.html'),
        ].join('|');
      }), 'Frame A|alpha|A|true|left|true');

    await check('3 window frames/length/index/name',
      () => page.evaluate(() => {
        const f = document.getElementById('left');
        return [
          window.length,
          window.frames === window,
          window[0] === f.contentWindow,
          f.contentWindow === f.contentWindow,
          f.contentWindow.name,
          f.contentWindow.parent === window,
        ].join('|');
      }), '3|true|true|true|left|true');

    await check('4 nested frameset structure + rows',
      () => page.evaluate(() => {
        const inner = document.getElementById('inner');
        return [
          document.querySelectorAll('frameset').length,
          document.querySelectorAll('frame').length,
          inner.rows,
          inner.parentNode === document.body,
          document.getElementById('bottom').contentDocument.title,
        ].join('|');
      }), '2|3|50%,50%|true|Frame C');

    await check('5 cols/rows layout cells',
      () => page.evaluate(() => {
        const left = document.getElementById('left').getBoundingClientRect();
        const top = document.getElementById('top').getBoundingClientRect();
        const bottom = document.getElementById('bottom').getBoundingClientRect();
        return [
          Math.round(left.x), Math.round(left.width),
          Math.round(left.height) === window.innerHeight,
          Math.round(top.x), Math.round(top.width) === window.innerWidth - 200,
          Math.round(top.height * 2) === window.innerHeight,
          Math.round(bottom.y) === Math.round(top.height),
        ].join('|');
      }), '0|200|true|200|true|true|true');

    await check('6 noframes hidden',
      () => page.evaluate(() =>
        getComputedStyle(document.getElementById('nf')).display),
      'none');

    await check('7 cols setter relayouts',
      async () => {
        await page.evaluate(() => { document.body.cols = '300,*'; });
        await sleep(150);
        return page.evaluate(() => [
          document.body.cols,
          Math.round(document.getElementById('left')
            .getBoundingClientRect().width),
          Math.round(document.getElementById('top')
            .getBoundingClientRect().x),
        ].join('|'));
      }, '300,*|300|300');
    await page.evaluate(() => {
      if (document.body) document.body.cols = '200,*';
    }).catch(() => {});

    await check('8 frame evaluate via page.frames()',
      async () => {
        const fr = page.frames().find((f) => f.url().includes('/b.html'));
        if (!fr) return 'no-frame';
        return fr.evaluate(() => document.title + ':' + window.__ran);
      }, 'Frame B:B');

    await check('9 frame tree sees 3 frames', async () => {
        const cdp = await page.context().newCDPSession(page);
        const tree = await cdp.send('Page.getFrameTree');
        return (tree.frameTree.childFrames || []).length;
      }, 3);

    await page.evaluate(() => {
      const f = document.getElementById('left');
      if (f) f.src = '/b.html';
    }).catch(() => {});
    await waitFor(page, () => {
      const doc = document.getElementById('left').contentDocument;
      return !!doc && doc.title === 'Frame B';
    });
    await check('10 src setter navigates frame',
      () => page.evaluate(() => {
        const f = document.getElementById('left');
        return [
          f.contentDocument.title,
          f.contentDocument.getElementById('msg').textContent,
          f.src.endsWith('/b.html'),
        ].join('|');
      }), 'Frame B|beta|true');

    await page.goto(`${base}/xo.html`, { timeout: 30_000 });
    await check('11 cross-origin frame blocked, contentWindow present',
      () => page.evaluate(() => {
        const xo = document.getElementById('xo');
        const same = document.getElementById('same');
        return [
          String(xo.contentDocument),
          String(!!xo.contentWindow),
          same.contentDocument.title,
          window.length,
        ].join('|');
      }), 'null|true|Frame A|2');

    await page.evaluate(() => {
      const f = document.getElementById('xo');
      if (f) f.remove();
    }).catch(() => {});
    await waitFor(page, () => window.length === 1);
    await check('12 removal discards frame context',
      () => page.evaluate(() => window.length), 1);

    console.log(JSON.stringify({ ok: failures.length === 0, passed, failures }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
  cross.close();
}
process.exit(code);
