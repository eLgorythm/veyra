# M163 — CDP `Accessibility.loadComplete` + `Accessibility.nodesUpdated` — Evaluation

## §0. Plan

Plan otoritatif: `docs/M163_PLAN.md` (audit parent 2026-12-04). Scope
**chain item 7 dari 25**: dua event CDP `Accessibility` — `loadComplete`
(`{"root": AXNode}`) dan `nodesUpdated` (`{"nodes": AXNode[]}`) — di atas
delapan metode query M153. CDP only, no BiDi work (item 8 adalah
locator BiDi, terpisah), **nol metode baru**: dispatch region bertambah
2 string event saja (M161: 107 − 15 = 92 metode; M163: 109 − 17 =
**92** — recount di §2).

Keputusan desain plan §2: **D1** — `ax_id` stabil dari backend DOM id
(bukan counter per-build); **D2** — `loadComplete` via `LoadFired`
(revisi saat implementasi, lihat §4.1 — bentuk akhir: server post-step,
bukan actor-carried root); **D3** — `nodesUpdated` dari async dispatch
path dengan per-session requested-set + mutation-log cursor; **D4** —
scope CDP-only, event hanya ke sesi `ax_enabled`, `disable` menghentikannya.

Gap: domain `Accessibility` (M153) punya 8 metode dan NOL event —
klien yang meng-enable domain tidak pernah tahu kapan tree siap atau
berubah, harus polling `getFullAXTree`. Spec: `browser_protocol.json`
1.3 (pinned di repo).

## §1. What shipped

Lima file Rust + 1 gate script. Nol perubahan parser, nol bump
Puppeteer/Playwright, nol unit test baru (`veyra-js --lib` tetap 309).

### `crates/veyra-js/src/runtime.rs`
- `SharedDocState::ax_drain_mutation_count()` — menghitung mutasi DOM
  sejak drain AX terakhir, memakai cursor khusus berkunci `u64::MAX`
  di `mutation_cursors` (id `HostState` asli datang dari
  `NEXT_HOST_ID` mulai 1 — tidak bertabrakan); memotong log ke cursor
  terdaftar terkecil persis seperti `drain_shared_mutations`, jadi
  tidak pernah mengonsumsi cursor observer. Drain pertama mulai dari
  ujung log.

### `crates/veyra-engine-api/src/ax.rs` — D1
- `ax_id` kini backend DOM id (`backend_dom_node_id.to_string()`);
  field/init `next_ax` dihapus; doc modul diperbarui (id stabil DALAM
  satu dokumen, BUKAN antar dokumen — registry di-clear saat load dan
  me-mint ulang dari 1).
- Baru: `Engine::ax_mutation_count(tab_id) -> Option<usize>` (via
  `tab_js_ref` → runtime utama → `shared_doc()` → drain; `None`
  bila tidak ada runtime atau fitur `js` off; cfg-gated dua arah).

### `crates/veyra-engine-api/src/lib.rs` — Defect C (§4.4)
- `mint_loader_id()` dijadikan `pub` — SATU-SATUNYA counter loader-id
  untuk seluruh proses. Actor navigate + semua load sisi-engine
  (pembuatan `TabJs`, write rewrite, reload) semuanya memanggil ini.
  Counter ganda yang bertabrakan dihapus (lihat §4.4).

### `crates/veyra-devtools/src/actor.rs`
- Baru: `EngineCommand::AxMutationCount` + handler + metode actor
  `ax_mutation_count() -> Option<Option<usize>>`.
- `TargetEvent::LoadFired` TIDAK membawa `ax_root` (revisi D2 —
  lihat §4.1; bentuk awal sempat membawa root, di-revert).
- `navigate_on_tab_with`: mint loader-id kini dari `mint_loader_id()`
  milik engine — static lokal `NEXT_LOADER` dihapus (§4.4).
- `broadcast_navigation_burst` menerima `&Engine` (bukan `&mut`).

### `crates/veyra-devtools/src/server.rs` — D3 + D2 revisi
- `Session.ax_requested: HashMap<u64, Value>` (backend id → JSON
  AXNode terakhir yang diserialisasi), init di `Session::new`;
  `record_ax_response` / `record_ax_node` dipanggil di keenam arm
  query saat sukses (`getRootAXNode` mengembalikan `node` tunggal,
  lima lainnya `nodes[]`).
- `ax_canonical` men-strip `parentId` sebelum membandingkan (respons
  partial-tree menghilangkan `parentId` untuk root subtree-nya —
  membandingkan mentah akan false-positive di setiap diff pertama;
  reparenting sudah terlihat via `childIds` parent).
- `ax_node_changed` mengimplementasikan adopt-on-first-sight untuk
  `childIds`: node yang tercatat TANPA `childIds` dan kini PUNYA anak
  diadopsi diam-diam (entry di-refresh, tidak di-emit).
- Post-step `ax_nodes_updated` di branch `Ok` `handle_message`
  (session_key di-clone sebelum dispatch) — short-circuit TANPA
  actor call kecuali sesi punya AX state (`ax_enabled` ATAU recorded
  set non-kosong, sehingga sesi yang di-disable tetap men-drain dan
  cursor-nya tidak menahan log); drain → nol berarti tidak ada;
  non-nol + enabled → rebuild full tree, diff, prune node yang hilang
  (tanpa removal entry, Tier 1), emit `Accessibility.nodesUpdated`
  sebagai command `extra`.
- Post-step `ax_load_complete` (D2 revisi): `Connection.pending_ax_load:
  HashSet<u64>`; arm `LoadFired` di `event_texts` hanya mencatat
  target (dan tetap me-clear `ax_requested` untuk sesi di target itu
  — dokumen baru me-mint ulang id). Post-step men-drain set itu;
  untuk tiap target dengan sesi `ax_enabled` ia mengambil root via
  `ax_get_root_node(target_id)` milik actor (yang switch ke tab dan
  membangun tree) dan meng-emit `Accessibility.loadComplete`
  (`{"root": ...}`) per-session addressed (named via `for_session`,
  default via `CdpEvent::new`). Target tanpa sesi `ax_enabled`
  di-drain tanpa actor call. Fetch root yang gagal tidak mengirim
  apa-apa.
- **`with_session_id` diubah (D2 revisi)**: kini melewatkan stamping
  bila teks sudah membawa kunci `sessionId`; hanya men-stamp teks
  tanpa id (`CdpEvent::new` — `nodesUpdated`, console/exception di
  default session). Terbukti perlu: overwrite lama salah-route teks
  per-session ke sesi dispatching (`loadComplete` untuk sesi AX akan
  mendarat di sesi Playwright). Aman untuk producer lama: teks
  console/exception sudah membawa id sesi dispatching (no-op),
  `nodesUpdated` tidak punya id (tetap di-stamp).
- **Drain post-reply di `await_with_live_events` (§4.3 + §4.4)**:
  saat reply menang di `select!` yang biased, drain `try_recv`
  non-blocking jalan sebelum return — event trio
  (`InfoChanged`/`ContextsRecreated`/`LoadFired`) masuk `deferred`
  (setelah response, berurutan), yang lain live via sink seperti
  selama wait. `Lagged` break seperti loop `select!`. Ini membuat
  flag `LoadFired` set SEBELUM post-step command yang sama, secara
  deterministik (burst dikirim sebelum reply diproduksi). Mencakup
  semua arm navigasi (`Page.navigate`, `Page.reload`,
  `Page.setDocumentContent`, `navigateToHistoryEntry`/goBack/goForward)
  dalam satu tempat.
- **Kedua arm evaluate dibungkus `await_with_live_events` (§4.4)**:
  `Runtime.evaluate` dan `Runtime.callFunctionOn` kini menunggu
  lewat helper yang sama seperti arm navigate (actor di-clone dulu
  agar future tidak meminjam `self`; hasil jadi
  `Some(Some(outcome))`, `_` = shutdown). Tanpa ini, navigasi yang
  dipicu evaluate (`document.write` rewrite di `page.setContent`)
  tidak pernah mendapat `loadComplete` di batch yang sama.
- Counter mati `ServerState::NEXT_LOADER_ID` + `next_loader_id()`
  dihapus (§4.4). Arm `LoadFired` tidak lagi meng-emit `loadComplete`
  sendiri. Komentar usang "No events in Tier 1" di arm Accessibility
  diperbarui.

### Gate script (1 baru, regresi 229 → 230)
- `crates/veyra-devtools/tests/client/playwright-ax-events.mjs`
  (CDP, 13 checks — lihat §3).

