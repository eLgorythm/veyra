# M226 Plan — showOpenFilePicker + cancel event
Baseline M225 battery 2099/2121/2099 regression 400/402 TND exact M11.
Scope: window.showOpenFilePicker(options) returning FileSystemFileHandle[]
via existing file-chooser interception (CDP Page.fileChooserOpened /
BiDi input.fileDialogOpened), handle getFile() -> File, name/kind,
AbortError on cancel, input cancel event when chooser dismissed,
multiple/types options honored honestly.
Gate 8 CDP+BiDi, negctl M225. Full suites, dashboard live, no commit.
