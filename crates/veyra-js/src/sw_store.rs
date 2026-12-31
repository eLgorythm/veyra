//! M270 service-worker store: registrations + Cache Storage
//! partitions, disk-persisted per origin when a profile dir
//! is set (El 2026-12-30: disk, disableable per context,
//! automation default clean — no profile dir = memory only,
//! non-default contexts never touch disk unless explicitly
//! enabled). Ungated like `cache_storage` / `indexed_db`.
//!
//! On-disk format: two JSON files in the profile dir
//! (`service-workers.json`, `caches.json`), written
//! atomically (tmp + rename). Bodies are base64. A corrupt
//! or unreadable file loads as empty — never a crash, never
//! a guessed registration.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use crate::cache_storage::{CacheData, CacheEntry, CacheStorageData, StoredRequest, StoredResponse};
use crate::runtime::FetchHook;

#[derive(Clone, Debug, PartialEq)]
pub enum SwState {
    Installing,
    Waiting,
    Active,
    Redundant,
}

impl SwState {
    pub fn as_str(&self) -> &'static str {
        match self {
            SwState::Installing => "installing",
            SwState::Waiting => "waiting",
            SwState::Active => "activated",
            SwState::Redundant => "redundant",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SwRegistration {
    pub context: String,
    pub origin: String,
    pub scope: String,
    pub script_url: String,
    pub script_source: String,
    pub state: SwState,
    /// A newer script waiting for activation (update flow).
    pub waiting_source: Option<String>,
    pub update_via_cache: String,
}

#[derive(Clone, Debug)]
pub struct SwClient {
    pub id: String,
    pub context: String,
    pub url: String,
    pub tab_id: u64,
}

pub struct SwStore {
    pub profile_dir: Option<PathBuf>,
    /// Contexts explicitly opted OUT of disk persistence.
    /// No profile dir = automation default clean (memory
    /// only); an explicit profile dir persists, disableable
    /// per context here.
    pub disk_contexts: HashSet<String>,
    pub registrations: Vec<SwRegistration>,
    pub caches: HashMap<(String, String), Rc<RefCell<CacheStorageData>>>,
    pub clients: Vec<SwClient>,
    /// Network fetch (bypasses SW interception), installed
    /// by the engine; used for script fetch/update and the
    /// SW realm's own `fetch()`.
    pub network: Option<FetchHook>,
    pub next_client: u64,
    /// Pending page-side events: (context, origin, kind).
    /// kind: "controllerchange" | "updatefound" | message JSON.
    pub page_events: Vec<(String, String, String)>,
    /// Messages from SW to pages: (client_id or "", value).
    pub client_messages: Vec<(String, crate::indexed_db::IdbValue)>,
    /// Messages from pages to SW: (context, scope, client_id, value).
    pub sw_messages: Vec<(String, String, String, crate::indexed_db::IdbValue)>,
    /// Scopes whose waiting worker called skipWaiting().
    pub skip_waiting: HashSet<String>,
    dirty_caches: bool,
}

impl Default for SwStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SwStore {
    pub fn new() -> Self {
        SwStore {
            profile_dir: None,
            disk_contexts: HashSet::new(),
            registrations: Vec::new(),
            caches: HashMap::new(),
            clients: Vec::new(),
            network: None,
            next_client: 1,
            page_events: Vec::new(),
            client_messages: Vec::new(),
            sw_messages: Vec::new(),
            skip_waiting: HashSet::new(),
            dirty_caches: false,
        }
    }

    /// Effective persistence key: with a profile dir, all
    /// contexts share the profile partition (context ids are
    /// per-process random; the profile is the durable unit).
    /// Per-context opt-out keeps the raw context key.
    pub fn effective_context(&self, context: &str) -> String {
        if self.disk_enabled(context) {
            "profile".to_string()
        } else {
            context.to_string()
        }
    }

    pub fn disk_enabled(&self, context: &str) -> bool {
        self.profile_dir.is_some() && !self.disk_contexts.contains(context)
    }

    pub fn set_disk_enabled(&mut self, context: &str, enabled: bool) {
        if enabled {
            self.disk_contexts.remove(context);
        } else {
            self.disk_contexts.insert(context.to_string());
        }
    }

    /// Set the profile dir and load persisted state.
    pub fn set_profile_dir(&mut self, dir: PathBuf) {
        self.profile_dir = Some(dir);
        self.load();
    }

    pub fn cache_storage(
        &mut self,
        context: &str,
        origin: &str,
    ) -> Rc<RefCell<CacheStorageData>> {
        self.caches
            .entry((context.to_string(), origin.to_string()))
            .or_default()
            .clone()
    }

    pub fn mark_caches_dirty(&mut self) {
        self.dirty_caches = true;
    }

    pub fn registration(
        &self,
        context: &str,
        scope: &str,
    ) -> Option<&SwRegistration> {
        self.registrations
            .iter()
            .find(|r| r.context == context && r.scope == scope)
    }

    pub fn registration_mut(
        &mut self,
        context: &str,
        scope: &str,
    ) -> Option<&mut SwRegistration> {
        self.registrations
            .iter_mut()
            .find(|r| r.context == context && r.scope == scope)
    }

    /// Longest-scope active registration controlling `url`.
    pub fn controlling(&self, context: &str, url: &str) -> Option<&SwRegistration> {
        self.registrations
            .iter()
            .filter(|r| {
                r.context == context
                    && r.state == SwState::Active
                    && url.starts_with(&r.scope)
            })
            .max_by_key(|r| r.scope.len())
    }

    pub fn register_client(&mut self, context: &str, tab_id: u64, url: &str) -> String {
        if let Some(c) = self
            .clients
            .iter_mut()
            .find(|c| c.context == context && c.tab_id == tab_id)
        {
            c.url = url.to_string();
            return c.id.clone();
        }
        let id = format!("client-{}", self.next_client);
        self.next_client += 1;
        self.clients.push(SwClient {
            id: id.clone(),
            context: context.to_string(),
            url: url.to_string(),
            tab_id,
        });
        id
    }

    // ---- persistence ----

    fn write_atomic(&self, name: &str, text: &str) {
        let Some(dir) = &self.profile_dir else { return };
        let _ = std::fs::create_dir_all(dir);
        let tmp = dir.join(format!("{name}.tmp"));
        let dst = dir.join(name);
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &dst);
        }
    }

