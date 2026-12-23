//! File System Access pickers (M226 `showOpenFilePicker`,
//! M229 `showSaveFilePicker` + `showDirectoryPicker` +
//! `createWritable`): the pickers ride the existing
//! file-chooser interception — an internal detached
//! `<input type=file>` is clicked, which queues the same
//! chooser request automation already intercepts (CDP
//! `Page.fileChooserOpened`, BiDi `input.fileDialogOpened`).
//! Accept resolves with handles over the real selected
//! paths; dismissal (empty selection via automation) fires
//! `cancel` on the input and rejects with `AbortError`.
//!
//! The on-disk path behind a handle never reaches page JS
//! as a string: native helpers are passed into the glue
//! factory as closure captures, and handle paths live in a
//! closure-private `WeakMap`. `createWritable` buffers in
//! JS and writes the real file on `close()`;
//! `showDirectoryPicker` sets `webkitdirectory` on the
//! internal input, automation expands the chosen directory
//! to its files (each keeping its real path), and the glue
//! reconstructs the root as their common prefix — entries
//! are then listed live from disk. Known automation-seam
//! limits: a save target must already exist for the
//! chooser accept to name it (Playwright/Puppeteer stat the
//! path client-side), and an empty directory expands to
//! zero files, which reads as a dismissal.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::JsFunction;
use boa_engine::{Context, JsValue as BoaValue, Source};

use crate::bindings::{js_str, native_fn, throw_named, type_error};
use crate::blob_bindings::{blob_of, make_array_buffer, typed_array_bytes};
use crate::runtime::{boa_error_to_js, HostState, JsError};

