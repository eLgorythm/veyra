//! Web Storage (`localStorage` / `sessionStorage`, M49) — pure
//! Rust, no Boa, no `Context`, so it is unit-testable without a
//! JS runtime.
//!
//! The spec (https://html.spec.whatwg.org/multipage/webstorage.html):
//!
//! * One store per (storage area, origin). `localStorage` is
//!   keyed by browser context + origin (it survives tab close
//!   and navigation within the process); `sessionStorage` is
//!   keyed by tab + origin (it survives reload in the same tab,
//!   dies with the tab).
//! * Keys are insertion-ordered; setting an existing key updates
//!   it in place (keeps position). `key(n)` is index-ordered,
//!   out of range → `None`.
//! * Quota is 5 MiB per origin. The spec counts UTF-16 code
//!   units; Veyra counts BYTES (`key.len() + value.len()` in
//!   UTF-8) — a documented approximation, conservative for
//!   ASCII (equal) and generous for non-ASCII (bytes ≥ code
//!   units for multi-byte characters, so the cap is hit at or
//!   before the spec's count — never later).
//! * Persistence is in-memory only (same as cookies and the
//!   HTTP cache): a store dies on context dispose / process
//!   exit. Disk persistence (SQLite) is a named follow-up.
//!
//! The `storage` event (cross-tab broadcast) is NOT
//! implemented (named follow-up). `IndexedDB` / OPFS are
//! separate milestones.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Which Web Storage area a store belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageKind {
    Local,
    Session,
}

/// Per-origin quota (the spec's 5 MiB).
pub const MAX_STORAGE_BYTES_PER_ORIGIN: usize = 5 * 1024 * 1024;

/// One origin's key/value store. Entries are insertion-ordered;
/// `set` on an existing key updates in place (keeps position).
#[derive(Debug, Default)]
pub struct Store {
    entries: Vec<(String, String)>,
    /// Σ (`key.len()` + `value.len()`) in bytes.
    bytes: usize,
}

