# M186 Plan — cloneNode/append/prepend bundle
Finding (Testing re-run 7): cloneNode, ParentNode.append/prepend
absent total. Scope: implement cloneNode(deep) with spec
semantics (attributes, children deep copy, no listener copy),
append/prepend (nodes + strings), twin gates both drivers,
negctl vs M185 binary (~/workspace/m186-logs/veyra-debug-m185),
standard 11-phase driver ~/workspace/m186-logs/, eval
docs/CLONENODE_EVALUATION.md §§3-6 builder §7 parent, dashboard
live-update, never commit, never builder-tally-verified.
document.write Tier 2 parked, M79/Bab IV excluded.
