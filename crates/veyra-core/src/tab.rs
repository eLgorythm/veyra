//! A browser tab: one document, one per-tab history.

use veyra_dom::Document;
use veyra_html::parse_document;

use crate::history::{History, HistoryEntry};

/// One tab. The document is `None` until content is loaded.
#[derive(Debug)]
pub struct Tab {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub document: Option<Document>,
    pub loading: bool,
    pub history: History,
    last_html: Option<String>,
    /// The CDP browser context this tab belongs to (M40).
    /// `"default"` for the initial tab and every tab created
    /// without a context; `Target.createBrowserContext` mints
    /// `"ctx-N"` ids for the rest. The tag is routing only —
    /// contexts share the engine (same cookies, same storage,
    /// no isolation; recorded in TOUCH_EVALUATION.md §3).
    pub browser_context_id: String,
}

impl Tab {
    pub fn new(id: u64) -> Self {
        Self::new_in_context(id, "default")
    }

    /// A tab in the given CDP browser context (M40).
    pub fn new_in_context(id: u64, browser_context_id: &str) -> Self {
        Tab {
            id,
            url: "about:blank".to_string(),
            title: String::new(),
            document: None,
            loading: false,
            history: History::new(),
            last_html: None,
            browser_context_id: browser_context_id.to_string(),
        }
    }

    /// Title for display: the document title, or the URL when empty.
    pub fn title_or_url(&self) -> &str {
        if self.title.is_empty() {
            &self.url
        } else {
            &self.title
        }
    }

    /// Load HTML source into this tab and push a history entry.
    pub fn load_html(&mut self, url: &str, html: &str) {
        let output = parse_document(html);
        let mut document = output.document;
        document.url = Some(url.to_string());
        self.title = document.title();
        self.url = url.to_string();
        self.document = Some(document);
        self.loading = false;
        self.last_html = Some(html.to_string());
        self.history.push(HistoryEntry {
            url: self.url.clone(),
            title: self.title.clone(),
            html: self.last_html.clone(),
            policy: None,
        });
    }

    /// Load HTML source into this tab, replacing the CURRENT
    /// history entry instead of pushing (M52: history traversal
    /// and reload-by-replace). The document, title, url and
    /// `last_html` are exactly as in `load_html`; only the
    /// history write differs.
    pub fn load_html_no_push(&mut self, url: &str, html: &str) {
        let output = parse_document(html);
        let mut document = output.document;
        document.url = Some(url.to_string());
        self.title = document.title();
        self.url = url.to_string();
        self.document = Some(document);
        self.loading = false;
        self.last_html = Some(html.to_string());
        // M202: preserve the outgoing entry's header policy
        // across the replace (traversal/reload re-stamp it
        // from the response when there is one).
        let policy = self.history.current().and_then(|e| e.policy.clone());
        self.history.replace_current(HistoryEntry {
            url: self.url.clone(),
            title: self.title.clone(),
            html: self.last_html.clone(),
            policy,
        });
    }

    /// Re-parse the current document source without pushing history.
    pub fn reload(&mut self) -> bool {
        let Some(html) = self.last_html.clone() else {
            return false;
        };
        let output = parse_document(&html);
        let mut document = output.document;
        document.url = Some(self.url.clone());
        self.title = document.title();
        self.document = Some(document);
        self.loading = false;
        let policy = self.history.current().and_then(|e| e.policy.clone());
        self.history.replace_current(HistoryEntry {
            url: self.url.clone(),
            title: self.title.clone(),
            html: Some(html),
            policy,
        });
        true
    }

    /// Restore a history entry (back/forward) without pushing.
    pub fn restore_entry(&mut self, entry: &HistoryEntry) {
        match &entry.html {
            Some(html) => {
                let output = parse_document(html);
                let mut document = output.document;
                document.url = Some(entry.url.clone());
                self.title = document.title();
                self.document = Some(document);
                self.last_html = Some(html.clone());
            }
            None => {
                // Network entries cannot be restored yet (Phase 3/4).
                self.title = entry.title.clone();
                self.document = None;
                self.last_html = None;
            }
        }
        self.url = entry.url.clone();
        self.loading = false;
    }

    /// Install a live document restored from the bfcache
    /// (M181): document/url/title/last_html move together, so
    /// a core `reload()` re-parses THIS entry's source.
    pub fn restore_live(
        &mut self,
        document: Document,
        url: String,
        title: String,
        html: Option<String>,
    ) {
        self.document = Some(document);
        self.url = url;
        self.title = title;
        self.last_html = html;
        self.loading = false;
    }

    pub fn stop(&mut self) {
        self.loading = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_sets_title_and_history() {
        let mut tab = Tab::new(1);
        tab.load_html("about:blank", "<title>Hi</title><p>x</p>");
        assert_eq!(tab.title, "Hi");
        assert_eq!(tab.history.len(), 1);
        assert!(tab.reload());
        assert_eq!(tab.history.len(), 1); // reload replaces, not pushes
        assert_eq!(tab.title_or_url(), "Hi");
    }

    /// M52: `load_html_no_push` replaces the current entry —
    /// the length never grows and the forward stack survives.
    #[test]
    fn load_html_no_push_replaces_instead_of_pushing() {
        let mut tab = Tab::new(1);
        tab.load_html("about:blank", "<title>A</title><p>a</p>");
        tab.load_html("about:blank", "<title>B</title><p>b</p>");
        tab.load_html("about:blank", "<title>C</title><p>c</p>");
        assert_eq!(tab.history.len(), 3);
        assert!(tab.history.go_to(1));
        tab.load_html_no_push("about:blank", "<title>B2</title><p>b2</p>");
        assert_eq!(tab.history.len(), 3); // no push
        assert_eq!(tab.title, "B2");
        assert!(tab.history.can_go_forward()); // "C" still there
        // `go_to` moves the index only — the tab's document is
        // restored by the caller's load, not by the index move.
        assert!(tab.history.go_to(2));
        assert_eq!(tab.history.current().unwrap().title, "C");
        assert_eq!(tab.history.current().unwrap().url, "about:blank");
    }
}
