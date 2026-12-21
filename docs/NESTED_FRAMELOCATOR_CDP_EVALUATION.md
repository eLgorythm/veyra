# Nested frameLocator click via CDP — Evaluation (M190)

## 1. Scope

Fix asimetri driver dari build 12 tes re-run 8 (T8-02): nested
`frameLocator().frameLocator().locator().click()` via Playwright CDP
timeout/tidak mendarat, BiDi mendarat. Plan: `docs/M190_PLAN.md`.

## 2. Audit (parent, 2026-12-12)

BoundingBox nested benar (24,24), mouse.click + force click mendarat;
click normal gagal `error:notconnected` di `_checkFrameIsHitTarget`.
Root cause: `DOM.resolveNode` membuang `executionContextId`, node
owner frame nested dibungkus di runtime top, objectId balikan tidak
pernah frame-tagged. Detail di plan §2.

## 3. Implementation (builder)

1. **Engine `dom_resolve_node`** (`crates/veyra-engine-api/src/dom.rs`):
   node dibungkus di runtime pemiliknya — `frame_of_node(node)` menang
   atas `frame_id` pemanggil bila beda; node top/detached memakai frame
   pemanggil, else runtime top persis seperti sebelumnya. Return berubah
   jadi `(JsObjectId, Option<u64>)` (id + frame pemilik).
2. **Server `DOM.resolveNode`**: frame diturunkan dari
   `executionContextId` via `frame_for_context` (dulu divalidasi lalu
   dibuang), diteruskan ke engine; objectId balikan di-tag
   `f<frame>:<id>` bila realm child, bare bila top.
3. **Audit arm DOM lain (plan §3.3)**: `describeNode`,
   `getContentQuads`, `getBoxModel`, `scrollIntoViewIfNeeded` sudah
   parse tag via `dom_ids` (M184) — tidak diubah. `setFileInputFiles`
   tidak ada. **`DOM.requestNode` terbukti salah realm** (dashboard
   issue 147): parse objectId bare u64 + engine resolve di runtime top
   saja — kini parse tag dan threading `frame_id` ke
   `dom_request_node(frame_id, object_id)`.
4. **Bug kedua ditemukan probe gate** (dashboard issue 148): setelah fix
   1–2, nested click gagal `no such handle: 30` — dispose handle top
   bare 30 (`#mid`) me-release id 30 di SEMUA frame realm (fallback
   walk M179 di `Runtime.releaseObject`), membunuh handle leaf
   `f<leaf>:30` yang masih hidup. Semua jalur hasil
   (evaluate/callFunctionOn/getProperties/resolveNode) kini men-tag
   objectId frame, jadi bare id selalu main realm; walk releaseObject
   dan fallback walk `Runtime.getProperties` (bisa mengembalikan objek
   realm lain ber-id numerik sama) dicabut, `session_frame_ids` dihapus.
5. Actor: reply `DomResolveNode` jadi `(JsObjectId, Option<u64>)`,
   `DomRequestNode` membawa `frame_id`. Gate
   `playwright-framelocator-depth.mjs`: PIN check 2 dibalik positif
   (click mendarat, `__clicks===1`), check 2b nested fill `#inp`
   ditambah (twin BiDi sudah punya `leaf.type` check 3 setara).

## 4. Gate results (builder)

- CDP depth: **9/9** (`gate-cdp2.log`) — click + fill nested mendarat.
- BiDi depth twin: **6/6** (`gate-bidi.log`), tidak berubah.
- Negctl CDP lawan binary M189 (`860cd726…`): **8/9**, hanya check 2
  click gagal (Timeout 5000ms, clicks=undefined) — persis PIN lama.
  Check 2b fill lolos juga di binary lama (fill tidak lewat
  hit-target check), jadi diskriminatornya click.

## 5. Deviations / follow-ups (builder)

- `dom_resolve_node`: bila `executionContextId`/`frame_id` pemanggil
  beda dengan frame pemilik node, realm pemilik menang (bukan error) —
  wrapper cross-realm tidak dibuat.
- Node detached yang dulu hidup di child frame: `frame_of_node` None,
  dibungkus di frame pemanggil/top seperti sebelumnya.
- `DOM.requestNode` untuk node child: rantai ancestor berhenti di root
  dokumen child; `doc_url` payload `setChildNodes` tetap URL top
  (kosmetik, tidak diubah).
- Deviasi M184 lain tetap: CSS eksternal child, touch/wheel tidak
  frame-routed, paint child tidak dikomposit. postMessage di luar scope.

## 6. Full-suite numbers (builder)

Log mentah `~/workspace/m190-logs/`, tally `builder-tally.txt`.
Battery **1963/1983/1963/83** (default/realtext/nodefault/stub, semua
exit 0), TND **104/47** exit 101 set identik
`m160-logs-v/tnd-expected-failures.txt`, fuzz 2000/2000, M11 style +
geometry hash utuh. Regresi **323/323**, raw **17/17**, Gate3 **23/23**,
jscompat **121/0/0 dua jalur + cross-path 6/6**, lib veyra-js
**371/371**, workspace --lib **1023/0**, matrix **212/114**, CDP
**93 metode/16 domain**. Sha final debug `61445360…`, release
`516ea7c4…`. Satu VM restart di tengah regresi (82 log) — driver
resume dari marker, regresi diulang penuh, fase bersih tidak diulang.

## 7. Parent verdict

Parent independent verification (logs `m190-logs-v/`): forced
rebuild reproduced builder shas exactly (debug `61445360…`,
release `516ea7c4…`). Gate CDP depth **9/9**, BiDi twin **6/6**,
negctl vs M189 binary **8/9** (only nested click fails, timeout).
Battery **1963/1983/1963/83** clean, TND **104/47** failed set
identical to canonical list, fuzz 2000/2000, regressions
**323/323**, raw 17/17, Gate 3 23/23, jscompat **121/0/0 both +
6/6**, lib exit 0 both, matrix 212/114, CDP 93/16.
Code read: owner-realm wrapping + executionContextId threading +
frame-tagged resolveNode result; requestNode tagged-id parse;
releaseObject/getProperties cross-realm walks removed (issues
147/148, both real, both fixed in scope).
**Verdict: PASS.** Nested frameLocator click/fill via CDP now
matches BiDi. Remaining deviations unchanged: external child CSS,
touch/wheel frame routing, child paint compositing.
