# M227 Plan — dialog completion
Baseline M226 battery 2099/2121/2099 regression 402/404 TND exact M11.
Scope: :modal selector, focus trap (Tab/Shift+Tab cycle inside topmost
modal), inert background (hit-test + focus), close event async task,
cancel async if spec, nested modal stack order.
Gate 8 CDP+BiDi negctl M226. Full suites dashboard live no commit.
