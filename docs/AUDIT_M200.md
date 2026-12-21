# AUDIT M200 — audit, gap closure & implementation completion

Baseline M199 `a159d65`. Metode: baca kode aktual 15 crate
(3 auditor paralel per grup + verifikasi parent-builder via
probe binary), dashboard 170 issue/46 Belum Ada, deviasi eval,
pin test. Parkir beralasan (keputusan El, bukan temuan):
document.write Tier 2, M79, Bab IV, fault isolation, DNS.
Dashboard terbukti basi di beberapa entri (ResizeObserver,
blob URL, BiDi setFiles, document.forms, ChildNode.remove,
TextEncoder, createDocumentFragment sudah ada) — entri basi
dibersihkan/diupdate di M200.

Status kolom: FIX-M200 = diperbaiki milestone ini;
ANTRE = antrean berprioritas sesudah M200; PARKIR = di atas.

## Critical (terkonfirmasi)

| ID | Temuan | File | Reproduksi / root cause | Fix | Status |
|---|---|---|---|---|---|
| A200-C1 | Domain cookie tak divalidasi: supercookie/injection lintas situs | veyra-net/cookies.rs:323 | evil.com set `Domain=victim.com`/`Domain=com` diterima; tak ada cek suffix host + public suffix | Tolak Domain bukan suffix host; tolak public suffix (satu label/TLD + daftar umum); __Host-/__Secure- + Secure-dari-http | FIX-M200 |
| A200-C2 | about:blank/srcdoc same-origin dengan siapa pun | veyra-js/frame_bindings.rs:54 | frame_same_origin true bila salah satu blank/srcdoc; sibling cross-origin baca contentDocument srcdoc victim | Origin warisan parent-chain (frame_origin yang sudah ada) | FIX-M200 |
| A200-C3 | JS tak bisa diinterupsi, while(true) bekukan engine; tanpa catch_unwind | veyra-js/runtime.rs:480 | Boa tanpa interrupt; arsitektur sinkron satu thread | Butuh interrupt Boa/isolasi proses = fault isolation PARKIR; risiko tercatat | PARKIR |

## High (terkonfirmasi)