impl Store {
    pub fn new() -> Self {
        Store::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Insert or update. Returns `Err(())` (no mutation) when
    /// the new total would exceed
    /// [`MAX_STORAGE_BYTES_PER_ORIGIN`].
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), ()> {
        let key_len = key.len();
        let value_len = value.len();
        let old = self
            .entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(k, v)| k.len() + v.len())
            .unwrap_or(0);
        let new_bytes = self.bytes - old + key_len + value_len;
        if new_bytes > MAX_STORAGE_BYTES_PER_ORIGIN {
            return Err(());
        }
        match self.entries.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value.to_string(),
            None => self.entries.push((key.to_string(), value.to_string())),
        }
        self.bytes = new_bytes;
        Ok(())
    }

    /// Remove a key; returns whether it was present.
    pub fn remove(&mut self, key: &str) -> bool {
        let Some(pos) = self.entries.iter().position(|(k, _)| k == key) else {
            return false;
        };
        let (k, v) = self.entries.remove(pos);
        self.bytes -= k.len() + v.len();
        true
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    /// The `n`th key in insertion order, or `None` when `n` is
    /// out of range.
    pub fn key(&self, index: usize) -> Option<&str> {
        self.entries.get(index).map(|(k, _)| k.as_str())
    }

    /// All keys in insertion order.
    pub fn keys(&self) -> Vec<String> {
        self.entries.iter().map(|(k, _)| k.clone()).collect()
    }

    /// Current byte total (for tests / diagnostics).
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// All Web Storage areas the engine owns: one `Rc`-shared map
/// for `localStorage` (keyed by browser context id + origin)
/// and one for `sessionStorage` (keyed by tab id + origin).
/// The engine owns exactly one `StorageMaps` (behind
/// `Rc<RefCell<..>>`); per-tab runtimes get a `StorageHook`
/// closure over it.
#[derive(Debug, Default)]
pub struct StorageMaps {
    local: HashMap<(String, String), Rc<RefCell<Store>>>,
    session: HashMap<(u64, String), Rc<RefCell<Store>>>,
}

impl StorageMaps {
    pub fn new() -> Self {
        StorageMaps::default()
    }

    /// The `localStorage` store for (`context`, `origin`),
    /// creating it on first use.
    pub fn local_store(&mut self, context: &str, origin: &str) -> Rc<RefCell<Store>> {
        self.local
            .entry((context.to_string(), origin.to_string()))
            .or_insert_with(|| Rc::new(RefCell::new(Store::new())))
            .clone()
    }

    /// The `sessionStorage` store for (`tab`, `origin`),
    /// creating it on first use.
    pub fn session_store(&mut self, tab: u64, origin: &str) -> Rc<RefCell<Store>> {
        self.session
            .entry((tab, origin.to_string()))
            .or_insert_with(|| Rc::new(RefCell::new(Store::new())))
            .clone()
    }

    /// Drop every `localStorage` store of one browser context
    /// (context dispose). Session stores of its tabs are dropped
    /// by the tab-close path, not here.
    pub fn drop_context(&mut self, context: &str) {
        self.local.retain(|(ctx, _), _| ctx != context);
    }

    /// Drop every `sessionStorage` store of one tab (tab close).
    pub fn drop_tab(&mut self, tab: u64) {
        self.session.retain(|(t, _), _| *t != tab);
    }

    /// Drop everything (`Engine::clear_data`).
    pub fn clear(&mut self) {
        self.local.clear();
        self.session.clear();
    }

    /// Number of live stores (diagnostic for tests).
    pub fn store_count(&self) -> usize {
        self.local.len() + self.session.len()
    }
}

/// The host side of `window.localStorage` /
/// `window.sessionStorage` (M49): `(kind, origin)` → the
/// store. `Engine` installs a hook backed by its `StorageMaps`,
/// capturing the tab's browser context id and tab id; without
/// a hook the bindings throw a `TypeError` instead of
/// returning a fake empty store.
pub type StorageHook = Rc<dyn Fn(StorageKind, &str) -> Rc<RefCell<Store>>>;

/// The origin of a document URL, or `None` for an opaque
/// origin. `http(s)` only; the host is lower-cased; default
/// ports are stripped (`:80` for http, `:443` for https).
/// `file:`, `about:`, `data:`, unparseable and empty URLs are
/// opaque. IPv6 hosts are kept verbatim (no port-strip inside
/// brackets); a bare `:` in a non-bracket host (other than the
/// single port separator) is unparseable.
pub fn origin_of(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if rest.is_empty() || rest.contains([' ', '\t', '\n', '\r', '<', '>', '"']) {
        return None;
    }
    // Authority = up to the first `/`, `?` or `#`.
    let authority = rest
        .split(|c| c == '/' || c == '?' || c == '#')
        .next()
        .unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    // Strip userinfo (`user@host` → `host`).
    let hostport = authority.rsplit('@').next().unwrap_or("");
    if hostport.is_empty() {
        return None;
    }
    let (host, port) = if let Some(bracketed) = hostport.strip_prefix('[') {
        // IPv6: `[::1]` or `[::1]:8080`.
        let (inside, after) = bracketed.split_once(']')?;
        if inside.is_empty() {
            return None;
        }
        let host = format!("[{inside}]");
        let port = match after.strip_prefix(':') {
            Some(p) => Some(p),
            None if after.is_empty() => None,
            None => return None,
        };
        (host.to_ascii_lowercase(), port)
    } else {
        // Non-IPv6: at most one `:` (the port separator).
        let mut parts = hostport.split(':');
        let host = parts.next().unwrap_or("");
        let port = match parts.next() {
            Some(p) => Some(p),
            None => None,
        };
        if parts.next().is_some() {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };
    if host.is_empty() || host == "[]" {
        return None;
    }
    let port = match port {
        Some(p) if p.is_empty() => return None,
        Some(p) if !p.chars().all(|c| c.is_ascii_digit()) => return None,
        Some(p) => {
            let is_default = (scheme == "http" && p == "80") || (scheme == "https" && p == "443");
            if is_default {
                None
            } else {
                Some(p.to_string())
            }
        }
        None => None,
    };
    match port {
        Some(p) => Some(format!("{scheme}://{host}:{p}")),
        None => Some(format!("{scheme}://{host}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_of_http_https() {
        assert_eq!(
            origin_of("http://example.com/page"),
            Some("http://example.com".to_string())
        );
        assert_eq!(
            origin_of("https://Example.COM:443/a?b#c"),
            Some("https://example.com".to_string())
        );
        assert_eq!(
            origin_of("http://127.0.0.1:8080/x"),
            Some("http://127.0.0.1:8080".to_string())
        );
        assert_eq!(
            origin_of("http://127.0.0.1:80/x"),
            Some("http://127.0.0.1".to_string())
        );
        assert_eq!(
            origin_of("HTTP://EXAMPLE.com/"),
            Some("http://example.com".to_string())
        );
        assert_eq!(
            origin_of("https://user:pass@example.com:8443/"),
            Some("https://example.com:8443".to_string())
        );
        // Two ports on different origins stay distinct.
        assert_ne!(
            origin_of("http://127.0.0.1:9001/"),
            origin_of("http://127.0.0.1:9002/")
        );
    }

    #[test]
    fn origin_of_ipv6() {
        assert_eq!(
            origin_of("http://[::1]/x"),
            Some("http://[::1]".to_string())
        );
        assert_eq!(
            origin_of("http://[::1]:80/x"),
            Some("http://[::1]".to_string())
        );
        assert_eq!(
            origin_of("http://[2001:db8::1]:8080/x"),
            Some("http://[2001:db8::1]:8080".to_string())
        );
        assert_eq!(origin_of("http://[]/x"), None);
        assert_eq!(origin_of("http://[::1/x"), None);
    }

    #[test]
    fn origin_of_opaque() {
        assert_eq!(origin_of("about:blank"), None);
        assert_eq!(origin_of("file:///etc/passwd"), None);
        assert_eq!(origin_of("data:text/html,hi"), None);
        assert_eq!(origin_of(""), None);
        assert_eq!(origin_of("not a url"), None);
        assert_eq!(origin_of("http://"), None);
        assert_eq!(origin_of("ftp://example.com/"), None);
        assert_eq!(origin_of("http://exa mple.com/"), None);
        assert_eq!(origin_of("http://example.com:abc/"), None);
        assert_eq!(origin_of("http://example.com:/"), None);
        assert_eq!(origin_of("http://a:b:c/"), None);
        assert_eq!(origin_of("javascript:alert(1)"), None);
    }

    #[test]
    fn store_insertion_order_and_update_in_place() {
        let mut s = Store::new();
        s.set("b", "2").unwrap();
        s.set("a", "1").unwrap();
        s.set("b", "22").unwrap();
        assert_eq!(s.keys(), vec!["b".to_string(), "a".to_string()]);
        assert_eq!(s.get("b"), Some("22"));
        assert_eq!(s.key(0), Some("b"));
        assert_eq!(s.key(1), Some("a"));
        assert_eq!(s.key(2), None);
        assert_eq!(s.len(), 2);
        assert!(s.remove("a"));
        assert!(!s.remove("a"));
        assert_eq!(s.keys(), vec!["b".to_string()]);
        s.clear();
        assert_eq!(s.len(), 0);
        assert_eq!(s.bytes(), 0);
    }

    #[test]
    fn store_quota_boundary() {
        let mut s = Store::new();
        // 5 MiB − 1 bytes of value under a 1-byte key: ok.
        let big = "x".repeat(MAX_STORAGE_BYTES_PER_ORIGIN - 2);
        s.set("k", &big).unwrap();
        assert_eq!(s.bytes(), MAX_STORAGE_BYTES_PER_ORIGIN - 1);
        // One more byte over the quota: refused, store unchanged.
        assert!(s.set("k2", "y").is_err());
        assert_eq!(s.get("k2"), None);
        assert_eq!(s.bytes(), MAX_STORAGE_BYTES_PER_ORIGIN - 1);
        // Updating the big value down frees room.
        s.set("k", "small").unwrap();
        s.set("k2", "y").unwrap();
        assert_eq!(s.get("k2"), Some("y"));
    }

    #[test]
    fn storage_maps_partition_and_drop() {
        let mut maps = StorageMaps::new();
        let a = maps.local_store("default", "http://a.test");
        let b = maps.local_store("ctx-1", "http://a.test");
        assert!(!Rc::ptr_eq(&a, &b));
        let again = maps.local_store("default", "http://a.test");
        assert!(Rc::ptr_eq(&a, &again));
        a.borrow_mut().set("k", "v").unwrap();
        assert_eq!(b.borrow().get("k"), None);
        let s1 = maps.session_store(7, "http://a.test");
        let s2 = maps.session_store(8, "http://a.test");
        assert!(!Rc::ptr_eq(&s1, &s2));
        assert_eq!(maps.store_count(), 4);
        maps.drop_tab(7);
        assert_eq!(maps.store_count(), 3);
        maps.drop_context("default");
        assert_eq!(maps.store_count(), 2);
        maps.clear();
        assert_eq!(maps.store_count(), 0);
    }
}
