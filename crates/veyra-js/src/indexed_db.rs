//! IndexedDB (M51) — pure Rust, no Boa, no `Context`, so it is
//! unit-testable without a JS runtime.
//!
//! Model: one database list per (browser context, origin),
//! in-memory only (same as M49 Web Storage and the HTTP cache).
//! The engine owns one `Rc`-shared `IdbMaps`; per-tab runtimes
//! get an `IdbHook` closure over it (the hook captures the tab's
//! browser context id; the origin is derived per call from
//! `document_url` via `origin_of`, exactly like M49).
//!
//! ## Values: cloned, not referenced (deliberate deviation from
//! the plan's literal `BTreeMap<IdbKey, JsValue>` shape)
//!
//! The plan §1 sketches records as `BTreeMap<IdbKey, JsValue>`
//! (the host `JsValue`, whose `Object(id)` variant points into
//! the creating realm's `__veyra_refs`). That cannot work across
//! navigations: the `IdbMaps` outlive every realm, but a realm's
//! `__veyra_refs` dies with it (M47 Phase 4 `force_collect`
//! frees the dead realm), and the next realm reuses the same
//! numeric ids — a later `get()` could silently return a
//! DIFFERENT object. So values are stored as `IdbValue`: a
//! structured-clone graph (M196: primitives, BigInt, arrays,
//! plain objects, `Date`, `ArrayBuffer`, Map/Set/RegExp,
//! typed-array/DataView views, Blob/File, `Shared`/`Ref`
//! identity nodes). The bindings
//! convert at the boundary in both directions, so every `get()`
//! materializes a FRESH object in the current realm — which is
//! also what Chrome's structured clone does observably. What
//! this clone does NOT cover: functions and symbols (rejected
//! with a `DataCloneError` at write time, like Chrome's clone)
//! and class instances incl. `Error`/`DOMException` (stored as
//! their own enumerable properties — a documented
//! approximation, follow-up).
//! `undefined` as a value is stored (an array hole round-trips
//! as `undefined`; an object property set to `undefined` is
//! kept — Chrome drops it on clone, a documented deviation).
//!
//! ## Keys
//!
//! Valid keys: finite numbers, strings, `Date`s (finite ms),
//! `ArrayBuffer`s (bytes), and non-empty arrays of valid keys.
//! Key order is the spec's: numbers < dates < strings < binary
//! < arrays. Strings compare by Rust `str` order (UTF-8 byte
//! order); the spec wants UTF-16 code-unit order, which agrees
//! except for astral-plane characters vs U+E000–U+FFFF — a
//! documented approximation. `-0` normalizes to `0`.
//!
//! ## Async shape
//!
//! The store itself is synchronous (the work is in-memory).
//! Async-ness lives entirely in the bindings: every operation
//! returns a request whose `success`/`error` event fires on a
//! later turn (Boa `GenericJob`, M23 pattern). Mutations are
//! applied to this store synchronously at call time, so a
//! `deleteDatabase()` that the driver fires without awaiting
//! has already taken effect when the next `open()` runs — the
//! restore prologue depends on this.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// M203 (A200-H8): IndexedDB resource caps. A loop creating
/// databases/stores/indexes or inserting records used to
/// grow memory without bound; beyond a cap the operation
/// fails honestly (`QuotaExceededError` at the binding).
/// All values are far above real-app usage.
pub const MAX_IDB_DATABASES_PER_ORIGIN: usize = 64;
pub const MAX_IDB_STORES_PER_DB: usize = 256;
pub const MAX_IDB_INDEXES_PER_STORE: usize = 64;
pub const MAX_IDB_RECORDS_PER_STORE: usize = 100_000;
pub const MAX_IDB_BYTES_PER_STORE: usize = 64 * 1024 * 1024;

/// A stored value: structured-clone graph node (M196). See the
/// module docs for what is and is not covered.
#[derive(Debug, Clone, PartialEq)]
pub enum IdbValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    /// M196: a `BigInt` as its decimal string (exact at any
    /// magnitude, realm-independent).
    BigInt(String),
    /// An `ArrayBuffer`'s bytes.
    Bytes(Vec<u8>),
    /// A `Date`'s time value (ms since the epoch; may be NaN
    /// for an invalid date — `NaN` reconstructs as `Invalid
    /// Date`).
    Date(f64),
    Array(Vec<IdbValue>),
    /// Plain object: own enumerable string-keyed properties in
    /// insertion order.
    Object(Vec<(String, IdbValue)>),
    /// M196: a `Map`'s entries in insertion order.
    Map(Vec<(IdbValue, IdbValue)>),
    /// M196: a `Set`'s values in insertion order.
    Set(Vec<IdbValue>),
    /// M196: a `RegExp` (source + flags; `lastIndex`
    /// reconstructs as 0 per structured clone).
    RegExp { source: String, flags: String },
    /// M196: a typed-array view. `buffer` is the (possibly
    /// shared) `Bytes` node it views, so two views over one
    /// buffer — or a view plus its buffer — keep sharing after
    /// clone. `kind` is the constructor name (`Uint8Array`, …);
    /// `length` is the element count.
    TypedArray {
        kind: String,
        buffer: Box<IdbValue>,
        byte_offset: usize,
        length: usize,
    },
    /// M196: a `DataView` over a (possibly shared) buffer node.
    DataView {
        buffer: Box<IdbValue>,
        byte_offset: usize,
        byte_length: usize,
    },
    /// M196: a `Blob` (or `File` when `file` is
    /// `Some((name, last_modified))`).
    Blob {
        bytes: Vec<u8>,
        type_: String,
        file: Option<(String, f64)>,
    },
    /// M197: an `Error` (name/message/stack; subclass name
    /// preserved, prototype reconstructs as that subclass for
    /// the known native names, else `Error`).
    Error {
        name: String,
        message: String,
        stack: Option<String>,
    },
    /// M197: a `DOMException` (name/message; `code` derives
    /// from name at reconstruction).
    DomException { name: String, message: String },
    /// M196: first occurrence of an object node, tagged with
    /// its identity id within this clone graph. Every object
    /// node is wrapped so a later repeat can be a `Ref`.
    Shared(u32, Box<IdbValue>),
    /// M196: a repeat occurrence (shared reference or cycle
    /// back-edge) of the `Shared` node with this id.
    Ref(u32),
}

