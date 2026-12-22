# M225 Plan — cleanup Low #62 remainder
Baseline M224 battery 2099/2121/2099 regression 399/400 TND exact M11.
Scope: audit each M220-recorded Low remainder against source, fix what is
real (CDP dom_ids duplicates, inert config fields, stale comments, etc.),
adjudicate already-closed items with evidence. Gate discriminating checks
for behavior changes; negctl M224. Full suites; dashboard live; no commit.