    pub fn save_registrations(&self) {
        if self.profile_dir.is_none() {
            return;
        }
        let regs: Vec<serde_json::Value> = self
            .registrations
            .iter()
            .filter(|r| self.disk_enabled(&r.context))
            .map(|r| {
                serde_json::json!({
                    "context": r.context, "origin": r.origin,
                    "scope": r.scope, "script_url": r.script_url,
                    "script_source": r.script_source,
                    "state": r.state.as_str(),
                    "waiting_source": r.waiting_source,
                    "update_via_cache": r.update_via_cache,
                })
            })
            .collect();
        self.write_atomic(
            "service-workers.json",
            &serde_json::json!({ "registrations": regs }).to_string(),
        );
    }

    pub fn save_caches(&mut self) {
        if self.profile_dir.is_none() || !self.dirty_caches {
            return;
        }
        self.dirty_caches = false;
        let mut origins = serde_json::Map::new();
        for ((context, origin), storage) in &self.caches {
            if !self.disk_enabled(context) {
                continue;
            }
            let storage = storage.borrow();
            let mut caches = serde_json::Map::new();
            for name in &storage.order {
                let Some(cache) = storage.caches.get(name) else { continue };
                let entries: Vec<serde_json::Value> = cache
                    .borrow()
                    .entries
                    .iter()
                    .map(|e| {
                        serde_json::json!({
                            "req_url": e.request.url,
                            "req_method": e.request.method,
                            "req_headers": e.request.headers,
                            "status": e.response.status,
                            "status_text": e.response.status_text,
                            "resp_url": e.response.url,
                            "resp_type": e.response.response_type,
                            "redirected": e.response.redirected,
                            "resp_headers": e.response.headers,
                            "body_b64": e.response.body.as_ref().map(|b| b64_encode(b)),
                        })
                    })
                    .collect();
                caches.insert(name.clone(), serde_json::Value::Array(entries));
            }
            origins.insert(
                format!("{context}\n{origin}"),
                serde_json::Value::Object(caches),
            );
        }
        self.write_atomic(
            "caches.json",
            &serde_json::json!({ "origins": origins }).to_string(),
        );
    }