impl IdbValue {
    /// Look up one own property of an object value.
    pub fn get_prop(&self, name: &str) -> Option<&IdbValue> {
        match self {
            IdbValue::Object(props) => props.iter().find(|(k, _)| k == name).map(|(_, v)| v),
            IdbValue::Shared(_, inner) => inner.get_prop(name),
            _ => None,
        }
    }

    /// M196: unwrap identity wrappers for shape checks that do
    /// not care about sharing (`Ref` has no shape of its own
    /// and unwraps to itself).
    pub fn unshared(&self) -> &IdbValue {
        match self {
            IdbValue::Shared(_, inner) => inner.unshared(),
            other => other,
        }
    }

    /// M203 A200-H8: rough in-memory size estimate for the
    /// per-store byte cap. Iterative (explicit stack) so a
    /// deeply nested value cannot overflow the call stack
    /// here; saturating so the estimate itself never wraps.
    pub fn estimated_bytes(&self) -> usize {
        let mut total: usize = 0;
        let mut stack: Vec<&IdbValue> = vec![self];
        while let Some(value) = stack.pop() {
            total = total.saturating_add(32);
            match value {
                IdbValue::String(s) | IdbValue::BigInt(s) => {
                    total = total.saturating_add(s.len());
                }
                IdbValue::Bytes(b) => total = total.saturating_add(b.len()),
                IdbValue::Array(items) | IdbValue::Set(items) => {
                    stack.extend(items.iter());
                }
                IdbValue::Object(props) => {
                    for (k, v) in props {
                        total = total.saturating_add(k.len());
                        stack.push(v);
                    }
                }
                IdbValue::Map(entries) => {
                    for (k, v) in entries {
                        stack.push(k);
                        stack.push(v);
                    }
                }
                IdbValue::RegExp { source, flags } => {
                    total = total.saturating_add(source.len() + flags.len());
                }
                IdbValue::TypedArray { kind, buffer, .. } => {
                    total = total.saturating_add(kind.len());
                    stack.push(buffer);
                }
                IdbValue::DataView { buffer, .. } => stack.push(buffer),
                IdbValue::Blob { bytes, type_, file } => {
                    total = total.saturating_add(bytes.len() + type_.len());
                    if let Some((name, _)) = file {
                        total = total.saturating_add(name.len());
                    }
                }
                IdbValue::Error { name, message, stack: st } => {
                    total = total.saturating_add(
                        name.len() + message.len() + st.as_ref().map_or(0, |s| s.len()),
                    );
                }
                IdbValue::DomException { name, message } => {
                    total = total.saturating_add(name.len() + message.len());
                }
                IdbValue::Shared(_, inner) => stack.push(inner),
                _ => {}
            }
        }
        total
    }
}

/// A key path: a single (possibly dotted) property path, or an
/// array of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyPath {
    Single(String),
    Array(Vec<String>),
}

/// A valid IndexedDB key. The derived `Ord` is NOT the key
/// order (the enum declaration order happens to be
/// Number < Date < String < Binary < Array, which IS the spec
/// order — but the manual `Ord` impl below is the contract, so
/// the order does not silently depend on declaration order).
#[derive(Debug, Clone, PartialEq)]
pub enum IdbKey {
    Number(f64),
    Date(f64),
    String(String),
    Binary(Vec<u8>),
    Array(Vec<IdbKey>),
}

// `Eq` by construction: keys are only built through
// `value_to_key`, which rejects `NaN`, and `-0` normalizes to
// `0` — so `PartialEq` is reflexive over every reachable
// `IdbKey` and the manual `Eq` (needed by `Ord` / `BTreeMap`)
// is sound.
impl Eq for IdbKey {}

impl IdbKey {
    fn rank(&self) -> u8 {
        match self {
            IdbKey::Number(_) => 0,
            IdbKey::Date(_) => 1,
            IdbKey::String(_) => 2,
            IdbKey::Binary(_) => 3,
            IdbKey::Array(_) => 4,
        }
    }
}

impl PartialOrd for IdbKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for IdbKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let r = self.rank().cmp(&other.rank());
        if r != Ordering::Equal {
            return r;
        }
        match (self, other) {
            (IdbKey::Number(a), IdbKey::Number(b)) => a.total_cmp(b),
            (IdbKey::Date(a), IdbKey::Date(b)) => a.total_cmp(b),
            (IdbKey::String(a), IdbKey::String(b)) => a.cmp(b),
            (IdbKey::Binary(a), IdbKey::Binary(b)) => a.cmp(b),
            (IdbKey::Array(a), IdbKey::Array(b)) => {
                for (x, y) in a.iter().zip(b.iter()) {
                    let c = x.cmp(y);
                    if c != Ordering::Equal {
                        return c;
                    }
                }
                a.len().cmp(&b.len())
            }
            _ => Ordering::Equal,
        }
    }
}

/// Convert a stored value to a key, or `None` when it is not a
/// valid key. Numbers must be finite (`NaN`/`±Infinity` are
/// invalid); dates must be finite; arrays must be non-empty
/// with all-valid elements. `-0` normalizes to `0`.
pub fn value_to_key(value: &IdbValue) -> Option<IdbKey> {
    match value.unshared() {
        IdbValue::Number(n) if n.is_finite() => Some(IdbKey::Number(if *n == 0.0 {
            0.0
        } else {
            *n
        })),
        IdbValue::String(s) => Some(IdbKey::String(s.clone())),
        IdbValue::Date(ms) if ms.is_finite() => Some(IdbKey::Date(*ms)),
        IdbValue::Bytes(b) => Some(IdbKey::Binary(b.clone())),
        IdbValue::Array(items) => {
            if items.is_empty() {
                return None;
            }
            let mut keys = Vec::with_capacity(items.len());
            for item in items {
                keys.push(value_to_key(item)?);
            }
            Some(IdbKey::Array(keys))
        }
        _ => None,
    }
}

