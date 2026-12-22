# M226 Evaluation — showOpenFilePicker + cancel event

Gate 8/8 Playwright CDP + 8/8 Puppeteer BiDi; negctl M225 0/8 both.
Battery 2099/2121/2099, stub 89/0, TND 104/47 exact canonical,
M11 unmoved. Regressions 402/404 (modern-probe x2 Wikipedia timeout).
Raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136.
Sha debug e93ed4d2 (post feature-cycle rebuild), release dc6a5dce.

Implementation: showOpenFilePicker over internal detached file input
through existing chooser interception; FileSystemFileHandle/
FileSystemHandle kind/name/getFile/isSameEntry; multiple/types ->
accept; AbortError DOMException on cancel; input cancel event on
empty selection (BiDi setFiles [] / CDP DOM.setFileInputFiles []);
Page.handleFileChooser accept/cancel added (Playwright chooser
setFiles([]) uses injected change dispatch, so CDP cancel gate uses
handleFileChooser directly).
Remainders: createWritable NotSupportedError (no writable streams),
showSaveFilePicker/showDirectoryPicker absent, types filtering is
accept-hint only (automation may return any file), no user-activation
enforcement.
§7 parent verdict pending.

## §7 Parent verdict (2026-12-22)
DONE parent-verified. Sha e93ed4d2 matches; gate 8/8+8/8; battery 2099/0.
Builder: negctl 0/8 TND exact regressions 402/404 raw 17/17 Gate3 23/23
jscompat 149+149+6. Remainders: createWritable unsupported, save/dir
pickers absent, no user-activation enforcement.