    fn load(&mut self) {
        let Some(dir) = self.profile_dir.clone() else { return };
        if let Ok(text) = std::fs::read_to_string(dir.join("service-workers.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(regs) = v.get("registrations").and_then(|r| r.as_array()) {
                    for r in regs {
                        let get = |k: &str| {
                            r.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
                        };
                        let state = match get("state").as_str() {
                            "waiting" => SwState::Waiting,
                            "redundant" => continue,
                            _ => SwState::Active,
                        };
                        self.registrations.push(SwRegistration {
                            context: get("context"),
                            origin: get("origin"),
                            scope: get("scope"),
                            script_url: get("script_url"),
                            script_source: get("script_source"),
                            state,
                            waiting_source: r
                                .get("waiting_source")
                                .and_then(|x| x.as_str())
                                .map(|s| s.to_string()),
                            update_via_cache: {
                                let u = get("update_via_cache");
                                if u.is_empty() { "imports".into() } else { u }
                            },
                        });
                    }
                }
            }
        }
        if let Ok(text) = std::fs::read_to_string(dir.join("caches.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(origins) = v.get("origins").and_then(|o| o.as_object()) {
                    for (key, caches) in origins {
                        let Some((context, origin)) = key.split_once('\n') else {
                            continue;
                        };
                        let storage = self.cache_storage(context, origin);
                        let Some(caches) = caches.as_object() else { continue };
                        for (name, entries) in caches {
                            let cache = storage.borrow_mut().open(name);
                            let Some(entries) = entries.as_array() else { continue };
                            for e in entries {
                                let get = |k: &str| {
                                    e.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
                                };
                                let headers = |k: &str| -> Vec<(String, String)> {
                                    e.get(k)
                                        .and_then(|x| x.as_array())
                                        .map(|a| {
                                            a.iter()
                                                .filter_map(|p| {
                                                    let p = p.as_array()?;
                                                    Some((
                                                        p.first()?.as_str()?.to_string(),
                                                        p.get(1)?.as_str()?.to_string(),
                                                    ))
                                                })
                                                .collect()
                                        })
                                        .unwrap_or_default()
                                };
                                cache.borrow_mut().entries.push(CacheEntry {
                                    request: StoredRequest {
                                        url: get("req_url"),
                                        method: get("req_method"),
                                        headers: headers("req_headers"),
                                    },
                                    response: StoredResponse {
                                        status: e
                                            .get("status")
                                            .and_then(|x| x.as_u64())
                                            .unwrap_or(200) as u16,
                                        status_text: get("status_text"),
                                        url: get("resp_url"),
                                        response_type: get("resp_type"),
                                        redirected: e
                                            .get("redirected")
                                            .and_then(|x| x.as_bool())
                                            .unwrap_or(false),
                                        headers: headers("resp_headers"),
                                        body: e
                                            .get("body_b64")
                                            .and_then(|x| x.as_str())
                                            .and_then(b64_decode),
                                    },
                                });
                            }
                            let _ = CacheData::default();
                        }
                    }
                }
            }
        }
    }
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(B64[(b[0] >> 2) as usize] as char);
        out.push(B64[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn b64_decode(text: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::new();
    for c in text.bytes() {
        if c == b'=' {
            break;
        }
        vals.push(B64.iter().position(|&x| x == c)? as u8);
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        out.push((chunk[0] << 2) | (chunk[1] >> 4));
        if chunk.len() > 2 {
            out.push(((chunk[1] & 15) << 4) | (chunk[2] >> 2));
        }
        if chunk.len() > 3 {
            out.push(((chunk[2] & 3) << 6) | chunk[3]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_round_trip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"hello world\x00\xff"] {
            assert_eq!(b64_decode(&b64_encode(data)).unwrap(), data);
        }
    }

    #[test]
    fn disk_round_trip_registrations_and_caches() {
        let dir = std::env::temp_dir().join(format!("veyra-sw-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = SwStore::new();
        store.set_profile_dir(dir.clone());
        store.registrations.push(SwRegistration {
            context: "default".into(),
            origin: "http://127.0.0.1:9".into(),
            scope: "http://127.0.0.1:9/".into(),
            script_url: "http://127.0.0.1:9/sw.js".into(),
            script_source: "self.addEventListener('fetch',()=>{})".into(),
            state: SwState::Active,
            waiting_source: None,
            update_via_cache: "imports".into(),
        });
        store.save_registrations();
        let storage = store.cache_storage("default", "http://127.0.0.1:9");
        let cache = storage.borrow_mut().open("v1");
        cache.borrow_mut().entries.push(CacheEntry {
            request: StoredRequest {
                url: "http://127.0.0.1:9/a".into(),
                method: "GET".into(),
                headers: vec![],
            },
            response: StoredResponse {
                status: 200,
                status_text: "OK".into(),
                url: "http://127.0.0.1:9/a".into(),
                response_type: "basic".into(),
                redirected: false,
                headers: vec![("content-type".into(), "text/plain".into())],
                body: Some(b"cached".to_vec()),
            },
        });
        store.mark_caches_dirty();
        store.save_caches();

        let mut store2 = SwStore::new();
        store2.set_profile_dir(dir.clone());
        assert_eq!(store2.registrations.len(), 1);
        assert_eq!(store2.registrations[0].state, SwState::Active);
        let storage2 = store2.cache_storage("default", "http://127.0.0.1:9");
        let cache2 = storage2.borrow().caches.get("v1").unwrap().clone();
        assert_eq!(cache2.borrow().entries.len(), 1);
        assert_eq!(
            cache2.borrow().entries[0].response.body.as_deref(),
            Some(&b"cached"[..])
        );
        // Per-context opt-out.
        store2.set_disk_enabled("ctx-1", false);
        assert!(!store2.disk_enabled("ctx-1"));
        assert!(store2.disk_enabled("default"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