const PICKER_JS: &str = r#"
((pathOf, writeFile, readFile, listDir, statKind, createFile, createDir, removePath, joinPath) => {
  const paths = new WeakMap();
  const abortError = () => new DOMException('The user aborted a request.', 'AbortError');
  const checkName = (name) => {
    name = String(name);
    if (!name || name === '.' || name === '..' || name.includes('/') || name.includes('\\'))
      throw new TypeError('Name is not allowed.');
    return name;
  };
  const acceptsOf = (options) => {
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
    return accepts;
  };
  const pick = (setup) => new Promise((resolve, reject) => {
    const input = document.createElement('input');
    input.type = 'file';
    setup(input);
    let settled = false;
    input.addEventListener('change', () => {
      if (settled) return; settled = true;
      const files = Array.from(input.files || []);
      if (!files.length) { reject(abortError()); return; }
      resolve(files);
    });
    input.addEventListener('cancel', () => {
      if (settled) return; settled = true;
      reject(abortError());
    });
    input.click();
  });

  class FileSystemHandle {
    constructor(kind, name) { this._kind = kind; this._name = name; }
    get kind() { return this._kind; }
    get name() { return this._name; }
    async isSameEntry(other) {
      if (this === other) return true;
      const a = paths.get(this), b = other && paths.get(other);
      return !!a && a === b;
    }
    async queryPermission() { return 'granted'; }
    async requestPermission() { return 'granted'; }
  }

  class FileSystemWritableFileStream {
    constructor(handle, buffer) {
      this._handle = handle;
      this._buffer = buffer;
      this._position = 0;
      this._closed = false;
      this._locked = false;
    }
    get locked() { return this._locked; }
    _assertOpen() {
      if (this._closed) throw new DOMException('The stream is closed.', 'InvalidStateError');
    }
    async _bytes(data) {
      if (typeof data === 'string') return new TextEncoder().encode(data);
      if (data instanceof Blob) return new Uint8Array(await data.arrayBuffer());
      if (data instanceof ArrayBuffer) return new Uint8Array(data);
      if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
      throw new TypeError('Unsupported write data.');
    }
    async write(data) {
      this._assertOpen();
      if (data && typeof data === 'object' && !(data instanceof Blob) &&
          !(data instanceof ArrayBuffer) && !ArrayBuffer.isView(data) && 'type' in data) {
        if (data.type === 'seek') { await this.seek(data.position); return; }
        if (data.type === 'truncate') { await this.truncate(data.size); return; }
        if (data.type === 'write') {
          if (data.position !== undefined) await this.seek(data.position);
          data = data.data;
        } else throw new TypeError('Unknown write type.');
      }
      const bytes = await this._bytes(data);
      const end = this._position + bytes.length;
      if (end > this._buffer.length) {
        const next = new Uint8Array(end);
        next.set(this._buffer);
        this._buffer = next;
      }
      this._buffer.set(bytes, this._position);
      this._position = end;
    }
    async seek(position) {
      this._assertOpen();
      position = Number(position);
      if (!Number.isFinite(position) || position < 0)
        throw new DOMException('Invalid seek position.', 'InvalidStateError');
      this._position = Math.floor(position);
    }
    async truncate(size) {
      this._assertOpen();
      size = Math.floor(Number(size));
      if (!Number.isFinite(size) || size < 0)
        throw new DOMException('Invalid truncate size.', 'InvalidStateError');
      const next = new Uint8Array(size);
      next.set(this._buffer.subarray(0, Math.min(size, this._buffer.length)));
      this._buffer = next;
      if (this._position > size) this._position = size;
    }
    async close() {
      this._assertOpen();
      this._closed = true;
      const path = paths.get(this._handle);
      writeFile(path, this._buffer);
      this._handle._file = new File([this._buffer], this._handle.name,
        { lastModified: Date.now() });
    }
    async abort() { this._closed = true; this._buffer = new Uint8Array(0); }
    getWriter() {
      if (this._locked) throw new TypeError('Stream is locked.');
      this._locked = true;
      const stream = this;
      return {
        ready: Promise.resolve(),
        closed: Promise.resolve(),
        desiredSize: 1,
        write: (data) => stream.write(data),
        close: async () => { await stream.close(); stream._locked = false; },
        abort: async () => { await stream.abort(); stream._locked = false; },
        releaseLock: () => { stream._locked = false; },
      };
    }
  }

  class FileSystemFileHandle extends FileSystemHandle {
    constructor(file, path) {
      super('file', file ? file.name : path.split('/').pop());
      this._file = file || null;
      if (path) paths.set(this, path);
    }
    async getFile() {
      const path = paths.get(this);
      if (path) {
        const [name, type, lastModified, buffer] = readFile(path);
        this._file = new File([buffer], name, { type, lastModified });
        return this._file;
      }
      if (this._file) return this._file;
      throw new DOMException('No file behind this handle.', 'NotFoundError');
    }
    async createWritable(options) {
      const path = paths.get(this);
      if (!path)
        throw new DOMException('createWritable needs a file chosen from disk.', 'NotSupportedError');
      let buffer = new Uint8Array(0);
      if (options && options.keepExistingData) {
        const file = await this.getFile();
        buffer = new Uint8Array(await file.arrayBuffer());
      }
      return new FileSystemWritableFileStream(this, buffer);
    }
  }

  const asyncIterable = (items) => ({
    [Symbol.asyncIterator]() {
      let i = 0;
      return {
        next: async () => i < items.length
          ? { value: items[i++], done: false }
          : { value: undefined, done: true },
      };
    },
  });

  class FileSystemDirectoryHandle extends FileSystemHandle {
    constructor(name, path) {
      super('directory', name);
      paths.set(this, path);
    }
    _entries() {
      const dir = paths.get(this);
      return listDir(dir).map(([name, kind]) => {
        const child = joinPath(dir, name);
        const handle = kind === 'directory'
          ? new FileSystemDirectoryHandle(name, child)
          : new FileSystemFileHandle(null, child);
        return [name, handle];
      });
    }
    entries() { return asyncIterable(this._entries()); }
    keys() { return asyncIterable(this._entries().map(([name]) => name)); }
    values() { return asyncIterable(this._entries().map(([, handle]) => handle)); }
    async getFileHandle(name, options) {
      name = checkName(name);
      const child = joinPath(paths.get(this), name);
      const kind = statKind(child);
      if (kind === 'file') return new FileSystemFileHandle(null, child);
      if (kind === 'directory')
        throw new DOMException('A directory exists with that name.', 'TypeMismatchError');
      if (options && options.create) {
        createFile(child);
        return new FileSystemFileHandle(null, child);
      }
      throw new DOMException('File not found.', 'NotFoundError');
    }
    async getDirectoryHandle(name, options) {
      name = checkName(name);
      const child = joinPath(paths.get(this), name);
      const kind = statKind(child);
      if (kind === 'directory') return new FileSystemDirectoryHandle(name, child);
      if (kind === 'file')
        throw new DOMException('A file exists with that name.', 'TypeMismatchError');
      if (options && options.create) {
        createDir(child);
        return new FileSystemDirectoryHandle(name, child);
      }
      throw new DOMException('Directory not found.', 'NotFoundError');
    }
    async removeEntry(name, options) {
      name = checkName(name);
      removePath(joinPath(paths.get(this), name), !!(options && options.recursive));
    }
    async resolve(other) {
      const dir = paths.get(this);
      const target = other && paths.get(other);
      if (!dir || !target) return null;
      if (target === dir) return [];
      if (!target.startsWith(dir + '/')) return null;
      return target.slice(dir.length + 1).split('/');
    }
  }
  FileSystemDirectoryHandle.prototype[Symbol.asyncIterator] =
    FileSystemDirectoryHandle.prototype.entries;

  globalThis.FileSystemHandle = FileSystemHandle;
  globalThis.FileSystemFileHandle = FileSystemFileHandle;
  globalThis.FileSystemDirectoryHandle = FileSystemDirectoryHandle;
  globalThis.FileSystemWritableFileStream = FileSystemWritableFileStream;

  globalThis.showOpenFilePicker = function showOpenFilePicker(options) {
    options = options || {};
    return pick((input) => {
      if (options.multiple) input.multiple = true;
      const accepts = acceptsOf(options);
      if (accepts.length) input.accept = accepts.join(',');
    }).then((files) => files.map((f) => new FileSystemFileHandle(f, pathOf(f))));
  };

  globalThis.showSaveFilePicker = function showSaveFilePicker(options) {
    options = options || {};
    return pick((input) => {
      const accepts = acceptsOf(options);
      if (accepts.length) input.accept = accepts.join(',');
      if (options.suggestedName) input.setAttribute('data-suggested-name', String(options.suggestedName));
    }).then((files) => new FileSystemFileHandle(files[0], pathOf(files[0])));
  };

  globalThis.showDirectoryPicker = function showDirectoryPicker(options) {
    options = options || {};
    return pick((input) => { input.webkitdirectory = true; }).then((files) => {
      const filePaths = files.map((f) => pathOf(f)).filter(Boolean);
      if (!filePaths.length)
        throw new DOMException('Chosen directory has no readable files.', 'NotFoundError');
      const split = filePaths.map((p) => p.split('/'));
      let prefix = split[0].slice(0, -1);
      for (const parts of split.slice(1)) {
        const dir = parts.slice(0, -1);
        let i = 0;
        while (i < prefix.length && i < dir.length && prefix[i] === dir[i]) i++;
        prefix = prefix.slice(0, i);
      }
      const root = prefix.join('/') || '/';
      return new FileSystemDirectoryHandle(prefix[prefix.length - 1] || '/', root);
    });
  };
})
"#;