## §2. Verification (builder's own runs, logs `~/workspace/m163-logs/`)

Binary (cargo build --offline, bersih setelah semua DIAG dihapus):
debug
`164ae9380c31b5c9b3827fd947624b7cec303d1a321a4550db4132008f93f4a8`,
release
`1976936c7c87b120a61d5f9338937dbf8e9520b51a115be32b8ae648f388d21e`.
Copy tersimpan di `m163-logs/veyra-debug-m163` +
`m163-logs/veyra-release-m163` (sha terverifikasi sebelum dan sesudah
negctl swap; binary di-restore ke `target/debug/veyra` setelah tiap
`cargo test`, yang membangun bin target secara berbeda — `cmp` +
sha256 cocok).

**FIX ROUND (§4.9) — binary di atas DIGANTI oleh build perbaikan**
(server.rs saja; `m163-logs/veyra-debug-m163` +
`veyra-release-m163` di-overwrite dengan sha baru, tercatat di
`m163-logs/fix/binary-shas.txt`): debug
`e5b04f6e253b05f1331548bdcf874616f1258495e4e73dca2d81dbaa6120905a`,
release
`dcd8511e35cb8369fdfb814a7940ef79de051c5cfac3e53177c7c03069039ffc`.
Semua angka di §2 di bawah ini adalah angka build PERTAMA; angka
fix-run ada di akhir §2 (paragraf "Fix round") dan §6 — yang
berlaku adalah angka fix-run.

- Gate `playwright-ax-events.mjs`: **13/13** — DUA kali berturut
  (`gate-ax-events-run8.log`, `gate-ax-events-run9.log`). Run 7
  (sebelum bungkus evaluate, §4.4): 12/13, hanya check 13 (0 event).
  Run 6 (sebelum fix loader, §4.4): 12/13, hanya check 13
  (`setContent` timeout).
- M153 guard `playwright-ax-tree.mjs` (D1): **44/44** sebelum
  menyentuh `ax.rs` (binary M162) DAN sesudah implementasi
  (`m153-on-m163.log`, `m153-on-m163-clean.log`).
- M161 gate `playwright-document-write.mjs`: **10/10** pada binary
  bersih (`m161-on-m163-clean.log`) — `setContent` sendiri bekerja
  di urutan fresh-page, termasuk check 7-nya.
- Negctl vs binary M162 (debug `15cf8317…`, sha diverifikasi sebelum
  swap; binary M162 TIDAK ditimpa): **3/13** — lolos hanya check
  1, 7, 12 (vacuous, sesuai ekspektasi plan); gagal check
  2,3,4,5,6,8,9,10,11 sebagai check FAIL, dan check 13 tidak sempat
  jalan karena `page.setContent` TIMEOUT di binary lama (lihat §4.6
  — timeout itu sendiri bukti defect loader pre-existing).
- Battery (ALL DONE 13:01:05 UTC; `battery-progress.txt`): default
  **1841/0**, realtext **1861/0**, nodefault **1841/0**, stub
  **66/0**, TND **103/47** (exit 101 — failed set identik byte-per-byte
  dengan daftar kanonis M160 `m160-logs-v/tnd-expected-failures.txt`,
  47 nama; `tnd-failures.txt` tersimpan; ekstraksi harus men-strip
  ` ...` dari format `test <nama> ... FAILED` — pelajaran M163,
  lihat §4.7), fuzz **2000/2000, 0 panics** (slowest 18.925 µs),
  M11 style ✓ + geometry ✓. Cross-check (rumus M160):
  1841+1861+1841+66+103 = **5712** (sama persis dengan M162 — nol
  unit test baru, sesuai §1).
