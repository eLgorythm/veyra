# M231 Plan — IDBDatabase lifecycle
Baseline M230 battery 2105/2127/2105 regression 411/412.
Scope: versionchange event on open connections when upgrade/delete
requested elsewhere, blocked event, close event, error/abort bubbling
to database, onversionchange/onclose handlers.
Gate 8 CDP+BiDi negctl M230. Full suites dashboard live no commit.
