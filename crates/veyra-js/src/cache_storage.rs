//! M261 pure Cache Storage store (ungated, like indexed_db).
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub const CACHE_QUOTA_BYTES: u64 = 64 * 1024 * 1024;
pub const OPAQUE_PADDING_BYTES: u64 = 7_000_000;

#[derive(Clone, Debug)]
pub struct StoredRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct StoredResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub response_type: String,
    pub redirected: bool,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct CacheEntry {
    pub request: StoredRequest,
    pub response: StoredResponse,
}

impl CacheEntry {
    pub(crate) fn size(&self) -> u64 {
        let body = self.response.body.as_ref().map_or(0, |b| b.len() as u64);
        let pad = if self.response.response_type == "opaque" {
            OPAQUE_PADDING_BYTES
        } else {
            0
        };
        body + pad + self.request.url.len() as u64 + 256
    }
}

#[derive(Default, Debug)]
pub struct CacheData {
    pub entries: Vec<CacheEntry>,
}

#[derive(Default, Debug)]
pub struct CacheStorageData {
    pub order: Vec<String>,
    pub caches: HashMap<String, Rc<RefCell<CacheData>>>,
}

impl CacheStorageData {
    pub(crate) fn total_size(&self) -> u64 {
        self.caches
            .values()
            .map(|c| c.borrow().entries.iter().map(|e| e.size()).sum::<u64>())
            .sum()
    }
    pub(crate) fn open(&mut self, name: &str) -> Rc<RefCell<CacheData>> {
        if let Some(c) = self.caches.get(name) {
            return c.clone();
        }
        let c = Rc::new(RefCell::new(CacheData::default()));
        self.caches.insert(name.to_string(), c.clone());
        self.order.push(name.to_string());
        c
    }
}

/// Engine-owned map: (browser context, origin) -> storage.
#[derive(Default, Debug)]
pub struct CacheMaps {
    map: HashMap<(String, String), Rc<RefCell<CacheStorageData>>>,
}

impl CacheMaps {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn storage(&mut self, context: &str, origin: &str) -> Rc<RefCell<CacheStorageData>> {
        self.map
            .entry((context.to_string(), origin.to_string()))
            .or_default()
            .clone()
    }
    pub fn drop_context(&mut self, context: &str) {
        self.map.retain(|(c, _), _| c != context);
    }
}

/// `(origin) -> storage` — the engine stamps the context.
pub type CacheHook = Rc<dyn Fn(&str) -> Rc<RefCell<CacheStorageData>>>;

#[derive(Clone, Copy, Default)]
pub(crate) struct MatchOptions {
    pub(crate) ignore_search: bool,
    pub(crate) ignore_method: bool,
    pub(crate) ignore_vary: bool,
}

pub(crate) fn header_get(headers: &[(String, String)], name: &str) -> Option<String> {
    let vals: Vec<&str> = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
        .collect();
    if vals.is_empty() {
        None
    } else {
        Some(vals.join(", "))
    }
}

pub(crate) fn url_key(url: &str, ignore_search: bool) -> String {
    let no_frag = url.split('#').next().unwrap_or(url);
    if ignore_search {
        no_frag.split('?').next().unwrap_or(no_frag).to_string()
    } else {
        no_frag.to_string()
    }
}

pub(crate) fn entry_matches(entry: &CacheEntry, query: &StoredRequest, opts: MatchOptions) -> bool {
    if !opts.ignore_method && query.method != "GET" {
        return false;
    }
    if url_key(&entry.request.url, opts.ignore_search)
        != url_key(&query.url, opts.ignore_search)
    {
        return false;
    }
    if !opts.ignore_vary {
        if let Some(vary) = header_get(&entry.response.headers, "vary") {
            for name in vary.split(',').map(|s| s.trim().to_ascii_lowercase()) {
                if name.is_empty() {
                    continue;
                }
                if name == "*" {
                    return false;
                }
                if header_get(&entry.request.headers, &name)
                    != header_get(&query.headers, &name)
                {
                    return false;
                }
            }
        }
    }
    true
}

pub(crate) fn validate_put(req: &StoredRequest, resp: &StoredResponse) -> Result<(), String> {
    if req.method != "GET" {
        return Err(format!(
            "Cache.put: request method {} is not GET",
            req.method
        ));
    }
    if !(req.url.starts_with("http://") || req.url.starts_with("https://")) {
        return Err("Cache.put: request URL scheme is not http/https".into());
    }
    if resp.status == 206 {
        return Err("Cache.put: partial response (206) cannot be cached".into());
    }
    if let Some(vary) = header_get(&resp.headers, "vary") {
        if vary.split(',').any(|s| s.trim() == "*") {
            return Err("Cache.put: response with Vary: * cannot be cached".into());
        }
    }
    Ok(())
}

/// Batch put (spec "batch cache operations"): validate ALL
/// first, quota-check the net size, then apply — a failure
/// anywhere leaves the cache untouched (atomic rollback).
pub(crate) fn batch_put(
    storage: &Rc<RefCell<CacheStorageData>>,
    cache: &Rc<RefCell<CacheData>>,
    pairs: Vec<(StoredRequest, StoredResponse)>,
) -> Result<(), (bool, String)> {
    // (is_quota, message)
    for (req, resp) in &pairs {
        validate_put(req, resp).map_err(|m| (false, m))?;
    }
    for i in 0..pairs.len() {
        for j in i + 1..pairs.len() {
            if url_key(&pairs[i].0.url, false) == url_key(&pairs[j].0.url, false) {
                return Err((
                    false,
                    "Cache.addAll: duplicate requests in batch".into(),
                ));
            }
        }
    }
    let removed: u64 = cache
        .borrow()
        .entries
        .iter()
        .filter(|e| {
            pairs
                .iter()
                .any(|(r, _)| entry_matches(e, r, MatchOptions::default()))
        })
        .map(|e| e.size())
        .sum();
    let added: u64 = pairs
        .iter()
        .map(|(r, s)| {
            CacheEntry {
                request: r.clone(),
                response: s.clone(),
            }
            .size()
        })
        .sum();
    let total = storage.borrow().total_size();
    if total - removed + added > CACHE_QUOTA_BYTES {
        return Err((true, "Cache quota exceeded".into()));
    }
    let mut c = cache.borrow_mut();
    c.entries.retain(|e| {
        !pairs
            .iter()
            .any(|(r, _)| entry_matches(e, r, MatchOptions::default()))
    });
    for (request, response) in pairs {
        c.entries.push(CacheEntry { request, response });
    }
    Ok(())
}

