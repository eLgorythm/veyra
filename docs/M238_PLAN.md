# M238 Plan — AbortSignal statics + {signal} option
Audit M231: addEventListener {signal} silently ignored (active wrong
behavior); statics absent. Baseline M237 battery 2131 regression 424/426.
Scope: AbortSignal.timeout(ms) (TimeoutError reason), AbortSignal.any
([...]) following first abort with reason, AbortSignal.abort(reason?),
signal.reason, throwIfAborted(); addEventListener {signal} removes
listener on abort (already-aborted signal: never added); audit other
{signal} consumers (fetch exists — verify; showOpenFilePicker etc.);
onabort handler if absent.
Gate 8 CDP+BiDi negctl M237. Full suites dashboard live no commit.