| ID | Temuan | File | Inti | Status |
|---|---|---|---|---|
| A200-H1 | Set-Cookie HttpOnly bocor ke JS fetch/XHR | bindings.rs:7993, headers.rs:589, xhr_bindings.rs:1558 | getSetCookie/getAllResponseHeaders ekspos mentah | FIX-M200 |
| A200-H2 | sandbox iframe diabaikan total | engine-api/frames.rs:92 | token sandbox tak diparse | ANTRE-1 |
| A200-H3 | Tanpa CSP/XFO/HSTS/Referrer/Permissions-Policy | — | grep nol | ANTRE-1 |
| A200-H4 | Mixed content tak diblokir | loader/fetch/ws | https→http subresource jalan | ANTRE-1 |
| A200-H5 | SameSite tak ditegakkan; prefix cookie tak divalidasi | cookies.rs | CSRF + cookie tossing | FIX-M200 (prefix/Secure); SameSite ANTRE-1 |
| A200-H6 | Clipboard lintas-origin tanpa secure-context/permission | bindings.rs:12062 | origin B baca tulisan A | ANTRE-2 |
| A200-H7 | Antrian navigasi/reload tak terbatas, semua dieksekusi | form.rs, engine-api | 10k reload = 10k navigasi | ANTRE-2 |
| A200-H8 | Resource exhaustion tanpa cap (frame/worker/WS/IDB/blob/console/history) | banyak | loop buat objek → OOM | ANTRE-2 (grid/DOM cap FIX-M200) |
| A200-H9 | fetch integrity/keepalive pura-pura jalan | request_bindings.rs | hash salah tetap resolve | ANTRE-1 |
| A200-H10 | Tanpa Private Network Access | net/js | publik → loopback/LAN terkirim | ANTRE-1 |
| A200-H11 | Fetch/navigasi sinkron blokir engine, abort in-flight mati | bindings.rs:8898 | server lambat freeze 30 dtk | ANTRE-3 (arsitektur) |
| A200-H12 | CDP/BiDi tanpa auth/Origin/Host check, ID prediktabel | devtools/server.rs, bidi/server.rs | WS lokal lain/halaman web connect → evaluate+cookies; opt-in loopback menahan dari Critical | ANTRE-1 |
| A200-H13 | Page.createIsolatedWorld pura-pura isolated | devtools/server.rs:5718 | utility world = main world | ANTRE-2 |
| A200-H14 | Init script CDP global lintas konteks, hidup sesudah disconnect | server.rs:5650 | sesi A script jalan di konteks B | ANTRE-1 |
| A200-H15 | Console timer main-frame hilang; exception rebutan antar-protokol | actor.rs:2840 | diff per-command | ANTRE-2 |
| A200-H16 | Broadcast CDP cap 64, Lagged dibuang diam | server.rs:292 | burst event hilang → hang | ANTRE-2 |
| A200-H17 | Frame-tagged objectId tak divalidasi kepemilikan target | server.rs:2144 | sesi tab A evaluasi frame tab B | FIX-M200 bila murah, else ANTRE-1 |
| A200-H18 | Cap kedalaman DOM dilewati via subtree | veyra-dom/node.rs:750 | depth parent saja dicek | FIX-M200 |
| A200-H19 | Rekursi parser CSS tanpa batas | veyra-css/parser.rs, value/calc/selector | @media/calc/:not bersarang puluhan ribu | ANTRE-2 |
| A200-H20 | Specificity selector-list pakai max, bukan yang match | selector.rs:82, compiled.rs:104 | `p,#x{red} .c{blue}` merah menang salah | FIX-M200 |
| A200-H21 | ::before/::after bocor ke elemen asal | matching.rs, cascade.rs:88 | p::before mewarnai p | FIX-M200 (keluarkan dari cascade elemen) |
| A200-H22 | Sharing-cache key style ambigu | computed.rs:1024 | a="bc" vs ab="c" stream sama | FIX-M200 |
| A200-H23 | Selector matching backtracking kombinatorial | matching.rs:295 | div bersarang + selector panjang | ANTRE-3 |
| A200-H24 | Media `not` membalik unknown jadi true | media.rs:148 | not + unit em apply | FIX-M200 |
| A200-H25 | Shorthand tak me-reset; var() ekspansi terlalu dini | properties.rs:483 | border:1px style lama hidup; margin:var(--x) | ANTRE-2 |
| A200-H26 | Length terima unit sembarang + infinity | properties.rs:894 | width:10banana/1e999px | FIX-M200 |
| A200-H27 | min/max diabaikan saat size auto | layout.rs:240 | max-width+margin auto tak clamp | ANTRE-2 (risiko hash M11, ukur dulu) |
| A200-H28 | Margin negatif di-clamp 0 | layout.rs:96 | overlap layout mati | ANTRE-2 (hash M11) |
| A200-H29 | Grid span/line raksasa alokasi besar | grid.rs:54 | span 100000000 | FIX-M200 (cap) |
| A200-H30 | Absolute bottom height-auto salah; CB stale | layout.rs:943 | bottom:0 konten 50px salah tempat | ANTRE-2 |
| A200-H31 | Raster teks salah premultiply | paint/raster.rs:744 | teks terang antialias hilang | FIX-M200 |
| A200-H32 | Background repeat 1×1 loop miliaran | raster.rs:673 | rect 100k×100k | ANTRE-2 |
| A200-H33 | Nested opacity layer full-viewport berulang | raster.rs:548 | ribuan div opacity | ANTRE-2 |
| A200-H34 | Scroll layer raster sebesar konten | compositor/layer.rs:342 | konten 100k² OOM | ANTRE-2 |
| A200-H35 | URL IPv6/port/userinfo tak aman; host spasi diterima; fragment tak di-encode saat parse | core/url.rs | :99999 dibuang diam; http://exa mple lolos; href "#a b" mentah | FIX-M200 |
| A200-H36 | Self-closing raw-text + fragment context salah parse | html/tokenizer.rs:166 | script.innerHTML, title.innerHTML | ANTRE-2 |
| A200-H37 | select>script menelan option | tree_builder in_select | option jadi anak script | ANTRE-2 |
| A200-H38 | Headers iterable non-Array jatuh record → kosong | headers.rs:908 | new Headers(new Set([["a","1"]])) kosong (probe) | FIX-M200 |
| A200-H39 | document.images/links absen (forms ada) | collection_bindings | typeof undefined (probe) | FIX-M200 |

## Medium (terkonfirmasi, ringkas)

