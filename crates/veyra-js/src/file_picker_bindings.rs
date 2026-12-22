//! `showOpenFilePicker` + `FileSystemFileHandle` (M226): the
//! picker rides the existing file-chooser interception — an
//! internal detached `<input type=file>` is clicked, which
//! queues the same chooser request automation already
//! intercepts (CDP `Page.fileChooserOpened`, BiDi
//! `input.fileDialogOpened`). Accept resolves with handles
//! whose `getFile()` returns the selected `File`; dismissal
//! (empty selection via automation) fires `cancel` on the
//! input and rejects with `AbortError`. No fake handles: a
//! handle exists only over a real selected file.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, Source};

use crate::runtime::{boa_error_to_js, HostState, JsError};

const PICKER_JS: &str = r#"
(() => {
  class FileSystemHandle {
    constructor(kind, name) { this._kind = kind; this._name = name; }
    get kind() { return this._kind; }
    get name() { return this._name; }
    async isSameEntry(other) { return this === other; }
  }
  class FileSystemFileHandle extends FileSystemHandle {
    constructor(file) { super('file', file.name); this._file = file; }
    async getFile() { return this._file; }
    async createWritable() { throw new DOMException('createWritable is not supported', 'NotSupportedError'); }
  }
  globalThis.FileSystemHandle = FileSystemHandle;
  globalThis.FileSystemFileHandle = FileSystemFileHandle;
  globalThis.showOpenFilePicker = function showOpenFilePicker(options) {
    options = options || {};
    return new Promise((resolve, reject) => {
      const input = document.createElement('input');
      input.type = 'file';
      if (options.multiple) input.multiple = true;
      const accepts = [];
      if (Array.isArray(options.types)) {
        for (const t of options.types) {
          if (t && t.accept) {
            for (const mime of Object.keys(t.accept)) {
              accepts.push(mime);
              const exts = t.accept[mime];
              if (Array.isArray(exts)) for (const e of exts) accepts.push(e);
            }
          }
        }
      }
      if (accepts.length && !options.excludeAcceptAllOption) input.accept = accepts.join(',');
      else if (accepts.length) input.accept = accepts.join(',');
      let settled = false;
      input.addEventListener('change', () => {
        if (settled) return; settled = true;
        const files = Array.from(input.files || []);
        if (!files.length) { reject(new DOMException('The user aborted a request.', 'AbortError')); return; }
        resolve(files.map(f => new FileSystemFileHandle(f)));
      });
      input.addEventListener('cancel', () => {
        if (settled) return; settled = true;
        reject(new DOMException('The user aborted a request.', 'AbortError'));
      });
      input.click();
    });
  };
})();
"#;

pub(crate) fn install_file_picker(
    ctx: &mut Context,
    _state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    ctx.eval(Source::from_bytes(PICKER_JS))
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