- Regressions **230/230 efektif** (`run-regressions.out` as-run
  228/230 — dua gagal adalah flake yang sudah dikenal:
  `cdp-metrics-override.mjs` (stall 5 dtk menunggu
  `Page.loadEventFired`, re-run mandiri **lolos 5/5** dalam
  `reg-flake-metrics-rerun.log`) dan
  `bidi:raw-navigation-committed-bidi.mjs` (navigate timeout 10 dtk,
  flake yang sama seperti M162, re-run mandiri **lolos**
  `reg-flake-rawnav-rerun.log`). Gate baru lolos di dalam run
  regresi (13/13).
- Raw **17/17** (`run-raw.out`).
- Gate 3 **23/23** (`run-gate3.out`).
- jscompat: BiDi **80/0/0**, CDP **80/0/0**, cross-path **6/6**
  (`parent-jscompat-*.log`, `jscompat-driver.out`).
- `veyra-js --lib` final: **309/309** (`lib.log` — sama seperti
  M162, nol test baru); binary debug di-restore sesudahnya + sha
  terverifikasi (`164ae938…`).
- Matrix re-check (`tests/smoke/gate-capability.py check`):
  **189 features agree** (`matrix-check.log`) — tidak berubah,
  sesuai ekspektasi (event bukan fitur matrix).
- CDP recount (skrip `count-cdp2.py` — region dari
  `ax_nodes_updated` s.d. akhir `event_texts`,
  `server.rs:1811-6643`): **109** string `Domain.Method` distinct −
  **17** event yang benar-benar di-emit (ekstraksi
  `CdpEvent::new`/`for_session`, termasuk dua event M163) =
  **92 metode, 16 domain** — tepat seperti ekspektasi plan §0.
  (Naive grep seluruh file memberi 111 — salah, seperti yang sudah
  didokumentasikan sejak M161; region M161 `2241-6292` bergeser
  karena helper post-step M163 berada SEBELUM `dispatch`.)

**Fix round (§4.9) — verifikasi ulang penuh pada binary fix
(debug `e5b04f6e…`, release `dcd8511e…`; log
`~/workspace/m163-logs/fix/`):** `cdp-media-query` **6/6 lima
run berturut** (`fix-media-query-run1..5.log`); late-listener
probe **10/10 seen** (script temp, sudah dihapus); gate
`playwright-ax-events.mjs` **13/13**
(`fix-gate-ax-events.log/.err`); negctl vs binary M162 **3/13**
— lolos hanya check 1, 7, 12
(`fix-gate-ax-events-negctl.log/.err`); M153 guard
`playwright-ax-tree.mjs` **44/44** (`fix-m153.log`); M161 gate
`playwright-document-write.mjs` **10/10** (`fix-m161.log`);
battery (`fix/battery-*.log`, `battery-progress.txt`, driver
pertama mati kena restart service di tengah nodefault — di-resume
dari nodefault, default + realtext tidak diulang): default
**1841/0**, realtext **1861/0**, nodefault **1841/0**, stub
**66/0**, TND **103/47** (exit 101 — failed set identik
byte-per-byte dengan kanonis M160, `fix-tnd-failures.txt`), fuzz
**2000/2000, 0 panics** (slowest 13.504 µs), M11 style ✓ +
geometry ✓, cross-check 1841+1861+1841+66+103 = **5712** (sama
persis dengan M162 — nol unit test baru); regressions
**230/230, fail=0** (`fix/run-regressions.out` — BERSIH, nol
flake); raw **17/17** (`fix/run-raw.out`); Gate 3 **23/23**
(`fix/run-gate3.out`); jscompat BiDi **80/0/0**, CDP **80/0/0**,
cross-path **6/6** (`fix/parent-jscompat-*.log`); `veyra-js
--lib` **309/309** (`fix/lib.log`; binary debug di-restore
sesudahnya + sha terverifikasi `e5b04f6e…`, `cmp` cocok);
matrix re-check **189 features agree**
(`fix/matrix-check.log`); CDP recount
(`fix/count-cdp-fix.py`, region `ax_nodes_updated` s.d. akhir
`event_texts`): **109 − 17 = 92 metode, 16 domain**
(`fix/cdp-count.txt`).

**Fix round 2 (§4.10) — binary fix2 (debug `34a5eb94…`,
release `a8871d63…`; log `~/workspace/m163-logs/fix2/`):**
`cdp-media-query` **6/6 sepuluh run berturut**; late-listener
probe **20/20 seen**; gate 13/13; negctl 3/13 {1,7,12}; M153
44/44; M161 10/10; battery 1841/1861/1841/66, TND 103/47
identik, fuzz 2000/2000 (slowest 13.098 µs), M11 ✓✓,
cross-check 5712; regressions **227/230 efektif** — tiga
gagal ganda (`playwright-early-dcl`, `playwright-history-js`,
`playwright-location-href`): delay 5 ms pada seluruh trio
memecahkan promptness event konteks (§4.10). Raw / Gate 3 /
jscompat / lib / matrix / CDP tidak diulang pada fix2.

**Fix round 2b (§4.11) — binary fix2b (debug `65fc9d2c…`,
release `469149ec…`; log `~/workspace/m163-logs/fix2b/`) —
INI BINARY YANG BERLAKU.** Targeted: `cdp-media-query`
**6/6 × 10 run** (`2b-media-query-run1..10.log/.err`);
late-listener probe **20/20 seen** (script temp, sudah
dihapus); `playwright-early-dcl` **3/3**, `playwright-location-href`
**3/3** (`2b-early-dcl-run*.log/.err`, `2b-location-href-run*.log/.err`);
`playwright-history-js` **5/5** pada release 2b
(`2b-history-rel-run1..5.log/.err`) — run awal 0/8 adalah
artefak binary release fix2 yang belum diganti (§4.11);
`playwright-history`, `cdp-history-js`, `cdp-history` lolos
(`2b-*.log/.err`); gate `playwright-ax-events.mjs` **13/13**
(`2b-gate-ax-events.log/.err`); negctl vs binary M162 **3/13**
— lolos hanya check 1, 7, 12
(`2b-gate-ax-events-negctl.log/.err`); M153 guard **44/44**
(`2b-m153.log`); M161 gate **10/10** (`2b-m161.log`); battery
(ALL DONE 18:29:24; `battery-progress.txt`): default
**1841/0**, realtext **1861/0**, nodefault **1841/0**, stub
**66/0**, TND **103/47** (exit 101 — failed set identik
byte-per-byte dengan kanonis M160, `2b-tnd-failures.txt`),
fuzz **2000/2000, 0 panics** (slowest 13.771 µs), M11 style ✓
+ geometry ✓, cross-check 1841+1861+1841+66+103 = **5712**;
regressions **230/230 efektif**
(`regressions-resume-driver.out` — driver pertama mati kena
restart service sebelum menulis tally; 230 log ada semua,
tally as-run 225 pass + 5 tanpa marker akhir, resume
**pass=230 fail=0 skipped=225**: kelimanya lolos, tiga di
antaranya false-alarm format — 2× `raw-exception-line-col`
"6/6 checks passed", 2× probe `DONE`/JSON akhir — dan 1×
`playwright-probe` wikipedia goto timeout 10 dtk, flake
jaringan sandbox yang lolos di re-run 9.455 ms); raw **17/17**
(`raw-driver.out`); Gate 3 **23/23** (`gate3-driver.out`);
jscompat BiDi **80/0/0**, CDP **80/0/0**, cross-path **6/6**
(`parent-jscompat-*.log`); `cargo test -p veyra-engine-api`
**457 passed, 0 failed** (`lib.log` — total semua target
paket itu, BUKAN angka "lib"); `veyra-js --lib` **309/309**
(`lib-veyra-js.log` — "lib" = lib target veyra-js, lihat
`m162-logs-v/parent-lib.log`: `Running unittests src/lib.rs
(veyra_js-…)`; binary debug di-restore sesudahnya + sha
terverifikasi `65fc9d2c…`, `cmp` cocok); matrix re-check
**189 features agree** (`fix2b/matrix-check.log` — ke-189
entri state ada di `TEST_CAPABILITY_MATRIX.md`; matrix +
state tidak berubah sejak M162, mtime 07:53); CDP recount
(`fix2b/count-cdp-fix2b.py`, region `ax_nodes_updated` s.d.
akhir `event_texts`): **109 − 17 = 92 metode, 16 domain**
(`fix2b/cdp-count.txt` — identik dengan fix1, hanya offset
byte region bergeser). Shas tercatat di
`m163-logs/fix/binary-shas.txt` (baris fix2b).

## §3. Gate oracles (13 checks, CDP saja)

Fixture loopback dua halaman (`/` title "AX Events", `/two` title
"AX Events Two"), h1 + `div#box` (button#save, textbox, span#inner)
+ `div#other` (p#other-p). Setiap evaluate/session.send total
(try/catch, pelajaran M157). `ev` me-retry 3× (jeda 200 ms) pada
"Execution context was destroyed" (race yang sudah dikenal dari
gate M161).

| # | Oracle |
|---|---|
| 1 | Tanpa `enable`, navigasi: tidak ada `loadComplete` (vacuous di binary lama — didokumentasikan) |
| 2 | Setelah `enable` + `goto`: tepat satu `loadComplete`, `root.role === "RootWebArea"`, `root.name ===` judul halaman |
| 3 | Root `loadComplete` `nodeId` === root `getFullAXTree` `nodeId` (D1 — id sama) |
| 4 | Navigasi kedua (judul berbeda): `loadComplete` datang lagi dengan root BARU (judul baru + root `nodeId` === root `getFullAXTree` dokumen baru). TIDAK meng-assert id root berbeda antar dokumen — lihat §4.5 |
| 5 | `getFullAXTree`, lalu evaluate mengubah textContent button: `nodesUpdated` datang berisi button (role `button`, nama baru) |
| 6 | `getPartialAXTree` pada `#box` SAJA, lalu mutasi node di `#other`: TIDAK ada `nodesUpdated` — DENGAN positive control: mutasi button yang di-request setelahnya HARUS memicu event (tanpa ini check 6 lolos vacuous di binary lama dan negctl jadi 4/13, bukan 3/13) |
| 7 | No-op evaluate (tanpa perubahan DOM): TIDAK ada `nodesUpdated` (vacuous di binary lama — didokumentasikan) |
| 8 | `setAttribute("aria-label", ...)` pada button yang di-request: `nodesUpdated` dengan nama baru |
| 9 | Append elemen baru di dalam `#box` yang di-request: `nodesUpdated` berisi parent `#box` (children berubah) dan TIDAK berisi node baru itu sendiri (never requested) |
| 10 | Id stabil: `nodeId` button dari `getFullAXTree` sebelum mutasi === sesudah (D1) — memakai insert-before (menggeser id counter per-build lama, jadi gagal di binary lama) |
| 11 | Hapus node yang di-request (`parent.removeChild(node)`): tidak crash; parent di-emit dengan children list terbaru; tidak ada removal entry |
| 12 | `disable`, lalu mutasi: TIDAK ada `nodesUpdated` (vacuous di binary lama — didokumentasikan) |
| 13 | `page.setContent` (konten segar): `loadComplete` datang dengan root baru — di-enable dulu (check 12 men-disable; tanpa re-enable tidak ada `loadComplete` yang bisa datang — bug gate, lihat §4.5) |

Keputusan desain gate yang memengaruhi arti hasil (bukan sekadar
implementasi):
- **Mutasi lewat `Runtime.evaluate` sesi INI, BUKAN `page.evaluate`.**
  Post-step `nodesUpdated` menumpang response sesi yang mengeluarkan
  command (plan D3: extras menumpang sesi dispatching). Mutasi via
  sesi Playwright sendiri hanya ter-pick-up pada command BERIKUTNYA
  dari sesi AX (cursor AX hanya maju saat sesi ber-state AX men-drain
  — sticky, tidak hilang). Run gate pertama (versi `page.evaluate`)
  memberi 4/13, dan repro membuktikan `page.evaluate` bekerja baik
  tapi tidak menghasilkan event; beralih ke session
  `Runtime.evaluate` memperbaikinya.
- **Check 11 memakai `parent.removeChild(node)`.** `ChildNode.remove()`
  TIDAK ADA di Veyra (tidak ada binding `remove()`; gap DOM
  pre-existing, follow-up, bukan scope M163). Versi pertama memakai
  `.remove()`, yang melempar JS TypeError secara diam-diam
  (`Runtime.evaluate` mengembalikan exceptionDetails, bukan transport
  error) — ini yang mendorong penambahan deteksi exception ke helper
  `ev` (mutasi yang throw kini fail fast, bukan timeout menunggu event).

## §4. Deviations and findings

### §4.1 D2 DIREVISI — actor-carried root → server post-step (Defect A + B)

Plan §2 D2 memerintahkan actor membangun root AXNode saat load dan
membawanya di `TargetEvent::LoadFired` (`ax_root`), lalu server
meneruskannya dari arm `event_texts`. Bentuk itu DIIMPLEMENTASI dulu,
lalu DI-REVERT seluruhnya — karena dua defect yang dibuktikan di
bawah (§4.2, §4.3). Bentuk akhir yang dikirim:

- `LoadFired` kembali tanpa payload; arm `event_texts`-nya hanya
  mencatat target di `pending_ax_load` (dan me-clear `ax_requested`
  sesi di target itu).
- Post-step `ax_load_complete` (di `handle_message`, setelah dispatch
  return) men-drain set itu, mengambil root via actor
  (`ax_get_root_node`, satu full-tree build ~3 ms), dan meng-emit
  `loadComplete` per-session addressed.
- Drain post-reply di `await_with_live_events` (§4.3) membuat flag
  set sebelum post-step yang sama, secara deterministik.
- `with_session_id` melewatkan stamping bila teks sudah membawa
  `sessionId` (§1) — overwrite lama salah-route teks per-session ke
  sesi dispatching.

Tradeoff yang dicatat: root kini diambil SETELAH reply ditentukan
(satu build tree menunda pengiriman batch response lengkap), bukan
saat load. Itu disengaja — menunda pengiriman batch tidak pernah
memecah `loadEventFired` keluar dari batch, sedangkan build di ekor
navigate memecahnya (§4.2).

Limitasi yang TERSISA dan TERTUTUP oleh perbaikan §4.4: sebelum
arm evaluate dibungkus `await_with_live_events`, load yang tiba via
outer loop (navigasi yang dipicu evaluate, bukan navigate command)
baru di-drain pada post-step command BERIKUTNYA — satu command
terlambat. Setelah bungkus itu, limitasi ini TIDAK LAGI BERLAKU:
navigasi yang dipicu evaluate juga men-drain di command yang sama
(dibuktikan gate run 8/9, check 13).

### §4.2 Defect A — build tree di ekor navigate memecah burst; flake "Execution context was destroyed" (DIPERBAIKI, root-caused)

Gejala: `page.evaluate` tepat setelah `goto` kadang gagal dengan
"Execution context was destroyed, most likely because of a
navigation" — bahkan TANPA aktivitas AX.

- Bisect (`diag-bisect.mjs`, varian A goto-only s.d. F
  +enable+full+session-eval, fresh page per varian): binary M163
  pertama, 3 run: gagal tersebar di SEMUA varian termasuk A
  (~separuh evaluate gagal). **Binary M162, bisect sama, 3 run:
  18/18 LOLOS.**
- Eksperimen stub: `ax_root_for` di-stub ke `None` (tanpa build tree
  di ekor LoadFired) → bisect **18/18**. `sleep` 100 ms murni di
  tempat build → flake kembali (7/18). Pemicunya DELAY, bukan side
  effect — padahal build tree penuh sendiri hanya ~3 ms
  (`getFullAXTree` 3 ms via CDP timing).
- Capture CDP mentah (`cap-cdp.mjs`, raw WebSocket, tanpa
  Playwright): wire order M162 adalah response → Destroyed →
  Created → loadEventFired, semua ~1 ms. Build M163 pertama: reply
  menang di `select!` yang biased di `await_with_live_events`
  dengan deferred=[Destroyed, Created] saja — `LoadFired` masih
  pending, diteruskan live oleh outer loop SETELAH response (trace
  DIAG membuktikan ini di 3 run). Trace sisi-Playwright
  (`pw-trace.mjs`): `goto` resolve di +75..+103 ms sementara event
  context datang ~25–40 ms kemudian; `page.evaluate` langsung
  sesudahnya gagal karena Playwright sudah membersihkan main-world
  context pada `frameNavigated` live dan `executionContextCreated`
  yang baru belum tiba. (Caveat: timestamp CDP Destroyed di trace
  itu dari koneksi browser KEDUA — sesi saya — bukan sesi Playwright
  sendiri, jadi tidak mencerminkan pandangan Playwright; timing
  goto-resolve vs evaluate-fail adalah sinyal yang dapat diandalkan.)
- **Perbaikan**: build tree dihapus dari ekor navigate seluruhnya
  (actor-side `ax_root` dihapus; `LoadFired` kembali tanpa payload)
  dan emisi `loadComplete` pindah ke server post-step
  (`ax_load_complete`), yang jalan setelah reply navigate
  ditentukan dan hanya menunda pengiriman batch response lengkap.
  Terverifikasi: bisect **18/18 pada binary yang diperbaiki, 3 run**.

### §4.3 Defect B — `loadComplete` satu command terlambat / root basi (DIPERBAIKI, root-caused)

Gejala: setelah perbaikan Defect A, gate run 3 memberi 11/12 dengan
check 4 gagal: `loadComplete` kedua tiba tapi membawa root dokumen
LAMA ("AX Events", bukan "AX Events Two").

- Repro (`repro-lc.mjs`, sleep 500 ms) menunjukkan judul BENAR —
  mekanismenya benar; gate (tanpa sleep) mengekspos keterlambatan.
  Repro 2 (`repro-lc2.mjs`, urutan gate persis, tanpa sleep)
  membuktikan setiap `loadComplete` di-emit SATU COMMAND TERLAMBAT:
  LC#N di-drain oleh post-step command SETELAH navigate yang
  menyebabkannya (mis. LC untuk goto#2 tiba selama `getFullAXTree`
  check 3; LC untuk goto#3 tiba selama `getFullAXTree` check 4).
- Root cause: reply menang di `select!` yang biased sebelum task
  server mengonsumsi `LoadFired` (engine mengirim burst dan
  menyelesaikan reply dalam satu burst sinkron), jadi flag
  `LoadFired` baru di-set oleh outer loop SETELAH post-step navigate
  berjalan. Overwrite `with_session_id` adalah hazard pengiriman
  kedua yang independen (diperbaiki terpisah, §1) — `loadComplete`
  build pertama justru sampai ke sesi AX via outer loop (tanpa stamp),
  itulah mengapa check 1–4 lolos di build pertama meski ada overwrite.
- **Perbaikan**: drain post-reply di dalam `await_with_live_events`
  (§1). Terverifikasi dengan repro-lc2 (2 run): tiap `loadComplete`
  kini tiba di batch YANG SAMA dengan navigate-nya (milidetik yang
  sama dengan goto done), judul benar, tanpa duplikat; load sebelum
  `enable` benar-benar TIDAK menghasilkan `loadComplete` (flag
  di-drain dengan `any_enabled` false). Gate run 6: check 1–12 lolos,
  check 4 benar.

### §4.4 Defect C — tabrakan loader-id membuat `page.setContent` timeout; arm evaluate tidak men-drain burst (DIPERBAIKI, root-caused)

Gejala: `page.setContent` timeout (30 dtk; 10 dtk di copy diag) di
check 13 gate, sementara dokumen SUDAH terganti (title via session
evaluate setelah timeout = "Fresh Content") — load wait tidak pernah
resolve, alias tidak ada `loadEventFired` yang sampai ke Playwright
untuk write itu. Repro menunjukkan setContent BEKERJA di state yang
lebih sederhana (`repro-sc.mjs`: enable + 2 goto → setContent resolve
~170 ms dengan LC "Set Content"; `repro-sc2.mjs`: sama + `disable` +
mutasi sesi sebelum setContent → resolve). Gate M161 lolos 10/10 pada
binary yang sama. Jadi timeout spesifik pada state gate di check 13
(setelah 4 goto, banyak query AX, mutasi, disable + re-enable).

Dua kaki root cause, keduanya dibuktikan:

**Kaki 1 — tiga counter `loader-N` independen.** Loader id di-mint
dari TIGA counter yang semuanya mulai dari 1:
- engine `mint_loader_id()` (`lib.rs:98`, `NEXT_LOADER_ID`),
- actor `NEXT_LOADER` (`actor.rs:3932`, static lokal di
  `navigate_on_tab_with`),
- server `NEXT_LOADER_ID` (`server.rs:78`, mati — tidak ada caller).
Bukti dari instrumentasi DIAG (sementara, sudah dihapus): rewrite
drain di check 13 memanggil `begin_navigation` yang me-mint
`loader-4` — SAMA dengan loader saat itu (`loader-4` dari goto#4,
mint-an actor). `current_loader_id` TIDAK berubah →
`navigation_during_call` mengembalikan None → tidak ada burst →
tidak ada `LoadFired` → load wait Playwright hang — sementara judul
sudah berubah (rewrite DITERAPKAN, hanya burst-nya yang hilang).
Tabrakan ini count-dependent, bukan timing: gate M161 lolos karena
urutannya lebih pendek / hitungannya tidak sejajar; di repro-sc2
write me-mint `loader-4` saat current `loader-2` (tidak tabrakan).
**Perbaikan**: satu counter — `mint_loader_id()` milik engine
dijadikan `pub` dan dipakai semua mint (actor navigate +
engine-side); counter server yang mati dihapus. Komentar di
`mint_loader_id` kini melarang mint `"loader-N"` di tempat lain.
(Lihat juga §4.8 untuk bau terkait yang dibiarkan.)

**Kaki 2 — arm evaluate tidak men-drain burst sebelum post-step.**
Setelah kaki 1 diperbaiki, gate run 7: 12/13 — setContent RESOLVE
(tidak timeout lagi) tapi `loadComplete` 0 event. Sebab:
`Runtime.evaluate` / `Runtime.callFunctionOn` memakai plain
`.await` pada actor call, bukan `await_with_live_events` — task
server terblokir menunggu reply actor dan tidak pernah mem-poll
broadcast channel, jadi post-step `ax_load_complete` jalan SEBELUM
`LoadFired` dikonsumsi (flag kosong) dan `loadComplete` tidak
di-emit; flag baru di-set outer loop SETELAH response, lalu
di-drain post-step command BERIKUTNYA — tapi gate berakhir, jadi
tidak ada command berikutnya. **Perbaikan**: kedua arm evaluate
dibungkus `await_with_live_events` (pola yang sama seperti arm
navigate; §1). Gate run 8 dan 9: **13/13**.

### §4.5 Keputusan gate & temuan kecil (dicatat, bukan diam-diam)

- **Check 4 TIDAK meng-assert id root baru berbeda antar dokumen.**
  `DomRegistry::clear()` me-reset `next_id = 1`, jadi nodeId root
  adalah `"1"` di KEDUA dokumen saat run; check meng-assert judul
  baru + root nodeId === root `getFullAXTree` dokumen baru. Itu
  wording plan §3 yang longgar ("new root id") — yang diuji adalah
  root DOKUMEN BARU, bukan id yang berbeda secara numerik. Id stabil
  D1 adalah stabil DALAM dokumen; antar dokumen id di-mint ulang
  dari 1 (doc `ax.rs` diperbarui untuk menyatakan ini).
- **Check 6 membawa positive control** (§3) — tanpa itu check 6
  lolos vacuous di binary lama dan negctl jadi 4/13, bukan 3/13
  yang diharapkan plan.
- **`parentId` di-strip sebelum diff; `childIds` adopt-on-first-sight**
  (§1). Tanpa strip, respons partial-tree (yang menghilangkan
  `parentId` untuk root subtree-nya) akan false-positive di setiap
  diff pertama. Tanpa adopt, node yang tercatat tanpa `childIds`
  lalu mendapat anak akan di-emit padahal tidak ada yang berubah
  pada node itu sendiri — hanya leaf-append yang memicu edge ini
  (satu miss per node, saat pertama kali terlihat punya anak).
- **Pengiriman per-sesi + cursor sticky** (§3): post-step menumpang
  sesi yang mengeluarkan command; cursor AX hanya maju saat sesi
  ber-state AX men-drain — mutasi dari sesi lain tidak hilang,
  hanya tertunda sampai command AX berikutnya.
- **Bug gate check 13 (diperbaiki saat verifikasi, bukan di engine):**
  check 12 memanggil `Accessibility.disable`, lalu check 13
  mengharapkan `loadComplete` setelah `page.setContent` TANPA
  re-enable — tidak ada `loadComplete` yang bisa tiba saat disabled.
  Gate diperbaiki (re-enable sebelum setContent); copy diag
  (`gate-diag13.mjs`, sudah dihapus) yang pertama memakai re-enable.
- **Instrumentasi sementara DIHAPUS semua sebelum build final:**
  eprintln `[DIAG2]`/`[DIAG5]` di `server.rs`, `[DIAG3]` di
  `actor.rs`, `[DIAG4]` di `lib.rs`, dump stderr di `finally` gate,
  dan semua script diag/probe di `tests/client/` (`repro-ax`,
  `diag-bisect`, `cap-cdp`, `time-ax`, `pw-trace`, `repro-lc`,
  `repro-lc2`, `repro-sc`, `repro-sc2`, `gate-diag13`,
  `repro-write`, `diag-ax-setcontent`, `diag-setcontent2`).
  Build final (debug + release) bersih dari semuanya; grep
  `DIAG2|DIAG3|DIAG4|DIAG5|gate-servererr` di `crates/` = 0 hit
  sebelum build.

### §4.6 Negctl check 13 — `setContent` timeout di binary lama adalah bukti defect, bukan artefak gate

Negctl 3/13: check 13 tidak pernah jalan karena `page.setContent`
timeout 30 dtk di binary M162. Itu BUKAN kegagalan harness yang
harus disembunyikan — itu defect loader (§4.4 kaki 1) yang SUDAH
ADA di M162: urutan gate (4 goto) menyelaraskan kedua counter di
binary lama persis seperti di build M163 pra-perbaikan. Failed set
negctl tetap tepat 10 check yang diharapkan plan
({2,3,4,5,6,8,9,10,11,13}) — check 13 gagal via timeout, bukan via
baris FAIL, karena binary lama bahkan tidak bisa menyelesaikan
`setContent` di urutan ini. M163 memperbaikinya, dan check 13 lolos
13/13 di binary baru.

### §4.7 Pelajaran ekstraksi TND

Ekstraksi nama gagal TND dari `battery-true-nodefault.log` HARUS
men-strip ` ...` dari format `test <nama> ... FAILED` — grab awk
`$1` yang naif mengumpulkan teks panic stdout (pelajaran M162 yang
sudah diperbaiki di `watchdog-run.sh` tidak mencakup pola ini).
Ekstraksi benar: `grep -E "^test .* FAILED" | grep -v "test result:"
| sed 's/^test //; s/ \.\.\. FAILED.*//; s/ FAILED.*//' | sort` →
47 nama, identik byte-per-byte dengan kanonis
(`tnd-failures.txt` tersimpan).

### §4.8 Bau residual — fallback `loader_id_for` (tidak diubah)

`ServerState::loader_id_for` mengembalikan
`format!("loader-{target_id}")` bila tidak ada loader tersimpan
untuk target (dipakai `Page.getFrameTree`). String itu bisa
bertabrakan dengan id mint-an asli (`loader-2` untuk target 2).
Ini read-only (tidak dipakai deteksi navigasi) dan hanya muncul
sebelum navigate pertama menyimpan id — dibiarkan apa adanya
(minimal fix), follow-up §5.

### §4.9 FIX ROUND — drain post-reply membundel `loadEventFired` ke respons navigate; regresi `cdp-media-query` (DIPERBAIKI, root-caused)

Temuan verifikasi parent (2026-12-04, SETELAH build pertama
diklaim selesai): regresi `cdp-media-query.mjs` gagal —
`Page.loadEventFired` tidak pernah tiba dalam wait 5 dtk sesudah
`Page.navigate` (0 baris PASS). Bukan flake: parent 0/3
(full-run + isolated re-run watchdog + isolated parent),
lalu batch 5 run memberi 3 lolos / 2 gagal; binary M162 pada
script yang sama 8/8 lolos. Semua fase parent lain HIJAU di
binary pertama (gate 13/13, negctl 3/13 {1,7,12}, M153 44/44,
M161 10/10, battery, TND, fuzz) — regresi terisolasi di urutan
pengiriman load-event.

Root cause: drain post-reply §4.3. Saat reply menang di
`select!` yang biased, drain `try_recv` menangkap `LoadFired`
yang sudah di-broadcast dan teksnya masuk `deferred`, lalu arm
navigate meng-append-nya ke `extra` — respons navigate dan
`loadEventFired` terkirim dalam SATU flush. Klien raw-WS yang
memasang listener `loadEventFired` HANYA sesudah promise
navigate resolve (persis pola `cdp-media-query.mjs` — pola yang
legit: Chrome menjamin respons mendahului event) kelewatan
event itu: parser `ws` meng-emit respons dan event secara
sinkron dalam satu burst, dan listener yang dipasang di microtask
tidak pernah jalan di antaranya. Probe parent membuktikan
mekanisme ini (late-listener probe: M163 2/10 miss; M162 1/5
miss pada fixture minimal — race-nya SUDAH ADA di M162 via arm
event yang men-defer trio ke `extra`, tapi drain memperlebar
jendela bundling sampai script nyata berubah dari 8/8 menjadi
coin-flip). Ini juga melanggar invarian kode sendiri (actor.rs +
komentar arm `LoadFired`: "The `Page.navigate` response was
already sent before these events reach the client").

Perbaikan (server.rs saja, tanpa ubah harness — mengubah
`cdp-media-query.mjs` untuk memasang listener lebih awal akan
menutupi regresi):

- `Connection.pending_trio: Vec<String>` baru — teks trio yang
  dikonsumsi `await_with_live_events` selama wait.
- Kedua situs trio (arm event + drain post-reply) me-render via
  `event_texts` — side effect `pending_ax_load` TETAP terjadi
  saat wait, jadi `ax_load_complete` post-step tetap meng-emit
  `loadComplete` di batch command yang sama (Defect B tetap
  diperbaiki) — tapi teksnya masuk `pending_trio`, BUKAN
  `deferred`.
- Mekanisme `deferred` DIHAPUS seluruhnya: `await_with_live_events`
  kini mengembalikan `Option<T>` saja; keenam call site
  (`navigate_to_history_entry`, `Page.navigate`, `Page.reload`,
  `Page.setDocumentContent`, `Runtime.evaluate`,
  `Runtime.callFunctionOn`) tidak lagi meng-append trio ke `extra`
  — footgun bundling hilang permanen.
- Outer loop (`run_connection`) mendapat branch `select!` baru:
  `_ = tokio::task::yield_now(), if !conn.pending_trio.is_empty()`
  yang mem-flush stash SETELAH satu yield — iterasi `select!`
  yang lebih lambat dari pengiriman respons, persis jalur
  pengiriman pra-M163. Tanpa yield, respons + event masih bisa
  tiba dalam satu burst parse sinkron.
- Efek samping yang dicatat: trio yang dikonsumsi saat wait kini
  TIDAK LAGI hilang di jalur navigate-Err (wart lama `deferred`
  di LOAD_LATENCY_EVALUATION.md §9) — stash bertahan melewati
  respons error dan di-flush sesudahnya, sama seperti bila event
  tiba via outer loop.
- `loadComplete` TIDAK dipindah: ia tetap menumpang `extra`
  batch command (desain Defect B — gate Playwright memasang
  listener sebelum command, jadi tidak terpengaruh race ini).

Bukti perbaikan (binary fix, debug `e5b04f6e…`, release
`dcd8511e…`): `cdp-media-query` **6/6 lima run berturut**;
late-listener probe **10/10 seen**; gate 13/13; negctl 3/13
{1,7,12}; M153 44/44; M161 10/10. Battery/regresi/raw/Gate 3/
jscompat/lib ulang penuh di §6 (fix-run, log
`~/workspace/m163-logs/fix/`).

### §4.10 FIX ROUND 2 — `yield_now` bukan batas paket; flush stash butuh jeda waktu nyata (DIPERBAIKI, root-caused)

Temuan verifikasi parent pada binary fix round 1 (debug
`e5b04f6e…`): `cdp-media-query.mjs` **4/5** — run ke-5 gagal
dengan mode yang SAMA (`Page.loadEventFired` tidak tiba dalam
wait 5 dtk, 0 baris PASS), sementara batch builder 5/5 dan
late-listener probe parent 10/10 seen. Binary pertama 4/9,
M162 8/8. Jadi round 1 menurunkan laju gagal (~44% → ~10-15%)
tapi TIDAK menghilangkannya: flake ~15% di regresi 230 script
bukan angka yang bisa diterima.

Root cause round 1: branch `yield_now` di outer loop
(`server.rs` ~6796) hanya memisahkan flush `pending_trio` dari
pengiriman respons sejauh SATU yield executor — batas task,
BUKAN batas paket. Di loopback, kernel masih menggabungkan dua
`send` yang berjarak mikrodetik ke dalam satu segmen TCP, dan
socket klien menyerahkan keduanya dalam satu event `data`,
sehingga parser `ws` meng-emit respons + event secara sinkron
dan klien yang memasang listener sesudah promise navigate
resolve tetap kelewatan eventnya. `TCP_NODELAY` SUDAH aktif di
semua stream yang diterima (`server.rs:506`, M91) dan TIDAK
membantu: ia hanya menghentikan Nagle menggabungkan write,
ia tidak bisa menghentikan event loop klien membaca dua segmen
yang sudah tiba dalam satu giliran. Hanya jeda waktu nyata yang
menjamin loop klien menjalankan callback `data` respons (dan
microtask yang memasang listener) sebelum segmen event tiba.

Perbaikan (server.rs saja, desain `pending_trio` tidak berubah):

- Field baru `Connection.pending_trio_due:
  Option<tokio::time::Instant>` — deadline flush stash.
- Branch flush outer loop tidak lagi `yield_now`, melainkan
  `tokio::time::sleep_until(due)`: stash dikirim 5 ms SESUDAH
  respons terkirim. 5 ms ≈ 100× waktu transmit loopback dan
  tidak terlihat klien nyata (lifecycle wait berorde detik).
- Deadline di-arm di message arm outer loop SESUDAH respons
  terkirim (bukan saat stash terisi — navigate lambat akan
  membuat deadline kedaluwarsa di tengah wait). Deadline
  DISIMPAN, bukan dihitung ulang tiap iterasi, jadi branch lain
  yang lebih dulu fire tidak bisa me-reset-nya.
- Tanpa deadline (stash terisi tanpa respons, mis. jalur
  shutdown): flush sekaligus, seperti round 1.
- `loadComplete` TIDAK dipindah: tetap menumpang `extra` batch
  command (Defect B).

Bukti perbaikan (binary fix2, debug `34a5eb94…`, release
`a8871d63…`): `cdp-media-query` **6/6 sepuluh run berturut**
(`fix2-media-query-run1..10.log`); late-listener probe
**20/20 seen** (script temp, sudah dihapus); gate 13/13;
negctl 3/13 {1,7,12}; M153 44/44; M161 10/10; battery
1841/1861/1841/66, TND 103/47 identik, fuzz 2000/2000
(slowest 13.098 µs), M11 ✓✓, cross-check 5712
(`fix2/battery-*.log`).

**Verdict fix round 2: TIDAK CUKUP — delay 5 ms pada SELURUH
trio memecahkan promptness event konteks.** Regresi fix2:
**227/230 efektif** — tiga script gagal DUA kali (full run +
resume): `playwright-early-dcl`, `playwright-history-js`,
`playwright-location-href`. Mekanisme: Playwright mengganti
world context-nya saat navigasi dan menunggu
`executionContextDestroyed`/`Created` sebelum `evaluate`
berikutnya (komentar arm itu sendiri, `server.rs:6059`); trio
yang tertunda 5 ms membuat command berikutnya keluar dengan
context id basi → `Execution context was destroyed`. Pelajaran:
`LoadFired` boleh tertunda (konsumennya listener yang dipasang
sesudah navigate), `InfoChanged`/`ContextsRecreated` TIDAK
boleh (konsumennya handler pesan persisten klien, yang jalan
SELAMA burst). Inilah yang memaksa round 2b (§4.11). Raw /
Gate 3 / jscompat / lib / matrix / CDP tidak diulang pada
fix2 — diulang penuh pada binary 2b, yang berlaku.

### §4.11 FIX ROUND 2b — trio DIPISAH menurut urgensi (DIPERBAIKI, root-caused)

Perbaikan (server.rs saja): helper baru `stash_trio`
(`server.rs` ~2377) memisah trio — `LoadFired` tetap ke
`pending_trio` (flush tertunda 5 ms, mekanisme round 2 tidak
berubah); `InfoChanged`/`ContextsRecreated` ke
`pending_prompt: Vec<String>` baru, yang di-flush oleh branch
`yield_now` di outer loop TANPA delay (jalur pengiriman round 1,
yang lolos regresi 230/230). Rasional (di kode + di sini):
event konteks dikonsumsi handler pesan persisten klien yang
jalan selama burst, sedangkan `loadEventFired` dikonsumsi
listener yang dipasang di microtask, yang baru jalan sesudah
burst — jadi hanya `LoadFired` yang butuh jeda paket.

**Jebakan verifikasi (dicatat agar tidak terulang):**
`playwright-history-js.mjs` memakai binary RELEASE
(`../../../../target/release/veyra`), bukan debug — begitu pula
8 script lain (`playwright-history`, `playwright-indexeddb`,
`playwright-intercept`, `playwright-selection`,
`cdp-history-js`, `cdp-history`, `cdp-indexeddb`,
`cdp-selection`). Run awal parent pada "2b" gagal 0/8
(history-js 0/3 + 0/5) — TAPI binary release yang terpasang
masih fix2 (`a8871d63…`, delay seluruh trio); perbandingan
"M162" 0/3 yang sama juga memakai release fix2 itu, jadi
bukan bukti apa-apa. Sesudah release 2b di-build
(`469149ec…`), history-js **5/5**, plus `playwright-history`,
`cdp-history-js`, `cdp-history` lolos. Aturan: SETIAP
pergantian binary WAJIB membangun debug DAN release, dan
verifikasi sha KEDUANYA sebelum gate.

Bukti perbaikan (binary fix2b, debug `65fc9d2c…`, release
`469149ec…`; log `~/workspace/m163-logs/fix2b/`): targeted —
`cdp-media-query` **6/6 sepuluh run** (run 1–5 + 6–10),
late-listener probe **20/20 seen** (script temp, sudah
dihapus), `playwright-early-dcl` **3/3**,
`playwright-location-href` **3/3**, `playwright-history-js`
**5/5** (release), gate 13/13, negctl 3/13 {1,7,12}, M153
44/44, M161 10/10. Battery/regresi/raw/Gate 3/jscompat/lib
ulang penuh di §2 ("Fix round 2b") — SEMUA HIJAU, ini binary
yang berlaku.

## §5. Follow-ups (not here)

- BiDi `accessibility` locator (chain item 8 — spec semantics
  masih unpinned; milestone terpisah).
- `nodesUpdated` untuk node yang di-request via `getChildAXNodes`
  dengan limit `depth` (partial subtree — recorded set hanya
  mencakup apa yang dibawa respons; benar by construction,
  belum di-pin gate).
- Biaya AX-tree di halaman sangat besar (satu build per load untuk
  `loadComplete` + satu per mutating command saat enabled — ukur
  dulu sebelum optimasi; path goto Wikipedia adalah probe-nya).
- Limit `focused` / live-value M153 (§5.1 eval itu) tidak disentuh
  milestone ini.
- **`ChildNode.remove()` tidak ada** — gap DOM pre-existing yang
  ditemukan gate (§3, check 11 memakai `parent.removeChild`).
  Follow-up terpisah (binding `remove()` + gate).
- **Fallback `loader_id_for`** (§4.8): ganti fallback agar tidak
  bisa bertabrakan dengan id mint-an (mis. prefix berbeda), atau
  simpan loader awal tab saat dibuat.
- **Re-check TND extraction** di `watchdog-run.sh`: pola ketat M162
  (`^    [a-zA-Z_][a-zA-Z0-9_:]*$`) tidak men-strip ` ...` dari
  format `test <nama> ... FAILED` — samakan dengan pola §4.7 bila
  watchdog dipakai lagi.

## §6. Files and logs

- Plan: `~/workspace/veyra/docs/M163_PLAN.md`
- Eval ini: `~/workspace/veyra/docs/AX_EVENTS_EVALUATION.md`
  (§§0–6 builder; §7 parent)
- Gate: `~/workspace/veyra/crates/veyra-devtools/tests/client/playwright-ax-events.mjs`
- Kode: `crates/veyra-js/src/runtime.rs`
  (`ax_drain_mutation_count`), `crates/veyra-engine-api/src/ax.rs`
  (D1 + `ax_mutation_count`), `crates/veyra-engine-api/src/lib.rs`
  (`mint_loader_id` pub), `crates/veyra-devtools/src/actor.rs`
  (`AxMutationCount`, mint dari engine), `crates/veyra-devtools/src/server.rs`
  (`ax_requested`, `ax_nodes_updated`, `ax_load_complete`,
  `pending_ax_load`, `with_session_id` skip-if-present, drain
  post-reply, bungkus evaluate)
- Logs `~/workspace/m163-logs/`: `binary-shas.txt`,
  `build-debug-clean2.log`, `build-release-clean2.log`,
  `gate-ax-events-run8.log/.err`, `gate-ax-events-run9.log/.err`
  (13/13), `gate-ax-events-run7.log/.err` (12/13 pra-bungkus),
  `gate-ax-events-run6.log/.err` (12/13 pra-fix loader),
  `gate-ax-events-negctl.log/.err` (3/13),
  `m153-on-m163-clean.log` (44/44), `m161-on-m163-clean.log`
  (10/10), `battery-default.log`, `battery-realtext.log`,
  `battery-nodefault.log`, `battery-stub.log`,
  `battery-true-nodefault.log`, `tnd-failures.txt`,
  `fuzz.log` (2000/2000), `battery-m11-style.log`,
  `battery-m11-geometry.log`, `battery-progress.txt`,
  `run-regressions.out` (228/230 as-run),
  `reg-flake-metrics-rerun.log`, `reg-flake-rawnav-rerun.log`,
  `run-raw.out` (17/17), `run-gate3.out` (23/23),
  `parent-jscompat-bidi.log`, `parent-jscompat-cdp.log`,
  `parent-jscompat-both.log`, `jscompat-driver.out`,
  `lib.log` (309/309), `matrix-check.log` (189),
  `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh`, `run-jscompat.sh` (+ resume scripts),
  `repro-*.log/.err`, `diag-*.log/.err` (penyelidikan Defect A–C;
  script diag-nya sudah dihapus dari `tests/client/`).
- Fix round (§4.9): kode HANYA `crates/veyra-devtools/src/server.rs`
  (`Connection.pending_trio`, `await_with_live_events` tanpa
  `deferred`, flush `yield_now` di `run_connection`); log
  `~/workspace/m163-logs/fix/`: `fix-media-query-run1..5.log/.err`
  (6/6 × 5), `fix-gate-ax-events.log/.err` (13/13),
  `fix-gate-ax-events-negctl.log/.err` (3/13),
  `fix-m153.log` (44/44), `fix-m161.log` (10/10),
  `battery-*.log` + `battery-progress.txt` + `fix-tnd-failures.txt`,
  `run-regressions.out` (230/230), `run-raw.out` (17/17),
  `run-gate3.out` (23/23), `parent-jscompat-*.log` (80/0/0 +
  80/0/0 + 6/6), `lib.log` (309/309), `matrix-check.log` (189),
  `cdp-count.txt` (92/16), `binary-shas.txt` (debug `e5b04f6e…`,
  release `dcd8511e…`), driver `run-*-fix.sh` (+
  `run-battery-resume-fix.sh`, `run-regressions-resume-fix.sh`),
  `count-cdp-fix.py`. Binary fix menimpa
  `m163-logs/veyra-debug-m163` + `veyra-release-m163`.
- Fix round 2 (§4.10): kode HANYA `crates/veyra-devtools/src/server.rs`
  (`Connection.pending_trio_due`, flush `sleep_until(due)` 5 ms);
  log `~/workspace/m163-logs/fix2/`: `fix2-media-query-run1..10.log/.err`
  (6/6 × 10), `fix2-gate-ax-events.log/.err` (13/13),
  `fix2-gate-ax-events-negctl.log/.err` (3/13), `fix2-m153.log`
  (44/44), `fix2-m161.log` (10/10), `battery-*.log` +
  `battery-progress.txt` + `fix2-tnd-failures.txt`,
  `run-regressions.out` as-run + `run-regressions-resume.out`
  (227/230 efektif — 3 gagal ganda), `binary-shas.txt`
  (debug `34a5eb94…`, release `a8871d63…`), driver
  `run-*-fix2.sh` (+ resume scripts). Binary fix2 menimpa
  `m163-logs/veyra-debug-m163` + `veyra-release-m163`.
- Fix round 2b (§4.11, BINARY YANG BERLAKU): kode HANYA
  `crates/veyra-devtools/src/server.rs` (helper `stash_trio`,
  `Connection.pending_prompt`, flush `yield_now` tanpa delay
  untuk `InfoChanged`/`ContextsRecreated`, `LoadFired` tetap
  `pending_trio` 5 ms); log `~/workspace/m163-logs/fix2b/`:
  `2b-media-query-run1..10.log/.err` (6/6 × 10),
  `2b-early-dcl-run1..3.log/.err` (3/3),
  `2b-location-href-run1..3.log/.err` (3/3),
  `2b-history-rel-run1..5.log/.err` (5/5, release),
  `2b-history-2b-run1..5.log/.err` + `2b-history-m162-run1..3.log/.err`
  (0/8 — ARTEFAK release fix2, lihat §4.11, bukan hasil 2b),
  `2b-playwright-history.log/.err`, `2b-cdp-history-js.log/.err`,
  `2b-cdp-history.log/.err`, `2b-gate-ax-events.log/.err` (13/13),
  `2b-gate-ax-events-negctl.log/.err` (3/13), `2b-m153.log`
  (44/44), `2b-m161.log` (10/10), `battery-*.log` +
  `battery-progress.txt` + `2b-tnd-failures.txt`, `fuzz.log`
  (2000/2000, slowest 13.771 µs), `battery-m11-*.log`,
  `reg-*.log` (230) + `regressions-driver.out/.err` (driver
  mati kena restart sebelum tally) +
  `regressions-resume-driver.out` (**pass=230 fail=0**),
  `raw-driver.out` (17/17), `gate3-driver.out` (23/23),
  `parent-jscompat-*.log` (80/0/0 + 80/0/0 + 6/6),
  `lib.log` (457, semua target veyra-engine-api),
  `lib-veyra-js.log` (309/309), `matrix-check.log` (189),
  `cdp-count.txt` (92/16) + `count-cdp-fix2b.py`,
  `build-release.log`, driver `run-*.sh` (+ resume scripts).
  Binary 2b (debug `65fc9d2c…`, release `469149ec…`) menimpa
  `m163-logs/veyra-debug-m163` + `veyra-release-m163`; shas di
  `m163-logs/fix/binary-shas.txt` (baris fix2b).

## §7. Verifikasi parent — verdict PASS (binary fix 2b)

Binary yang berlaku: fix 2b — debug
`65fc9d2c83fbe731913cf7aaf7029e22b7a81c7d19320ff37db4d9e99331e37a`,
release
`469149ecaae7e0ebf1fa4489ede1ecf816ff64fd6cfccec9316d451ef19864b9`.
Semua angka di bawah diukur parent sendiri (build, gate, dan tally
dari log mentah); angka builder hanya dipakai sebagai pembanding
dan diverifikasi ulang.

### §7.1 Fase verifikasi (parent, log `~/workspace/m163-logs-v3/`)

1. **Shas**: `touch crates/veyra-devtools/src/server.rs` →
   rebuild debug + release; debug `65fc9d2c…` **MATCH**,
   release `469149ec…` **MATCH** (`parent-shas.txt`).
2. **Gate** `playwright-ax-events.mjs`: **13/13** (`{"ok":true,
   "passed":13,"failed":[]}`), 0 baris FAIL.
3. **Negctl** (baseline M162, debug `15cf8317…`):
   **3/13** — PASS persis {1, 7, 12} (`.err`; summary JSON
   `passed:0/failed:["harness"]` adalah artefak harness-timeout,
   preseden M162/M163). Set gagal {2,3,4,5,6,8,9,10,11,13}.
4. **M153** gate: **44/44**.
5. **M161** gate: **10/10**.
6. **Regresi yang memicu fix round** — `cdp-media-query.mjs`
   parent sendiri: **6/6 × 10 run berturut** (10 file log).
   Late-listener probe parent (script temp, dihapus sesudah
   pakai, preseden round 1): **20/20 seen**.
7. **Tiga script yang dipecahkan round 2** (parent, 3× tiap
   script): `playwright-early-dcl` 3/3, `playwright-location-href`
   3/3, `playwright-history-js` 3/3 (release binary — sha
   release diverifikasi 2b SEBELUM gate, jebakan §4.11).
8. **Battery** (tally parent dari log mentah fix 2b
   `~/workspace/m163-logs/fix2b/`): default **1841/0**,
   realtext **1861/0**, nodefault **1841/0**, stub **66/0**,
   TND **103/47** (failed set byte-identik dengan kanonik
   `m160-logs-v/tnd-expected-failures.txt`, pola §4.7),
   fuzz **2000/2000, 0 panic, slowest 13.771 µs**, M11
   style+geometry ✓, cross-check **5712**.
9. **Regresi**: **230/230 efektif** (driver parent dari sesi
   live, `parent-regressions.out` `pass=230 fail=0 skipped=172`;
   watchdog tally independen 230/230). Satu flake di pass
   pertama — `playwright-probe` timeout goto Wikipedia 10 dtk
   (flake lingkungan yang dikenal) — lolos di resume; bukan
   kegagalan kedua, bukan regresi.
10. **Raw 17/17, Gate 3 23/23, jscompat 80/0/0 (BiDi) +
    80/0/0 (CDP) + 6/6 (both), lib 309/309** (binary debug
    DAN release di-restore + sha dicek sesudah `cargo test`),
    **matrix 189 agree, CDP 92 metode / 16 domain**
    (109 − 17 = 92; region `ax_nodes_updated`..`event_texts`).

### §7.2 Adjudikasi

- **Defect A (revisi D2) — DIKONFIRMASI.** Desain plan (root
  dibawa aktor `LoadFired`) memecah burst navigasi dan memicu
  "Execution context was destroyed" — bisect builder membuktikan
  delay-nya sendiri yang jadi pemicu (sleep murni 100 ms
  mengembalikan flake). Bentuk yang dikirim (`LoadFired` tanpa
  payload; root diambil post-step via `ax_get_root_node`) benar.
  Tradeoff-nya (root diambil sesudah reply ditentukan) dapat
  diterima dan terdokumentasi.
- **Defect B (loadComplete satu command telat) — DIKONFIRMASI,
  dan fix-nya yang menimbulkan regresi.** Drain post-reply
  asli memperbaiki AX tapi memecahkan urutan pengiriman
  load-event (regresi `cdp-media-query`: original 4/9, M162 8/8).
  Round 1 **tidak cukup** (parent 4/5 — `yield_now` batas task,
  bukan batas paket). Round 2 memperbaiki media-query (10/10)
  tapi **memecahkan promptness event konteks** (227/230 — tiga
  gagal ganda). Round 2b memisah trio menurut urgensi
  (`LoadFired` 5 ms; `InfoChanged`/`ContextsRecreated`
  `yield_now` tanpa delay) — **semua sumbu hijau**: media-query
  10/10, probe 20/20, tiga script round-2 3/3, regresi
  230/230. Regresi DITUTUP.
- **Defect C (tiga counter `loader-N`) — BUG PRE-EXISTING
  ASLI, diperbaiki dalam scope M163.** Bukti: negctl check 13
  (setContent timeout) pada binary M162. Satu counter engine
  (`mint_loader_id` pub) adalah perbaikan yang benar, bukan
  scope creep — tanpa itu gate check 13 tidak bisa lolos.
- **Fix routing `with_session_id`** (skip stamping bila teks
  sudah membawa `sessionId`) — bug nyata yang diperbaiki
  sambil jalan; benar.
- **Check 4 vs plan**: root nodeId `"1"` di kedua dokumen
  karena `DomRegistry::clear()` mereset `next_id=1` — D1
  menjamin stabilitas DALAM satu dokumen, bukan lintas
  dokumen. Catatan §4.5 berdiri.
- **Delay 5 ms `LoadFired`**: deviasi yang disengaja dan
  terukur dari pengiriman instan Chrome — tidak terlihat
  klien nyata (lifecycle wait berorde detik), terdokumentasi
  di kode + §4.10. Alternatif `TCP_NODELAY` dianalisis dan
  DITOLAK dengan alasan (sudah aktif sejak M91; tidak bisa
  menghentikan event loop klien membaca dua segmen yang sudah
  tiba dalam satu giliran). `loadComplete` tetap menumpang
  batch command yang sama (Defect B) — hanya pengiriman
  wire-nya yang tertunda 5 ms.
- **Jebakan 9 script release-binary** (§4.11): parent
  memverifikasi sha debug DAN release sebelum gate; watchdog
  me-restore keduanya sesudah lib. Aturan ini sekarang
  terdokumentasi di eval dan harus dipegang milestone
  berikutnya.

### §7.3 Sisa (follow-up, bukan blocker)

`ChildNode.remove()` belum ada (ditemukan gate check 11);
fallback `loader_id_for` bisa bertabrakan dengan id mint-an
(§4.8); pola ekstraksi TND di `watchdog-run.sh` (§4.7);
`nodesUpdated` untuk `getChildAXNodes` depth-limited belum
di-pin gate; biaya AX-tree di halaman sangat besar belum
diukur (Wikipedia goto adalah probe-nya).

### §7.4 Verdict

**PASS.** M163 DONE pada binary fix 2b. CDP 92 metode / 16
domain (tidak bertambah — M163 hanya menambah dua event);
matrix 189 fitur agree; jscompat 80/0/0 kedua jalur, 0
deferred; regresi 230/230; battery 1841/1861/1841/66, TND
103/47, fuzz 2000/2000.