/// Extract one (possibly dotted, e.g. `a.b.c`) property path
/// from a stored value. A missing segment, a non-object
/// intermediate, or an empty path yields `None`.
pub fn extract_key_path(value: &IdbValue, path: &str) -> Option<IdbValue> {
    if path.is_empty() {
        return None;
    }
    let mut current = value;
    for segment in path.split('.') {
        if segment.is_empty() {
            return None;
        }
        // A `Ref` intermediate resolves against the root graph
        // (M196: the key path may walk through a shared node).
        if let IdbValue::Ref(id) = current {
            current = find_shared(value, *id)?;
        }
        current = current.get_prop(segment)?;
    }
    Some(resolve_refs(value, current))
}

/// M196: find the `Shared(id, …)` definition node in a clone
/// graph (depth-first; `Ref` nodes are leaves here).
fn find_shared<'a>(root: &'a IdbValue, id: u32) -> Option<&'a IdbValue> {
    match root {
        IdbValue::Shared(sid, inner) => {
            if *sid == id {
                Some(inner)
            } else {
                find_shared(inner, id)
            }
        }
        IdbValue::Array(items) | IdbValue::Set(items) => {
            items.iter().find_map(|v| find_shared(v, id))
        }
        IdbValue::Object(props) => props.iter().find_map(|(_, v)| find_shared(v, id)),
        IdbValue::Map(entries) => entries
            .iter()
            .find_map(|(k, v)| find_shared(k, id).or_else(|| find_shared(v, id))),
        IdbValue::TypedArray { buffer, .. } | IdbValue::DataView { buffer, .. } => {
            find_shared(buffer, id)
        }
        _ => None,
    }
}

/// M196: clone `value` with every `Ref` replaced by a clone of
/// its definition from `root`'s graph, so key extraction sees a
/// plain tree. A cycle back-edge becomes `Undefined` (a cyclic
/// value is never a valid key).
fn resolve_refs(root: &IdbValue, value: &IdbValue) -> IdbValue {
    fn go(root: &IdbValue, value: &IdbValue, visiting: &mut Vec<u32>) -> IdbValue {
        match value {
            IdbValue::Ref(id) => {
                if visiting.contains(id) {
                    return IdbValue::Undefined;
                }
                match find_shared(root, *id) {
                    Some(def) => {
                        visiting.push(*id);
                        let out = go(root, def, visiting);
                        visiting.pop();
                        out
                    }
                    None => IdbValue::Undefined,
                }
            }
            IdbValue::Shared(id, inner) => {
                if visiting.contains(id) {
                    return IdbValue::Undefined;
                }
                visiting.push(*id);
                let out = go(root, inner, visiting);
                visiting.pop();
                out
            }
            IdbValue::Array(items) => {
                IdbValue::Array(items.iter().map(|v| go(root, v, visiting)).collect())
            }
            IdbValue::Object(props) => IdbValue::Object(
                props
                    .iter()
                    .map(|(k, v)| (k.clone(), go(root, v, visiting)))
                    .collect(),
            ),
            IdbValue::Map(entries) => IdbValue::Map(
                entries
                    .iter()
                    .map(|(k, v)| (go(root, k, visiting), go(root, v, visiting)))
                    .collect(),
            ),
            IdbValue::Set(items) => {
                IdbValue::Set(items.iter().map(|v| go(root, v, visiting)).collect())
            }
            IdbValue::TypedArray {
                kind,
                buffer,
                byte_offset,
                length,
            } => IdbValue::TypedArray {
                kind: kind.clone(),
                buffer: Box::new(go(root, buffer, visiting)),
                byte_offset: *byte_offset,
                length: *length,
            },
            IdbValue::DataView {
                buffer,
                byte_offset,
                byte_length,
            } => IdbValue::DataView {
                buffer: Box::new(go(root, buffer, visiting)),
                byte_offset: *byte_offset,
                byte_length: *byte_length,
            },
            leaf => leaf.clone(),
        }
    }
    go(root, value, &mut Vec::new())
}

/// Extract a key from a value via a key path: a single path
/// extracts one value; an array path extracts one value per
/// path (each must convert to a key).
pub fn key_path_to_key(value: &IdbValue, key_path: &KeyPath) -> Option<IdbKey> {
    match key_path {
        KeyPath::Single(path) => {
            let extracted = extract_key_path(value, path)?;
            value_to_key(&extracted)
        }
        KeyPath::Array(paths) => {
            let mut keys = Vec::with_capacity(paths.len());
            for path in paths {
                let extracted = extract_key_path(value, path)?;
                keys.push(value_to_key(&extracted)?);
            }
            Some(IdbKey::Array(keys))
        }
    }
}

/// A key range: optional lower / upper bound, each with an
/// "open" flag (excluded when open).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdbKeyRange {
    pub lower: Option<(IdbKey, bool)>,
    pub upper: Option<(IdbKey, bool)>,
}

impl IdbKeyRange {
    pub fn only(key: IdbKey) -> Self {
        IdbKeyRange {
            lower: Some((key.clone(), false)),
            upper: Some((key, false)),
        }
    }

    pub fn lower_bound(key: IdbKey, open: bool) -> Self {
        IdbKeyRange {
            lower: Some((key, open)),
            upper: None,
        }
    }

    pub fn upper_bound(key: IdbKey, open: bool) -> Self {
        IdbKeyRange {
            lower: None,
            upper: Some((key, open)),
        }
    }

    pub fn bound(lower: IdbKey, upper: IdbKey, lower_open: bool, upper_open: bool) -> Self {
        IdbKeyRange {
            lower: Some((lower, lower_open)),
            upper: Some((upper, upper_open)),
        }
    }

    /// Whether `key` lies in the range.
    pub fn contains(&self, key: &IdbKey) -> bool {
        if let Some((lower, open)) = &self.lower {
            let c = key.cmp(lower);
            if c == Ordering::Less || (*open && c == Ordering::Equal) {
                return false;
            }
        }
        if let Some((upper, open)) = &self.upper {
            let c = key.cmp(upper);
            if c == Ordering::Greater || (*open && c == Ordering::Equal) {
                return false;
            }
        }
        true
    }
}

