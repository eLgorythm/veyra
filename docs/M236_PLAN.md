# M236 Plan — Selection/Range Tier 1
Source: Mas Bro research 2026-12-24 (official sources). Baseline M235
battery 2116 regression 421/422.
Prereq: audit ALL internal mutation paths (parser, innerHTML, editing,
Range ops) — every path through central mutation primitive or fixed.
Scope: live-range registry Vec<Weak<Range>> in Document + 5 hooks
(insert count, pre-remove, replace-data, split-text, normalize);
UTF-16 boundary points; Range setters/queries + spec exceptions;
clone/extract/delete/insertNode; Selection single-range (addRange no
clone, silent abort if occupied), anchor/focus from range+direction,
selectionchange coalesced, weak Range->Selection back-ref, selectstart;
text control selectionStart/End/setSelectionRange (verify HTML Std);
select-all, shift+arrow, basic contenteditable caret.
Out: surroundContents, modify, precise rects, StaticRange,
shadow-DOM selection, multi-range (never).
Gate 8 CDP+BiDi negctl M235 + WPT-style mutation checks in gate.
Full suites, dashboard live, no commit.
