// Gate 1 (M38): Playwright over CDP — keyboard fill/type/press.
// connectOverCDP -> newPage -> goto(local fixture) ->
// locator.fill() + locator.type() + locator.press() +
// disabled/readonly must throw + a bare button's boundingBox.
//
// The point: the whole keyboard path runs through Veyra —
// `checkElementStates(["visible","enabled","editable",
// "non-inert"])` (which needs `isContentEditable` to be falsy
// for inputs — it is undefined in Veyra, so the contenteditable
// branch is skipped), `focusNode` (which needs the M38
// `Node.getRootNode()` + `document.hasFocus()` +
// `input.select()` / `input.setSelectionRange(0, 0)` +
// `focus()`), then `Input.insertText` for fill and
// `Input.dispatchKeyEvent` for type/press.
//
// Caret note (plan §5 step 4): after fill(#name) the caret is
// at the end, but steps 2-3 fill #bio/#age, which focus those
// elements and unfocus #name — so at step 4 `focusNode` sees
// `wasFocused === false` and resets the caret to (0, 0).
// `type('!')` therefore inserts at the FRONT: "!Elfan", NOT
// "Elfan!". That is driver behaviour, not an append
// assumption. Step 5 then relies on the same fact: after the
// '!' insert the caret is 1, ArrowRight x2 moves it to 3,
// Backspace deletes index 2 ('l') -> "!Efan".
//
// `change` note: the driver never dispatches `change` in the
// fill path (the only `change` dispatch in injected `fill` is
// the set-value-type branch for color/date/etc.). Chrome fires
// `change` on BLUR when the value moved since focus — so
// #name's `change` arrives when step 2 focuses #bio. The gate
// therefore asserts `change === 1` AFTER step 2, not during
// step 1 (see KEYBOARD_EVALUATION.md §3).
//
// Usage: node playwright-keyboard.mjs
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

// #btn is the first child of body (margin:0), 200x100 — a BARE
// button: no author `display` rule, so its box comes from the
// M38 UA-sheet fix (`button { display: inline-block; }`).
// Before the fix it laid out as `display: inline` and ignored
// its size. #dis is disabled, #ro is readonly.
//
// The inputs carry EXPLICIT sizes in the fixture stylesheet:
// Veyra has no intrinsic form-control size yet (an unstyled
// `<input>` / `<textarea>` lays out 0 high, so the driver's
// `computeBox` — `rect.width > 0 && rect.height > 0` — calls
// it "not visible"). That intrinsic-size gap is a separate
// engine limitation (see KEYBOARD_EVALUATION.md §8), not the
// keyboard path this gate proves; real pages style their
// inputs, and the M37 click gate did the same for #btn.
const fixtureHtml =
  '<!doctype html><title>Veyra Keyboard Fixture</title>' +
  '<body style="margin:0">' +
  '<style>input, textarea { display: inline-block; width: 200px; height: 30px; }</style>' +
  '<button id="btn" style="width:200px;height:100px">Go</button>' +
  '<input id="name" value="">' +
  '<textarea id="bio"></textarea>' +
  '<input id="age" type="number" value="">' +
  '<input id="dis" disabled value="no">' +
  '<input id="ro" readonly value="ro">' +
  '<script>' +
  'window.__input = 0; window.__change = 0; window.__keys = [];' +
  "const name = document.getElementById('name');" +
  "name.addEventListener('input', () => window.__input += 1);" +
  "name.addEventListener('change', () => window.__change += 1);" +
  "name.addEventListener('keydown', (e) => window.__keys.push('down:' + e.key));" +
  "name.addEventListener('keyup', (e) => window.__keys.push('up:' + e.key));" +
  '</script>' +
  '</body>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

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

const value = async (page, id) =>
  page.evaluate((sel) => document.querySelector(sel).value, `#${id}`);