/// Why an `add` / `put` failed. The bindings map these to the
/// request's async `error` event as real `DOMException`s
/// (`ConstraintError` / `DataError` — M175; the M24
/// `TypeError`-carrying-the-name spelling is gone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdbOpError {
    /// The key already exists (`add` only).
    Duplicate,
    /// No key could be derived (no keyPath value, no explicit
    /// key, no autoIncrement).
    NoKey,
    /// An explicit key was invalid, or a key was passed while
    /// the store has a keyPath.
    InvalidKey,
    /// A unique index already holds the key. The payload is the
    /// index name.
    UniqueViolation(String),
    /// M203 A200-H8: a per-store cap (records / bytes) hit.
    QuotaExceeded,
}

/// One index of an object store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdbIndex {
    pub name: String,
    pub key_path: KeyPath,
    pub unique: bool,
    pub multi_entry: bool,
}

/// One object store: records in key order (`BTreeMap` — the
/// IDB key order is the map order).
#[derive(Debug)]
pub struct IdbStore {
    pub name: String,
    pub key_path: Option<KeyPath>,
    pub auto_increment: bool,
    pub next_auto: u64,
    pub records: BTreeMap<IdbKey, IdbValue>,
    pub indexes: Vec<IdbIndex>,
    /// M203 A200-H8: sum of `estimated_bytes` over records,
    /// maintained on every mutation for the byte cap.
    pub bytes: usize,
}

impl IdbStore {
    pub fn new(name: &str, key_path: Option<KeyPath>, auto_increment: bool) -> Self {
        IdbStore {
            name: name.to_string(),
            key_path,
            auto_increment,
            next_auto: 1,
            records: BTreeMap::new(),
            indexes: Vec::new(),
            bytes: 0,
        }
    }

    pub fn index(&self, name: &str) -> Option<&IdbIndex> {
        self.indexes.iter().find(|i| i.name == name)
    }

    pub fn index_mut(&mut self, name: &str) -> Option<&mut IdbIndex> {
        self.indexes.iter_mut().find(|i| i.name == name)
    }

    /// The index keys a value contributes to one index:
    /// `[]` when the keyPath is missing / invalid (the record
    /// has no entry in that index); for `multiEntry` an array
    /// value contributes one key per element.
    pub fn index_keys_for(&self, index: &IdbIndex, value: &IdbValue) -> Vec<IdbKey> {
        let extracted = match &index.key_path {
            KeyPath::Single(path) => extract_key_path(value, path),
            KeyPath::Array(paths) => {
                let mut parts = Vec::with_capacity(paths.len());
                for path in paths {
                    match extract_key_path(value, path) {
                        Some(v) => parts.push(v),
                        None => return Vec::new(),
                    }
                }
                Some(IdbValue::Array(parts))
            }
        };
        let Some(extracted) = extracted else {
            return Vec::new();
        };
        if index.multi_entry {
            if let IdbValue::Array(items) = extracted {
                return items.iter().filter_map(value_to_key).collect();
            }
        }
        match value_to_key(&extracted) {
            Some(k) => vec![k],
            None => Vec::new(),
        }
    }

    /// Derive the primary key for an `add` / `put`. The
    /// candidate is computed WITHOUT mutating `next_auto` — the
    /// caller bumps the generator only on success.
    fn derive_key(
        &self,
        value: &IdbValue,
        explicit: Option<IdbKey>,
    ) -> Result<(IdbKey, bool), IdbOpError> {
        // (key, generated?) — `generated` tells the caller the
        // key came from the autoIncrement generator.
        if let Some(key_path) = &self.key_path {
            if explicit.is_some() {
                return Err(IdbOpError::InvalidKey);
            }
            return match key_path_to_key(value, key_path) {
                Some(k) => Ok((k, false)),
                None => {
                    if self.auto_increment {
                        Ok((IdbKey::Number(self.next_auto as f64), true))
                    } else {
                        Err(IdbOpError::NoKey)
                    }
                }
            };
        }
        match explicit {
            Some(k) => Ok((k, false)),
            None => {
                if self.auto_increment {
                    Ok((IdbKey::Number(self.next_auto as f64), true))
                } else {
                    Err(IdbOpError::NoKey)
                }
            }
        }
    }

    /// Bump the autoIncrement generator after a successful
    /// write: a generated key consumes its number; an explicit
    /// integer key at or above the generator moves it past
    /// that key.
    fn note_key_used(&mut self, key: &IdbKey, generated: bool) {
        if generated {
            if let IdbKey::Number(n) = key {
                self.next_auto = self.next_auto.max(*n as u64 + 1);
            }
            return;
        }
        if let IdbKey::Number(n) = key {
            if n.is_finite() && *n >= 1.0 && n.fract() == 0.0 {
                self.next_auto = self.next_auto.max(*n as u64 + 1);
            }
        }
    }

    /// Check every unique index for a collision with `value`
    /// (excluding the record at `exclude`, for `put`).
    fn unique_violation(
        &self,
        value: &IdbValue,
        exclude: Option<&IdbKey>,
    ) -> Option<String> {
        for index in self.indexes.iter().filter(|i| i.unique) {
            let new_keys = self.index_keys_for(index, value);
            if new_keys.is_empty() {
                continue;
            }
            for (key, record) in &self.records {
                if Some(key) == exclude {
                    continue;
                }
                let existing = self.index_keys_for(index, record);
                if existing.iter().any(|k| new_keys.contains(k)) {
                    return Some(index.name.clone());
                }
            }
        }
        None
    }

    /// Insert; fails on a duplicate key.
    pub fn add(
        &mut self,
        value: IdbValue,
        explicit: Option<IdbKey>,
    ) -> Result<IdbKey, IdbOpError> {
        let (key, generated) = self.derive_key(&value, explicit)?;
        if self.records.contains_key(&key) {
            return Err(IdbOpError::Duplicate);
        }
        if let Some(index) = self.unique_violation(&value, None) {
            return Err(IdbOpError::UniqueViolation(index));
        }
        let value_bytes = value.estimated_bytes();
        if self.records.len() >= MAX_IDB_RECORDS_PER_STORE
            || self.bytes.saturating_add(value_bytes) > MAX_IDB_BYTES_PER_STORE
        {
            return Err(IdbOpError::QuotaExceeded);
        }
        self.bytes += value_bytes;
        self.records.insert(key.clone(), value);
        self.note_key_used(&key, generated);
        Ok(key)
    }

