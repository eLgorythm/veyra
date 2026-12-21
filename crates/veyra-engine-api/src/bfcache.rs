//! bfcache Tier 1 (M181, chain item 24): park the live
//! (Document, TabJs) pair when navigating away from a history
//! entry and restore it on traversal — no re-parse, no script
//! re-run, JS/DOM/form state survives back/forward.
//!
//! The parking store lives in `Engine`, keyed by tab id, each
//! tab holding at most `BFCACHE_CAP` parked pages (LRU evict →
//! honest fallback to the reload path). Eligibility is the
//! explicit Tier 1 subset: the entry's html is still stored
//! and a live document exists. Full spec eligibility
//! (no-store, unload handlers, open WS/EventSource) is out of
//! scope and recorded as a deviation in the eval §6.
//!
//! Timers freeze naturally: a parked runtime is never ticked.
//! On restore they resume from schedule (a timer that fell
//! due while parked fires on the next tick).

use super::*;

/// Parked pages kept per tab (M181). One Boa runtime + DOM is
/// far heavier than the 1.1 MB html basis of the M47 history
/// cap; 2 is the honest Tier 1 number.
pub(crate) const BFCACHE_CAP: usize = 2;

/// What kind of load `load_html_impl` is about to run — set by
/// the caller in `Engine::next_load_kind`, consumed (taken) at
/// the top of `load_html_impl`. Drives the park / pagehide /
/// pageshow behaviour of the load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadKind {
    /// A new history entry is pushed: park the current
    /// document under its index, drop parked forward entries.
    Push,
    /// The current entry is replaced (`location.replace`):
    /// the old document is discarded, never parked.
    Replace,
    /// Reload: always fresh, never restores; the parked copy
    /// of the current index is dropped.
    Reload,
    /// `document.write` rewrite / `Page.setDocumentContent`:
    /// not a navigation away — no park, no pagehide/pageshow.
    Rewrite,
    /// History traversal whose old document was already
    /// parked by `navigate_to_history_entry_with_loader`
    /// (the index has already moved by load time).
    Traversal,
}

/// One parked page: the live document + per-tab JS state of a
/// history entry, plus the url/title to restore onto the tab.
pub(crate) struct ParkedPage {
    pub(crate) index: usize,
    pub(crate) document: Document,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) html: Option<String>,
    pub(crate) tab_js: TabJs,
}