const counter = async (page, name) =>
  page.evaluate((n) => window[n], name);

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });

  // 1. fill #name: value + one `input` event.
  await page.locator('#name').fill('Elfan', { timeout: 10_000 });
  if ((await value(page, 'name')) !== 'Elfan') {
    fail('fill.name', `expected value=Elfan, got ${await value(page, 'name')}`);
  }
  if ((await counter(page, '__input')) !== 1) {
    fail('fill.name', `expected input=1, got ${await counter(page, '__input')}`);
  }
  console.error('[playwright-keyboard] fill #name OK: value=Elfan input=1');

  // 2. fill #bio (textarea): value + #name blurs, so its
  // `change` fires now (see the `change` note above).
  await page.locator('#bio').fill('hello', { timeout: 10_000 });
  if ((await value(page, 'bio')) !== 'hello') {
    fail('fill.bio', `expected value=hello, got ${await value(page, 'bio')}`);
  }
  if ((await counter(page, '__change')) !== 1) {
    fail('fill.bio', `expected #name change=1 after blur, got ${await counter(page, '__change')}`);
  }
  console.error('[playwright-keyboard] fill #bio OK: value=hello #name change=1');

  // 3. fill #age (type=number): value '25'.
  await page.locator('#age').fill('25', { timeout: 10_000 });
  if ((await value(page, 'age')) !== '25') {
    fail('fill.age', `expected value=25, got ${await value(page, 'age')}`);
  }
  // #name still has exactly one input and one change event.
  if ((await counter(page, '__input')) !== 1 || (await counter(page, '__change')) !== 1) {
    fail('fill.age', `expected #name input=1 change=1, got input=${await counter(page, '__input')} change=${await counter(page, '__change')}`);
  }
  console.error('[playwright-keyboard] fill #age OK: value=25');

  // 4. type '!' into #name: the caret is at 0 (driver resets
  // it — see the caret note above), so '!' lands at the FRONT.
  await page.locator('#name').type('!', { timeout: 10_000 });
  if ((await value(page, 'name')) !== '!Elfan') {
    fail('type.bang', `expected value=!Elfan (caret at 0), got ${await value(page, 'name')}`);
  }
  console.error("[playwright-keyboard] type '!' OK: value=!Elfan");

  // 5. ArrowRight x2 (caret 1 -> 3), then Backspace deletes
  // index 2 ('l') -> '!Efan'.
  await page.locator('#name').press('ArrowRight', { timeout: 10_000 });
  await page.locator('#name').press('ArrowRight', { timeout: 10_000 });
  await page.locator('#name').press('Backspace', { timeout: 10_000 });
  if ((await value(page, 'name')) !== '!Efan') {
    fail('press.backspace', `expected value=!Efan, got ${await value(page, 'name')}`);
  }
  console.error('[playwright-keyboard] ArrowRight x2 + Backspace OK: value=!Efan');

  // 6. press Enter: keydown/keyup are recorded, the value does
  // not change (no submit in Veyra — plan §8).
  await page.locator('#name').press('Enter', { timeout: 10_000 });
  const keys = await page.evaluate(() => window.__keys.join(','));
  if (!keys.includes('down:Enter') || !keys.includes('up:Enter')) {
    fail('press.enter', `expected down:Enter and up:Enter in keys, got ${keys}`);
  }
  if ((await value(page, 'name')) !== '!Efan') {
    fail('press.enter', `expected value still !Efan, got ${await value(page, 'name')}`);
  }
  console.error('[playwright-keyboard] press Enter OK: keys include down:Enter, up:Enter');

  // 7. A disabled input must throw "not enabled".
  let threw = null;
  try {
    await page.locator('#dis').fill('x', { timeout: 2000 });
  } catch (e) {
    threw = e;
  }
  if (!threw || !String(threw.message).includes('not enabled')) {
    fail('disabled.fill', `expected a "not enabled" throw, got ${threw ? String(threw.message) : 'no throw'}`);
  }
  console.error('[playwright-keyboard] disabled.fill throws "not enabled" OK');

  // 8. A readonly input must throw "not editable".
  threw = null;
  try {
    await page.locator('#ro').fill('x', { timeout: 2000 });
  } catch (e) {
    threw = e;
  }
  if (!threw || !String(threw.message).includes('not editable')) {
    fail('readonly.fill', `expected a "not editable" throw, got ${threw ? String(threw.message) : 'no throw'}`);
  }
  console.error('[playwright-keyboard] readonly.fill throws "not editable" OK');

  // 9. A bare button's boundingBox is 200x100 at (0,17.2) — the
  // proof the UA-sheet fix works through the driver. y=17.2
  // (M184): baseline alignment — the 30px inputs' baseline is
  // their bottom edge (ascent 30), the button's is its text
  // baseline (12.8), so the button top sits at 30-12.8.
  const box = await page.locator('#btn').boundingBox({ timeout: 10_000 });
  if (!box || box.x !== 0 || Math.abs(box.y - 17.2) > 0.01 || box.width !== 200 || box.height !== 100) {
    fail('button.box', `expected box {x:0,y:17.2,width:200,height:100}, got ${JSON.stringify(box)}`);
  }
  console.error('[playwright-keyboard] bare button boundingBox OK: 200x100 at (0,17.2)');

  const finalValue = await value(page, 'name');
  await browser.close();
  console.log(JSON.stringify({ ok: true, value: finalValue }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