    /// Insert or overwrite.
    pub fn put(
        &mut self,
        value: IdbValue,
        explicit: Option<IdbKey>,
    ) -> Result<IdbKey, IdbOpError> {
        let (key, generated) = self.derive_key(&value, explicit)?;
        if let Some(index) = self.unique_violation(&value, Some(&key)) {
            return Err(IdbOpError::UniqueViolation(index));
        }
        let value_bytes = value.estimated_bytes();
        let old_bytes = self
            .records
            .get(&key)
            .map_or(0, |old| old.estimated_bytes());
        if (old_bytes == 0 && self.records.len() >= MAX_IDB_RECORDS_PER_STORE)
            || self
                .bytes
                .saturating_sub(old_bytes)
                .saturating_add(value_bytes)
                > MAX_IDB_BYTES_PER_STORE
        {
            return Err(IdbOpError::QuotaExceeded);
        }
        self.bytes = self.bytes - old_bytes + value_bytes;
        self.records.insert(key.clone(), value);
        self.note_key_used(&key, generated);
        Ok(key)
    }

    pub fn get(&self, key: &IdbKey) -> Option<&IdbValue> {
        self.records.get(key)
    }

    /// The first record whose key lies in `range` (key order),
    /// or `None`.
    pub fn get_first(&self, range: Option<&IdbKeyRange>) -> Option<(&IdbKey, &IdbValue)> {
        self.records
            .iter()
            .find(|(k, _)| range.map_or(true, |r| r.contains(k)))
    }