impl Engine {
    /// Fire `pagehide` on the active tab's runtime (M181).
    /// No-op without a runtime.
    pub(crate) fn dispatch_pagehide(&mut self, tab_id: u64, persisted: bool) {
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(mut rt) = tab.runtime_mut() {
                rt.dispatch_page_transition("pagehide", persisted);
            }
        }
    }

    /// Fire `pageshow` on the active tab's runtime (M181).
    pub(crate) fn dispatch_pageshow(&mut self, tab_id: u64, persisted: bool) {
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(mut rt) = tab.runtime_mut() {
                rt.dispatch_page_transition("pageshow", persisted);
            }
        }
    }

    /// Tier 1 eligibility (M181): the entry's html is still
    /// stored, a live document exists, and it is not the
    /// initial empty `about:blank` (parking it would waste a
    /// cap slot on a document with no state).
    fn bfcache_eligible(&self, tab_id: u64, index: usize) -> bool {
        let Some(tab) = self.browser.tabs().iter().find(|t| t.id == tab_id) else {
            return false;
        };
        if tab.document.is_none() {
            return false;
        }
        if tab.url == "about:blank" && tab.title.is_empty() {
            return false;
        }
        tab.history
            .entries()
            .get(index)
            .is_some_and(|e| e.html.is_some())
    }

    /// Park the tab's current document under history `index`
    /// (M181), firing `pagehide` first (`persisted` = whether
    /// it actually parked). Returns whether it parked.
    ///
    /// The live `TabJs` moves into the parking store; a
    /// placeholder takes its place carrying the loader id /
    /// network log / touch / timezone / console the next
    /// `setup_js_for` must preserve (the M161 console rule:
    /// the placeholder has no runtime, so the console travels
    /// in `TabJs::preserved_console`).
    ///
    /// `truncate_forward` (push navigation): parked entries
    /// past `index` are dropped — the push truncates the
    /// forward stack they belong to.
    pub(crate) fn park_current_document(
        &mut self,
        tab_id: u64,
        index: usize,
        truncate_forward: bool,
    ) -> bool {
        let has_document = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == tab_id)
            .is_some_and(|t| t.document.is_some());
        if !has_document {
            return false;
        }
        let eligible = self.bfcache_eligible(tab_id, index);
        self.dispatch_pagehide(tab_id, eligible);
        if !eligible {
            return false;
        }
        // Capture document + url/title off the tab.
        // Parking only ever happens on the active tab
        // (every navigation path switches first).
        debug_assert_eq!(self.browser.active_tab().id, tab_id);
        let (document, url, title) = {
            let tab = self.browser.active_tab_mut();
            let Some(document) = tab.document.take() else {
                return false;
            };
            (document, tab.url.clone(), tab.title.clone())
        };
        let tab_js = self
            .js_runtimes
            .remove(&tab_id)
            .unwrap_or_else(TabJs::new_empty);
        // Placeholder for the incoming document's setup.
        let mut placeholder = TabJs::new_empty();
        placeholder.current_loader_id = tab_js.current_loader_id.clone();
        placeholder.max_touch_points = tab_js.max_touch_points;
        placeholder.timezone_override = tab_js.timezone_override.clone();
        placeholder.preserved_console = tab_js
            .runtime_ref()
            .map(|rt| rt.console_logs().to_vec())
            .unwrap_or_default();
        self.js_runtimes.insert(tab_id, placeholder);

        // M182: parked frame contexts leave the automation
        // tree — announce Destroyed (and unroute) now; restore
        // re-announces Created with the same ids. Without
        // this, Puppeteer-BiDi navigation away from a
        // frameset/iframe page never completes (stale child
        // contexts). dispose_parked suppresses its Destroyed
        // for frames no longer routed.
        for info in frame_infos_of(&tab_js, tab_id) {
            self.frame_hosts.remove(&info.frame_id);
            self.frame_events.push(FrameEvent::Destroyed {
                frame_id: info.frame_id,
                tab_id,
            });
        }
        let html = self
            .browser
            .active_tab()
            .history
            .entries()
            .get(index)
            .and_then(|e| e.html.clone());
        let parked = ParkedPage {
            index,
            document,
            url,
            title,
            html,
            tab_js,
        };
        let mut evicted: Vec<ParkedPage> = Vec::new();
        {
            let store = self.bfcache.entry(tab_id).or_default();
            // Same index re-parked (back→forward→back): the
            // older copy is superseded.
            if let Some(pos) = store.iter().position(|p| p.index == index) {
                evicted.push(store.remove(pos));
            }
            if truncate_forward {
                let mut i = 0;
                while i < store.len() {
                    if store[i].index > index {
                        evicted.push(store.remove(i));
                    } else {
                        i += 1;
                    }
                }
            }
            store.push(parked);
            while store.len() > BFCACHE_CAP {
                evicted.push(store.remove(0));
            }
        }
        for page in evicted {
            self.dispose_parked(tab_id, page);
        }
        true
    }

    /// Drop the parked copy of `index` (replace / reload —
    /// M181: the entry's document is being replaced, a parked
    /// copy would restore stale state).
    pub(crate) fn drop_parked_at(&mut self, tab_id: u64, index: usize) {
        let removed = self
            .bfcache
            .get_mut(&tab_id)
            .and_then(|store| {
                store
                    .iter()
                    .position(|p| p.index == index)
                    .map(|pos| store.remove(pos))
            });
        if let Some(page) = removed {
            self.dispose_parked(tab_id, page);
        }
    }

    /// Whether a parked page exists for (tab, index).
    pub(crate) fn has_parked(&self, tab_id: u64, index: usize) -> bool {
        self.bfcache
            .get(&tab_id)
            .is_some_and(|store| store.iter().any(|p| p.index == index))
    }

    /// Restore the parked page for (tab, index) as the tab's
    /// live document (M181). The caller has already parked
    /// the outgoing document and called `begin_navigation`
    /// (the placeholder carries the new loader id). Fires the
    /// commit + DCL milestones so CDP/BiDi see a navigation;
    /// `pageshow` is left to the caller (it must follow
    /// `popstate` — see `pending_pageshow`).
    pub(crate) fn restore_parked(&mut self, tab_id: u64, index: usize) -> Option<String> {
        let page = {
            let store = self.bfcache.get_mut(&tab_id)?;
            let pos = store.iter().position(|p| p.index == index)?;
            store.remove(pos)
        };
        // Session state travels from the placeholder (the
        // outgoing document's TabJs after parking).
        let placeholder = self
            .js_runtimes
            .remove(&tab_id)
            .unwrap_or_else(TabJs::new_empty);
        let mut tab_js = page.tab_js;
        tab_js.current_loader_id = placeholder.current_loader_id;
        tab_js.network_log = placeholder.network_log;
        tab_js.max_touch_points = placeholder.max_touch_points;
        tab_js.timezone_override = placeholder.timezone_override;
        if let Some(mut rt) = tab_js.runtime_mut() {
            // Console watermark continuity (M161 rule): the
            // restored realm adopts the outgoing console log
            // so the actor's positional diff stays exact.
            rt.restore_console_logs(placeholder.preserved_console);
            rt.set_ready_state(ReadyState::Complete);
            // History cells are snapshots from setup time;
            // the stack may have grown while parked.
            let history = &self.browser.active_tab().history;
            rt.set_history_length(history.len());
            rt.set_history_index(index);
            let state = self
                .history_states
                .get(&tab_id)
                .and_then(|v| v.get(index))
                .cloned()
                .flatten();
            rt.set_history_state(state);
        }
        debug_assert_eq!(self.browser.active_tab().id, tab_id);
        {
            let tab = self.browser.active_tab_mut();
            tab.restore_live(
                page.document,
                page.url.clone(),
                page.title.clone(),
                page.html.clone(),
            );
        }
        // M182: re-announce the restored frame contexts
        // (same ids as before parking).
        let restored_frames = frame_infos_of(&tab_js, tab_id);
        self.js_runtimes.insert(tab_id, tab_js);
        for info in restored_frames {
            self.frame_hosts.insert(info.frame_id, tab_id);
            self.frame_events.push(FrameEvent::Created(info.clone()));
            self.frame_events.push(FrameEvent::Navigated {
                info,
                initial: true,
            });
        }
        self.mark_style_dirty();
        if tab_id == self.browser.active_tab().id {
            self.canvas_tab = None;
            self.paint_engine.set_canvas_bitmaps(HashMap::new());
        }
        self.fire_navigation_committed(&page.url);
        let loader_id = self.current_loader_id().to_string();
        self.fire_milestone(NavigationMilestone::DomContentLoaded {
            loader_id,
            url: page.url.clone(),
        });
        Some(page.title)
    }

    /// Dispose a parked page that will never restore (evict /
    /// truncate / replace / tab close — M181): release every
    /// realm (M47 discipline), record worker/frame `Destroyed`
    /// events, prune the routing maps.
    pub(crate) fn dispose_parked(&mut self, tab_id: u64, page: ParkedPage) {
        let mut tab_js = page.tab_js;
        let mut released = false;
        // Workers.
        let worker_ids: Vec<u64> = tab_js.worker_runtimes.keys().copied().collect();
        for worker_id in &worker_ids {
            if let Some(w) = tab_js.worker_runtimes.remove(worker_id) {
                let target_id = w.target_id;
                w.runtime.borrow_mut().release_document();
                self.worker_target_ids.remove(&target_id);
                released = true;
                self.worker_events.push(WorkerEvent::Destroyed {
                    tab_id,
                    worker_id: *worker_id,
                    target_id,
                });
            }
        }
        if !worker_ids.is_empty() {
            self.worker_hosts
                .retain(|id, _| !worker_ids.contains(id));
        }
        // Frames (M179 registry parks with the TabJs).
        {
            let mut registry = tab_js.frames.registry.borrow_mut();
            let mut ids: Vec<u64> = registry.frames.keys().copied().collect();
            ids.sort_unstable();
            let entries: Vec<(u64, veyra_js::FrameEntry)> = ids
                .iter()
                .filter_map(|id| registry.frames.remove(id).map(|e| (*id, e)))
                .collect();
            registry.by_node.clear();
            drop(registry);
            for (frame_id, entry) in entries {
                entry.runtime.borrow_mut().release_document();
                // M182: frames of a parked page were already
                // announced Destroyed at park time.
                if self.frame_hosts.remove(&frame_id).is_some() {
                    self.frame_events
                        .push(FrameEvent::Destroyed { frame_id, tab_id });
                }
                released = true;
            }
        }
        if let Some(mut rt) = tab_js.runtime_mut() {
            rt.release_document();
            released = true;
        }
        for mut rt in tab_js.sandbox_runtimes.values().map(|rc| rc.borrow_mut()) {
            rt.release_document();
            released = true;
        }
        drop(tab_js);
        drop(page.document);
        if released {
            veyra_js::force_collect();
        }
    }

    /// Drop every parked page of a tab (tab close — M181).
    pub(crate) fn drop_bfcache_of_tab(&mut self, tab_id: u64) {
        if let Some(store) = self.bfcache.remove(&tab_id) {
            for page in store {
                self.dispose_parked(tab_id, page);
            }
        }
    }
}

/// Frame infos of a (possibly parked) TabJs registry (M182).
fn frame_infos_of(tab_js: &TabJs, tab_id: u64) -> Vec<FrameInfo> {
    let registry = tab_js.frames.registry.borrow();
    let mut infos: Vec<FrameInfo> = registry
        .frames
        .iter()
        .map(|(id, entry)| FrameInfo {
            frame_id: *id,
            tab_id,
            parent_frame_id: entry.parent.unwrap_or(0),
            url: entry.url.clone(),
            name: entry.name.clone(),
            generation: entry.generation,
        })
        .collect();
    infos.sort_by_key(|info| info.frame_id);
    infos
}