fn arg_path(args: &[BoaValue], ctx: &mut Context) -> Result<String, boa_engine::JsError> {
    Ok(args
        .first()
        .map(|v| v.to_string(ctx))
        .transpose()?
        .map(|s| s.to_std_string_lossy())
        .unwrap_or_default())
}

fn mime_guess(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "txt" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "text/xml",
        "csv" => "text/csv",
        "md" => "text/markdown",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        _ => "",
    }
}

pub(crate) fn install_file_picker(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let path_of = native_fn(ctx, "pathOf", 1, state, |_this, args, _state, _ctx| {
        match args.first().and_then(blob_of).and_then(|b| b.path) {
            Some(path) => Ok(js_str(&path)),
            None => Ok(BoaValue::null()),
        }
    });
    let write_file = native_fn(ctx, "writeFile", 2, state, |_this, args, _state, ctx| {
        let path = arg_path(args, ctx)?;
        let bytes = args
            .get(1)
            .and_then(|v| typed_array_bytes(v, ctx))
            .ok_or_else(|| type_error("writeFile needs a Uint8Array"))?;
        std::fs::write(&path, &bytes)
            .map_err(|e| throw_named(ctx, "NotAllowedError", &format!("{path}: {e}")))?;
        Ok(BoaValue::undefined())
    });
    let read_file = native_fn(ctx, "readFile", 1, state, |_this, args, _state, ctx| {
        let path = arg_path(args, ctx)?;
        let bytes = std::fs::read(&path)
            .map_err(|e| throw_named(ctx, "NotFoundError", &format!("{path}: {e}")))?;
        let name = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let last_modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0);
        let buffer = make_array_buffer(&bytes, ctx)?;
        let values = vec![
            js_str(&name),
            js_str(mime_guess(&name)),
            BoaValue::from(last_modified),
            buffer,
        ];
        Ok(BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
            values, ctx,
        )))
    });
    let list_dir = native_fn(ctx, "listDir", 1, state, |_this, args, _state, ctx| {
        let path = arg_path(args, ctx)?;
        let mut entries: Vec<(String, &'static str)> = Vec::new();
        let read = std::fs::read_dir(&path)
            .map_err(|e| throw_named(ctx, "NotFoundError", &format!("{path}: {e}")))?;
        for entry in read {
            let entry = entry
                .map_err(|e| throw_named(ctx, "NotFoundError", &format!("{path}: {e}")))?;
            let kind = match entry.file_type() {
                Ok(ft) if ft.is_dir() => "directory",
                Ok(ft) if ft.is_file() => "file",
                _ => continue,
            };
            entries.push((entry.file_name().to_string_lossy().into_owned(), kind));
        }
        entries.sort();
        let values: Vec<BoaValue> = entries
            .into_iter()
            .map(|(name, kind)| {
                BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
                    vec![js_str(&name), js_str(kind)],
                    ctx,
                ))
            })
            .collect();
        Ok(BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
            values, ctx,
        )))
    });
    let stat_kind = native_fn(ctx, "statKind", 1, state, |_this, args, _state, ctx| {
        let path = arg_path(args, ctx)?;
        Ok(match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => js_str("directory"),
            Ok(m) if m.is_file() => js_str("file"),
            _ => BoaValue::null(),
        })
    });
    let create_file = native_fn(ctx, "createFile", 1, state, |_this, args, _state, ctx| {
        let path = arg_path(args, ctx)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                throw_named(ctx, "InvalidModificationError", &format!("{path}: {e}"))
            })?;
        Ok(BoaValue::undefined())
    });
    let create_dir = native_fn(ctx, "createDir", 1, state, |_this, args, _state, ctx| {
        let path = arg_path(args, ctx)?;
        std::fs::create_dir(&path).map_err(|e| {
            throw_named(ctx, "InvalidModificationError", &format!("{path}: {e}"))
        })?;
        Ok(BoaValue::undefined())
    });
    let remove_path = native_fn(ctx, "removePath", 2, state, |_this, args, _state, ctx| {
        let path = arg_path(args, ctx)?;
        let recursive = args.get(1).map(|v| v.to_boolean()).unwrap_or(false);
        let meta = std::fs::metadata(&path)
            .map_err(|e| throw_named(ctx, "NotFoundError", &format!("{path}: {e}")))?;
        let result = if meta.is_dir() {
            if recursive {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_dir(&path)
            }
        } else {
            std::fs::remove_file(&path)
        };
        result.map_err(|e| {
            throw_named(ctx, "InvalidModificationError", &format!("{path}: {e}"))
        })?;
        Ok(BoaValue::undefined())
    });
    let join_path = native_fn(ctx, "joinPath", 2, state, |_this, args, _state, ctx| {
        let dir = arg_path(args, ctx)?;
        let name = args
            .get(1)
            .map(|v| v.to_string(ctx))
            .transpose()?
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default();
        Ok(js_str(
            &std::path::Path::new(&dir)
                .join(&name)
                .to_string_lossy(),
        ))
    });

    let factory = ctx
        .eval(Source::from_bytes(PICKER_JS))
        .map_err(|e| boa_error_to_js(&e, None))?;
    let Some(factory) = factory.as_object().and_then(JsFunction::from_object) else {
        return Err(JsError::new("file picker factory is not a function"));
    };
    let helpers: Vec<BoaValue> = [
        path_of, write_file, read_file, list_dir, stat_kind, create_file, create_dir,
        remove_path, join_path,
    ]
    .into_iter()
    .map(BoaValue::from)
    .collect();
    factory
        .call(&BoaValue::undefined(), &helpers, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
