# M229 Plan — save/dir pickers
Baseline M228 battery 2101/2123/2101 regression 406/408.
Scope: showSaveFilePicker (suggestedName, createWritable write/close
to chosen path via chooser interception), showDirectoryPicker
(FileSystemDirectoryHandle entries/keys/values/getFileHandle),
AbortError cancel. Gate 8 CDP+BiDi negctl M228. Full suites.
