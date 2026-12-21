# M222 Plan — dialog showModal
Queue #61. Gate READY, baseline M221 (battery 2097/2119/2097, regression
392/394, jscompat 149+149+6, matrix 221/136, TND 104/47 exact, M11 unmoved).
Scope: HTMLDialogElement show()/showModal()/close(returnValue), open/returnValue
props, top-layer rendering above page content, ::backdrop paint, Esc ->
cancel event -> close, form method=dialog, focus into dialog on open,
InvalidStateError on double showModal / show on modal, close event.
Gate 8 checks Playwright CDP + Puppeteer BiDi, negctl vs M221 binary fails most.
No fake APIs; dashboard live; builder no commit; full battery/regressions/raw/
Gate3/jscompat/matrix.
