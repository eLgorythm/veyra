# M229 Evaluation — showSaveFilePicker + showDirectoryPicker

Baseline M228: battery 2101/2123/2101, regressions 406/408,
TND 104/47 (known M227 rename delta), M11 unmoved.

## Scope delivered

- `showSaveFilePicker({suggestedName, types})` over the
  existing chooser interception; handle name is the chosen
  file's name.
- `FileSystemFileHandle.createWritable({keepExistingData})`
  → `FileSystemWritableFileStream` with `write` (string /
  Blob / ArrayBuffer / view / `{type:'write'|'seek'|
  'truncate'}`), `seek`, `truncate`, `close` (writes the
  real file), `abort`, `getWriter`. Also works on
  open-picker handles that came from disk.
- `showDirectoryPicker()` → `FileSystemDirectoryHandle`
  with `entries`/`keys`/`values` async iterables (live
  disk listing, sorted), `getFileHandle` /
  `getDirectoryHandle` (`{create}`), `removeEntry`
  (`{recursive}`), `resolve`, `isSameEntry`,
  `queryPermission`/`requestPermission` (`granted` — the
  chooser accept is the grant).
- `AbortError` (real `DOMException`) on dismissal for both
  pickers; `NotFoundError` / `TypeMismatchError` on
  directory lookups.
- Handle paths never reach page JS: native helpers are
  closure captures of the glue factory, paths live in a
  closure-private `WeakMap`; `SelectedFile.path` /
  `BlobData.path` carry the automation-chosen path
  internally only.

## Findings fixed on the way

- `input.webkitdirectory` IDL reflection was missing —
  Playwright refused directory `setFiles` outright. Added
  (same shape as `multiple`).
- Directory paths in `read_selected_files` (CDP
  `DOM.setFileInputFiles`, BiDi `input.setFiles`,
  `Page.handleFileChooser`) now expand recursively
  (sorted, symlinks not followed into directories), each
  file keeping its real path; the directory-picker glue
  reconstructs the root as the files' common prefix.
- Utility-world listeners never received file-input
  events: Playwright's directory upload waits on an
  `input` promise registered from the utility realm,
  while the selection dispatch ran in the document realm
  only — `setFiles(dir)` hung to timeout. `set_files_on_node`
  now replays `input`/`change`/`cancel` into sandbox
  realms via `dispatch_event_isolated` (merged main
  listeners suppressed, so nothing double-fires; detached
  picker inputs dispatch where a listener is registered).

## Gate

- `playwright-save-dir-picker.mjs` 8/8 CDP;
  `puppeteer-save-dir-picker-bidi.mjs` 8/8 BiDi;
  negative control (M228 binary) 0/8 both.
- CDP save accept goes through `Page.handleFileChooser`
  in the gate: Playwright `connectOverCDP` treats the
  browser as not collocated and sends file paths as
  payloads, so `chooser.setFiles(path)` loses the path
  before it reaches the engine (directory paths stay
  paths, which is why the directory check uses plain
  `setFiles(dir)`). BiDi `chooser.accept([path])` keeps
  the path and proves the standard route.

## Honest remainders

- A save target must already exist for automation to name
  it (Playwright/Puppeteer stat the path client-side);
  there is no native save dialog in the shell yet.
- An empty directory expands to zero files and reads as
  a dismissal (`AbortError`).
- Directory root reconstruction is the common prefix of
  the expanded files: a chosen directory containing only
  `sub/file` reports root `sub`, not the chosen name.
- `createWritable` on a handle with no disk path (payload
  upload, JS-constructed `File`) throws
  `NotSupportedError`; writes are buffered and land on
  `close()` (no swap-file atomicity, no locking against
  a second writable).
- `input.dataset` is still absent (found via
  `suggestedName`; worked around with `setAttribute`) —
  separate gap, not this milestone.
- No user-activation enforcement (same as M226).

## Suites

- Battery: default **2101/0**, realtext **2122/1**
  (`m12_probe_layouts_stay_out_of_phases` timing flake,
  isolated rerun green — effective **2123**), nodefault
  **2101/0**, stub **89/0**, TND **104/47** with identity
  delta exactly the known M227 rename
  (`tab_traverses_focus` vs canonical
  `tab_dispatches_keydown_only`), fuzz 2000/0, M11
  style+geometry green.
- Regressions **409/410** raw (only
  `puppeteer-first-use-bidi` unused-cost timing flake,
  isolated rerun green — effective **410/410**; both
  modern-probe scripts passed this run). Raw **17/17**,
  Gate3 **23/23**, jscompat **149+149+6** (after default
  rebuild restored the debug sha the battery feature
  cycle had moved), capability matrix unchanged
  **221/136**.
- Sha: debug `40666581`, release `b764a91e`.

## §7 Parent verdict

(parent)

## §7 Parent verdict (2026-12-23)
DONE parent-verified. Sha 40666581; gate 8/8+8/8; battery 2101/0.
Builder negctl 0/8 regressions effective 410/410. Remainders: save
target must pre-exist for automation naming, empty dir = dismissal,
writable in-memory no atomic swap.