- A200-M1 Cache key URL saja: Vary/Authorization diabaikan (cache.rs) ANTRE-2.
- A200-M2 Blob URL lookup tanpa cek origin, ID prediktabel ANTRE-2.
- A200-M3 Oracle global cross-origin via trap has (frame_bindings.rs:397) FIX-M200 bila murah.
- A200-M4 Dispose/clear_data tak bersihkan clipboard+image cache ANTRE-2.
- A200-M5 Satu ResourceLoader global semua tab ANTRE-3.
- A200-M6 Cap keras patahkan halaman nyata (64 resource/5MB/32MB/script 1MB/redirect 5) ANTRE-2.
- A200-M7 WebSocket tanpa timeout/bounded channel/cookie ANTRE-2.
- A200-M8 Dokumen frame tanpa MIME/status gate ANTRE-2.
- A200-M9 Dua definisi isSecureContext divergen ANTRE-2.
- A200-M10 Error diabaikan jalur penting (header invalid, drain navigasi, layout) ANTRE-3.
- A200-M11 Tanpa kompresi HTTP (Accept-Encoding/gzip) ANTRE-2.
- A200-M12 Referer tak pernah dikirim; Origin hilang POST same-origin ANTRE-2.
- A200-M13 CDP accept-only enables tanpa event stream (Log/Audits/Performance) ANTRE-2.
- A200-M14 Stub CDP sukses diam (download behavior, bypass SW, focus emulation, waitForDebugger, worldName, disposeOnDetach, flatten) ANTRE-2: tolak nilai tak terhormati.
- A200-M15 BiDi session.new echo capabilities + sesi bocor dobel-new ANTRE-2.
- A200-M16 Filter konteks subscription BiDi tak ditegakkan ANTRE-2.
- A200-M17 Preload BiDi tolak user context buatan sendiri ANTRE-2.
- A200-M18 Realm id stabil lintas navigasi ANTRE-2.
- A200-M19 navigate wait divalidasi lalu diabaikan; tanpa cancellation ANTRE-3.
- A200-M20 Error navigasi CDP bukan errorText ANTRE-2.
- A200-M21 Satu engine thread head-of-line blocking (=C3) PARKIR.
- A200-M22 Docs basi README (M11), COMPATIBILITY (header M22, klaim CDP/BiDi lama), ROADMAP Phase 6, matrix header M194 FIX-M200.
- A200-M23 DOM mutasi tak atomik; viewBox case; replace_child same-node ANTRE-3.
- A200-M24 Detail parser HTML (textarea newline, NCR overflow, CRLF, script double-escape) ANTRE-3.
- A200-M25 Serialisasi CSS invalid (escape, function separator) ANTRE-3.
- A200-M26 Custom property/var() menyimpang (case, cycle, validasi) ANTRE-3.
- A200-M27 style media/disabled diabaikan; color-scheme stale ANTRE-3.
- A200-M28 Shadow/template/UA defaults rendering ANTRE-3.
- A200-M29 Paint order descendant + visibility child ANTRE-3.
- A200-M30 Cache font tak terbatas + reload font DB ANTRE-3.
- A200-M31 Layer compositor paint order/scroll anak ANTRE-3.
- A200-M32 Address host:port + data URL salah ANTRE-2.
- A200-M33 History tumbuh tanpa batas byte ANTRE-3.
- A200-M34 Timezone abaikan POSIX footer ANTRE-3.
- A200-M35 Canvas image_data/path/save tanpa budget ANTRE-3.
- A200-M36 Grid definite overlap dipindahkan ANTRE-3.
- A200-M37 Follow-up lama terkonfirmasi masih terbuka: IDBDatabase EventTarget, worker.onerror parent, dynamic style, visibilitychange, RO depth-rule, dynamic img/script/link loading, worker fetch, Error cause, transfer list worker, BroadcastChannel, execCommand, showModal, HTMLDataListElement.options, @container, range media, lab/oklch/color-mix, screencast. ANTRE sesuai prioritas fitur (protokol: sesudah gate).

## Low

Cookie path boundary, redirect https→http terlalu ketat
(keputusan sadar), CLI file tanpa cap, parse_http_date longgar,
CDP dom_ids ganda, params non-objek lolos, setDiscoverTargets
filter diabaikan, attach duplikat, origin "" hardcode, batas
pesan WS, script.createRealm non-standar, komentar basi kode,
pin deviasi tanpa indeks, preferred-width/dimension attr,
field config inert. ANTRE-3 kecuali komentar/docs FIX-M200.

## Incomplete tercatat (bukan cacat tersembunyi)

WebGL, WASM, RTL/bidi, service worker, HTTP/3/proxy, shadow
layout/paint penuh, iframe cross-origin penuh, Streams,
document.cookie, window.open, alert/confirm, matchMedia,
screen, persistence disk, Debugger CDP, emulation BiDi,
screencast. Fitur baru berhenti sampai gate protokol lolos.

## Dugaan (perlu reproduksi, bukan temuan)

RefCell reentrancy panic via getter jahat; stack overflow
walk DOM dalam; gzip tanpa diminta dari server nyata;
24 script diag dormant. Verifikasi: fuzz binding/DOM dalam.

## Gate

Awal M200: **BLOCKED** (Critical+High terbuka).
Sesudah fix batch M200 + suite: dinyatakan di eval §6 —
READY hanya bila Critical/High nol; bila High antre tersisa,
gate jujur **FIXING/BLOCKED** dengan antrean tercatat.