    /// All records in `range`, in key order.
    pub fn get_all(&self, range: Option<&IdbKeyRange>) -> Vec<(IdbKey, IdbValue)> {
        self.records
            .iter()
            .filter(|(k, _)| range.map_or(true, |r| r.contains(k)))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// All keys in `range`, in key order.
    pub fn get_all_keys(&self, range: Option<&IdbKeyRange>) -> Vec<IdbKey> {
        self.records
            .keys()
            .filter(|k| range.map_or(true, |r| r.contains(k)))
            .cloned()
            .collect()
    }

    pub fn delete(&mut self, key: &IdbKey) -> bool {
        match self.records.remove(key) {
            Some(old) => {
                self.bytes = self.bytes.saturating_sub(old.estimated_bytes());
                true
            }
            None => false,
        }
    }

    /// Delete every record in `range`; returns the count.
    pub fn delete_range(&mut self, range: Option<&IdbKeyRange>) -> usize {
        let keys: Vec<IdbKey> = self
            .records
            .keys()
            .filter(|k| range.map_or(true, |r| r.contains(k)))
            .cloned()
            .collect();
        let n = keys.len();
        for key in keys {
            if let Some(old) = self.records.remove(&key) {
                self.bytes = self.bytes.saturating_sub(old.estimated_bytes());
            }
        }
        n
    }

    pub fn clear(&mut self) {
        self.records.clear();
        self.bytes = 0;
    }

    pub fn count(&self, range: Option<&IdbKeyRange>) -> usize {
        self.records
            .keys()
            .filter(|k| range.map_or(true, |r| r.contains(k)))
            .count()
    }

    /// Create an index; `Err(())` when one of that name exists.
    pub fn create_index(
        &mut self,
        name: &str,
        key_path: KeyPath,
        unique: bool,
        multi_entry: bool,
    ) -> Result<&mut IdbIndex, ()> {
        if self.indexes.iter().any(|i| i.name == name)
            || self.indexes.len() >= MAX_IDB_INDEXES_PER_STORE
        {
            return Err(());
        }
        self.indexes.push(IdbIndex {
            name: name.to_string(),
            key_path,
            unique,
            multi_entry,
        });
        Ok(self.indexes.last_mut().unwrap())
    }

    pub fn delete_index(&mut self, name: &str) -> bool {
        let Some(pos) = self.indexes.iter().position(|i| i.name == name) else {
            return false;
        };
        self.indexes.remove(pos);
        true
    }

    /// Index entries as (index key, primary key, value), in
    /// cursor order — the raw form `index_get_all` hides.
    pub fn index_entries_all(
        &self,
        index: &IdbIndex,
        range: Option<&IdbKeyRange>,
    ) -> Vec<(IdbKey, IdbKey, IdbValue)> {
        self.index_entries(index, range)
    }

    /// Index lookups, ordered by (index key, primary key) — the
    /// order a cursor over the index walks.
    fn index_entries(
        &self,
        index: &IdbIndex,
        range: Option<&IdbKeyRange>,
    ) -> Vec<(IdbKey, IdbKey, IdbValue)> {
        let mut entries: Vec<(IdbKey, IdbKey, IdbValue)> = Vec::new();
        for (primary, value) in &self.records {
            for ikey in self.index_keys_for(index, value) {
                if range.map_or(true, |r| r.contains(&ikey)) {
                    entries.push((ikey, primary.clone(), value.clone()));
                }
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        entries
    }

    /// The first record whose index key equals `key`.
    pub fn index_get(
        &self,
        index: &IdbIndex,
        key: &IdbKey,
    ) -> Option<(IdbKey, IdbValue)> {
        self.index_entries(index, Some(&IdbKeyRange::only(key.clone())))
            .into_iter()
            .next()
            .map(|(_, primary, value)| (primary, value))
    }

    /// All records matching `range` over the index key.
    pub fn index_get_all(
        &self,
        index: &IdbIndex,
        range: Option<&IdbKeyRange>,
    ) -> Vec<(IdbKey, IdbValue)> {
        self.index_entries(index, range)
            .into_iter()
            .map(|(_, primary, value)| (primary, value))
            .collect()
    }

    /// Primary keys of all records matching `range` over the
    /// index key.
    pub fn index_get_all_keys(
        &self,
        index: &IdbIndex,
        range: Option<&IdbKeyRange>,
    ) -> Vec<IdbKey> {
        self.index_entries(index, range)
            .into_iter()
            .map(|(_, primary, _)| primary)
            .collect()
    }

    pub fn index_count(&self, index: &IdbIndex, range: Option<&IdbKeyRange>) -> usize {
        self.index_entries(index, range).len()
    }
}

/// One database: a version + its stores (creation order).
#[derive(Debug)]
pub struct IdbDatabase {
    pub name: String,
    pub version: u64,
    pub stores: Vec<IdbStore>,
}

impl IdbDatabase {
    pub fn new(name: &str, version: u64) -> Self {
        IdbDatabase {
            name: name.to_string(),
            version,
            stores: Vec::new(),
        }
    }

    pub fn store(&self, name: &str) -> Option<&IdbStore> {
        self.stores.iter().find(|s| s.name == name)
    }

    pub fn store_mut(&mut self, name: &str) -> Option<&mut IdbStore> {
        self.stores.iter_mut().find(|s| s.name == name)
    }

    pub fn store_names(&self) -> Vec<String> {
        self.stores.iter().map(|s| s.name.clone()).collect()
    }

    /// Create a store; `Err(())` when a store of that name
    /// already exists.
    pub fn create_store(
        &mut self,
        name: &str,
        key_path: Option<KeyPath>,
        auto_increment: bool,
    ) -> Result<&mut IdbStore, ()> {
        if self.stores.iter().any(|s| s.name == name)
            || self.stores.len() >= MAX_IDB_STORES_PER_DB
        {
            return Err(());
        }
        self.stores.push(IdbStore::new(name, key_path, auto_increment));
        Ok(self.stores.last_mut().unwrap())
    }

    pub fn delete_store(&mut self, name: &str) -> bool {
        let Some(pos) = self.stores.iter().position(|s| s.name == name) else {
            return false;
        };
        self.stores.remove(pos);
        true
    }
}

/// All IndexedDB databases the engine owns: one list per
/// (browser context id, origin). The engine owns exactly one
/// `IdbMaps` (behind `Rc<RefCell<..>>`); per-tab runtimes get
/// an `IdbHook` closure over it.
#[derive(Debug, Default)]
pub struct IdbMaps {
    dbs: HashMap<(String, String), Vec<IdbDatabase>>,
}

impl IdbMaps {
    pub fn new() -> Self {
        IdbMaps::default()
    }

    /// `(name, version)` of every database of (`context`,
    /// `origin`), in creation order — the `databases()` shape.
    pub fn databases(&self, context: &str, origin: &str) -> Vec<(String, u64)> {
        self.dbs
            .get(&(context.to_string(), origin.to_string()))
            .map(|list| list.iter().map(|d| (d.name.clone(), d.version)).collect())
            .unwrap_or_default()
    }

    pub fn get_db(&self, context: &str, origin: &str, name: &str) -> Option<&IdbDatabase> {
        self.dbs
            .get(&(context.to_string(), origin.to_string()))
            .and_then(|list| list.iter().find(|d| d.name == name))
    }

    pub fn get_db_mut(
        &mut self,
        context: &str,
        origin: &str,
        name: &str,
    ) -> Option<&mut IdbDatabase> {
        self.dbs
            .get_mut(&(context.to_string(), origin.to_string()))
            .and_then(|list| list.iter_mut().find(|d| d.name == name))
    }

    /// Get-or-create (creation does NOT set the version — the
    /// caller sets it when the versionchange transaction runs).
    pub fn open_db(&mut self, context: &str, origin: &str, name: &str) -> &mut IdbDatabase {
        let list = self
            .dbs
            .entry((context.to_string(), origin.to_string()))
            .or_default();
        if !list.iter().any(|d| d.name == name) {
            list.push(IdbDatabase::new(name, 0));
        }
        list.iter_mut().find(|d| d.name == name).unwrap()
    }

    /// Remove a database; returns whether one existed.
    pub fn delete_db(&mut self, context: &str, origin: &str, name: &str) -> bool {
        let Some(list) = self.dbs.get_mut(&(context.to_string(), origin.to_string())) else {
            return false;
        };
        let Some(pos) = list.iter().position(|d| d.name == name) else {
            return false;
        };
        list.remove(pos);
        true
    }

    /// Drop every database of one browser context (context
    /// dispose). Databases are per-context, NOT per-tab — tab
    /// close drops nothing here.
    pub fn drop_context(&mut self, context: &str) {
        self.dbs.retain(|(ctx, _), _| ctx != context);
    }

    /// Drop everything (`Engine::clear_data`).
    pub fn clear(&mut self) {
        self.dbs.clear();
    }

    /// Number of live databases (diagnostic for tests).
    pub fn db_count(&self) -> usize {
        self.dbs.values().map(|l| l.len()).sum()
    }
}

/// The host side of `window.indexedDB` (M51): the origin's
/// databases, resolved through the engine's `IdbMaps`. The
/// engine installs a hook backed by its maps, capturing the
/// tab's browser context id; without a hook the bindings throw
/// a `TypeError` instead of returning a fake empty factory.
pub type IdbHook = Rc<dyn Fn(&str) -> IdbOrigin>;

/// What an `IdbHook` call resolves to: the shared maps plus the
/// (context, origin) the caller is scoped to.
#[derive(Debug, Clone)]
pub struct IdbOrigin {
    pub maps: Rc<RefCell<IdbMaps>>,
    pub context: String,
    pub origin: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(pairs: &[(&str, IdbValue)]) -> IdbValue {
        IdbValue::Object(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }

    fn num(n: f64) -> IdbValue {
        IdbValue::Number(n)
    }

    fn strv(s: &str) -> IdbValue {
        IdbValue::String(s.to_string())
    }

    #[test]
    fn key_order_is_spec_order() {
        let mut keys = vec![
            IdbKey::Array(vec![IdbKey::Number(1.0)]),
            IdbKey::Binary(vec![0]),
            IdbKey::String("a".to_string()),
            IdbKey::Date(5.0),
            IdbKey::Number(2.0),
            IdbKey::Number(10.0),
            IdbKey::String("Z".to_string()),
            IdbKey::Array(vec![IdbKey::Number(0.0)]),
        ];
        keys.sort();
        assert_eq!(
            keys,
            vec![
                IdbKey::Number(2.0),
                IdbKey::Number(10.0),
                IdbKey::Date(5.0),
                IdbKey::String("Z".to_string()),
                IdbKey::String("a".to_string()),
                IdbKey::Binary(vec![0]),
                IdbKey::Array(vec![IdbKey::Number(0.0)]),
                IdbKey::Array(vec![IdbKey::Number(1.0)]),
            ]
        );
        // -0 normalizes to 0 and compares equal.
        assert_eq!(
            value_to_key(&IdbValue::Number(-0.0)),
            Some(IdbKey::Number(0.0))
        );
        assert_eq!(value_to_key(&IdbValue::Number(f64::NAN)), None);
        assert_eq!(value_to_key(&IdbValue::Number(f64::INFINITY)), None);
        assert_eq!(value_to_key(&IdbValue::Bool(true)), None);
        assert_eq!(value_to_key(&IdbValue::Array(vec![])), None);
        assert_eq!(
            value_to_key(&IdbValue::Array(vec![num(1.0), strv("x")])),
            Some(IdbKey::Array(vec![
                IdbKey::Number(1.0),
                IdbKey::String("x".to_string())
            ]))
        );
    }

    #[test]
    fn key_range_contains() {
        let range = IdbKeyRange::bound(IdbKey::Number(2.0), IdbKey::Number(5.0), false, true);
        assert!(!range.contains(&IdbKey::Number(1.0)));
        assert!(range.contains(&IdbKey::Number(2.0)));
        assert!(range.contains(&IdbKey::Number(4.0)));
        assert!(!range.contains(&IdbKey::Number(5.0)));
        let only = IdbKeyRange::only(IdbKey::String("k".to_string()));
        assert!(only.contains(&IdbKey::String("k".to_string())));
        assert!(!only.contains(&IdbKey::String("j".to_string())));
    }

    #[test]
    fn dotted_key_path_extraction() {
        let v = obj(&[("a", obj(&[("b", obj(&[("c", num(42.0))]))]))]);
        assert_eq!(
            extract_key_path(&v, "a.b.c"),
            Some(IdbValue::Number(42.0))
        );
        assert_eq!(extract_key_path(&v, "a.b.missing"), None);
        assert_eq!(extract_key_path(&v, "a.x.c"), None);
        assert_eq!(extract_key_path(&v, ""), None);
        assert_eq!(extract_key_path(&v, "a..c"), None);
        assert_eq!(
            key_path_to_key(&v, &KeyPath::Single("a.b.c".to_string())),
            Some(IdbKey::Number(42.0))
        );
        assert_eq!(
            key_path_to_key(
                &obj(&[("x", num(1.0)), ("y", strv("s"))]),
                &KeyPath::Array(vec!["x".to_string(), "y".to_string()])
            ),
            Some(IdbKey::Array(vec![
                IdbKey::Number(1.0),
                IdbKey::String("s".to_string())
            ]))
        );
    }

    #[test]
    fn add_put_get_delete_count() {
        let mut store = IdbStore::new("s", None, false);
        let k = store.add(obj(&[("v", num(1.0))]), Some(IdbKey::Number(3.0))).unwrap();
        assert_eq!(k, IdbKey::Number(3.0));
        // Duplicate add fails; the record is untouched.
        assert_eq!(
            store.add(obj(&[("v", num(2.0))]), Some(IdbKey::Number(3.0))),
            Err(IdbOpError::Duplicate)
        );
        assert_eq!(
            store.get(&IdbKey::Number(3.0)),
            Some(&obj(&[("v", num(1.0))]))
        );
        // put overwrites.
        store.put(obj(&[("v", num(9.0))]), Some(IdbKey::Number(3.0))).unwrap();
        assert_eq!(
            store.get(&IdbKey::Number(3.0)),
            Some(&obj(&[("v", num(9.0))]))
        );
        // No key, no keyPath, no autoIncrement → NoKey.
        assert_eq!(
            store.add(obj(&[]), None),
            Err(IdbOpError::NoKey)
        );
        store.add(obj(&[]), Some(IdbKey::String("a".to_string()))).unwrap();
        store.add(obj(&[]), Some(IdbKey::String("b".to_string()))).unwrap();
        assert_eq!(store.count(None), 3);
        assert_eq!(
            store.get_all_keys(None),
            vec![
                IdbKey::Number(3.0),
                IdbKey::String("a".to_string()),
                IdbKey::String("b".to_string()),
            ]
        );
        assert_eq!(
            store.get_all(Some(&IdbKeyRange::lower_bound(
                IdbKey::String("a".to_string()),
                false
            ))),
            vec![
                (IdbKey::String("a".to_string()), obj(&[])),
                (IdbKey::String("b".to_string()), obj(&[])),
            ]
        );
        assert!(store.delete(&IdbKey::String("a".to_string())));
        assert!(!store.delete(&IdbKey::String("a".to_string())));
        assert_eq!(store.delete_range(Some(&IdbKeyRange::only(IdbKey::Number(3.0)))), 1);
        assert_eq!(store.count(None), 1);
        store.clear();
        assert_eq!(store.count(None), 0);
    }

    #[test]
    fn key_path_and_auto_increment() {
        let mut store = IdbStore::new(
            "s",
            Some(KeyPath::Single("id".to_string())),
            true,
        );
        // Key derived from the value.
        let k = store.add(obj(&[("id", num(7.0))]), None).unwrap();
        assert_eq!(k, IdbKey::Number(7.0));
        // Explicit key with a keyPath → InvalidKey.
        assert_eq!(
            store.add(obj(&[("id", num(8.0))]), Some(IdbKey::Number(8.0))),
            Err(IdbOpError::InvalidKey)
        );
        // Missing keyPath value → generator (starts at 1, but an
        // explicit 7 moved it to 8).
        let k2 = store.add(obj(&[("x", num(1.0))]), None).unwrap();
        assert_eq!(k2, IdbKey::Number(8.0));
        let k3 = store.add(obj(&[("x", num(2.0))]), None).unwrap();
        assert_eq!(k3, IdbKey::Number(9.0));
        // No keyPath value and no autoIncrement → NoKey.
        let mut store2 = IdbStore::new(
            "s2",
            Some(KeyPath::Single("id".to_string())),
            false,
        );
        assert_eq!(store2.add(obj(&[("x", num(1.0))]), None), Err(IdbOpError::NoKey));
    }

    #[test]
    fn unique_index_enforced_on_write() {
        let mut store = IdbStore::new("s", None, false);
        store.indexes.push(IdbIndex {
            name: "by_email".to_string(),
            key_path: KeyPath::Single("email".to_string()),
            unique: true,
            multi_entry: false,
        });
        store
            .add(obj(&[("email", strv("a@x"))]), Some(IdbKey::Number(1.0)))
            .unwrap();
        assert_eq!(
            store.add(obj(&[("email", strv("a@x"))]), Some(IdbKey::Number(2.0))),
            Err(IdbOpError::UniqueViolation("by_email".to_string()))
        );
        // A different email is fine; put over the same primary key
        // with the same email is fine (excluded from the check).
        store
            .put(obj(&[("email", strv("a@x"))]), Some(IdbKey::Number(1.0)))
            .unwrap();
        store
            .add(obj(&[("email", strv("b@x"))]), Some(IdbKey::Number(2.0)))
            .unwrap();
        // Index lookups.
        let index = store.index("by_email").unwrap();
        assert_eq!(
            store.index_get(index, &IdbKey::String("b@x".to_string())),
            Some((IdbKey::Number(2.0), obj(&[("email", strv("b@x"))])))
        );
        assert_eq!(
            store.index_get(index, &IdbKey::String("nope".to_string())),
            None
        );
        assert_eq!(store.index_count(index, None), 2);
    }

    #[test]
    fn multi_entry_index_expands_arrays() {
        let mut store = IdbStore::new("s", None, false);
        store.indexes.push(IdbIndex {
            name: "by_tag".to_string(),
            key_path: KeyPath::Single("tags".to_string()),
            unique: false,
            multi_entry: true,
        });
        store
            .add(
                obj(&[(
                    "tags",
                    IdbValue::Array(vec![strv("a"), strv("b")]),
                )]),
                Some(IdbKey::Number(1.0)),
            )
            .unwrap();
        store
            .add(obj(&[("tags", IdbValue::Array(vec![strv("b")]))]), Some(IdbKey::Number(2.0)))
            .unwrap();
        let index = store.index("by_tag").unwrap();
        assert_eq!(
            store.index_get_all(index, Some(&IdbKeyRange::only(IdbKey::String("b".to_string())))),
            vec![
                (IdbKey::Number(1.0), obj(&[(
                    "tags",
                    IdbValue::Array(vec![strv("a"), strv("b")]),
                )])),
                (IdbKey::Number(2.0), obj(&[("tags", IdbValue::Array(vec![strv("b")]))])),
            ]
        );
        // Records without the keyPath have no index entry.
        store
            .add(obj(&[("nope", num(1.0))]), Some(IdbKey::Number(3.0)))
            .unwrap();
        let index = store.index("by_tag").unwrap();
        assert_eq!(store.index_count(index, None), 3);
    }

    #[test]
    fn maps_partition_and_drop() {
        let mut maps = IdbMaps::new();
        maps.open_db("default", "http://a.test", "db1").version = 2;
        maps.open_db("ctx-1", "http://a.test", "db1").version = 1;
        assert_eq!(
            maps.databases("default", "http://a.test"),
            vec![("db1".to_string(), 2)]
        );
        assert_eq!(maps.db_count(), 2);
        assert!(maps.delete_db("default", "http://a.test", "db1"));
        assert!(!maps.delete_db("default", "http://a.test", "db1"));
        assert_eq!(maps.db_count(), 1);
        maps.drop_context("ctx-1");
        assert_eq!(maps.db_count(), 0);
        maps.open_db("default", "http://a.test", "x");
        maps.clear();
        assert_eq!(maps.db_count(), 0);
    }

    /// M203 A200-H8: record cap + byte accounting.
    #[test]
    fn m203_store_caps_and_byte_accounting() {
        let mut store = IdbStore::new("s", None, true);
        for i in 0..MAX_IDB_RECORDS_PER_STORE {
            store.add(num(i as f64), None).unwrap();
        }
        assert_eq!(
            store.add(num(1.0), None),
            Err(IdbOpError::QuotaExceeded)
        );
        // Overwriting an existing key still works at the cap
        // (put with explicit key 1 = first auto key).
        assert!(store
            .put(strv("x"), Some(IdbKey::Number(1.0)))
            .is_ok());
        assert!(store.bytes > 0);
        store.clear();
        assert_eq!(store.bytes, 0);
        assert_eq!(store.records.len(), 0);
        // Byte accounting tracks add/delete exactly.
        let v = strv("hello");
        let expect = v.estimated_bytes();
        let key = store.add(v, None).unwrap();
        assert_eq!(store.bytes, expect);
        assert!(store.delete(&key));
        assert_eq!(store.bytes, 0);
    }

    /// M203 A200-H8: store/index schema caps.
    #[test]
    fn m203_schema_caps() {
        let mut db = IdbDatabase::new("d", 1);
        for i in 0..MAX_IDB_STORES_PER_DB {
            db.create_store(&format!("s{i}"), None, false).unwrap();
        }
        assert!(db.create_store("one-more", None, false).is_err());
        let store = db.store_mut("s0").unwrap();
        for i in 0..MAX_IDB_INDEXES_PER_STORE {
            store
                .create_index(
                    &format!("i{i}"),
                    KeyPath::Single("x".to_string()),
                    false,
                    false,
                )
                .unwrap();
        }
        assert!(store
            .create_index(
                "one-more",
                KeyPath::Single("x".to_string()),
                false,
                false
            )
            .is_err());
    }

    #[test]
    fn database_store_schema_ops() {
        let mut db = IdbDatabase::new("d", 1);
        assert!(db.create_store("s", None, false).is_ok());
        assert!(db.create_store("s", None, false).is_err());
        assert_eq!(db.store_names(), vec!["s".to_string()]);
        assert!(db.delete_store("s"));
        assert!(!db.delete_store("s"));
        assert_eq!(db.store_names(), Vec::<String>::new());
    }
}
