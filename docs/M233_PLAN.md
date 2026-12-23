# M233 Plan — Element methods + document.cookie
Source audit M231 tier-1 #3+#6. Baseline M232 battery 2105 regression 416/416.
Scope: toggleAttribute, getAttributeNames, insertAdjacentHTML/Text/Element,
before/after/replaceChildren/replaceWith, compareDocumentPosition,
normalize, isEqualNode/isSameNode; document.cookie correct get/set
(merge, path attr not leaked, empty string initially).
Gate 8 CDP+BiDi negctl M232. Full suites dashboard live no commit.
