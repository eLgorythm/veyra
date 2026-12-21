//! Navigation history: an index-based back/forward stack.

/// Maximum history entries that keep their document source
/// (M47 Phase 3). Measured: Wikipedia's HTML is 1,142,843 bytes
/// per entry; 20 entries bound retained history HTML to ~22 MB
/// worst-case for such pages (typical pages are far smaller:
/// example.com 577 B, Hacker News 34 KB), while keeping 20
/// steps of back history. Older entries keep url/title —
/// `restore_entry` on one yields a title-only tab (document
/// `None`), the same honest state as an entry that was never
/// stored, never a stale document.
pub const MAX_HISTORY_HTML_ENTRIES: usize = 20;

/// M203 (A200-H8): maximum session-history entries per tab.
/// A `pushState` loop (or navigation loop) used to grow the
/// entry vec without bound; beyond this the OLDEST entries
/// are dropped (the Chrome session-history shape — `len()`
/// stops growing, the current entry is always kept). 1000 is
/// far beyond any real session's back-stack depth.
pub const MAX_HISTORY_ENTRIES: usize = 1000;

/// M206 (A200-M33): maximum total stored bytes per history
/// (url + title + html + policy payload, see
/// [`HistoryEntry::stored_bytes`]). The entry-count caps
/// alone did not bound memory: one entry's html (or a
/// `pushState` url/title) can be arbitrarily large, and
/// 20 retained html documents of a multi-MB page already
/// exceed any sane budget. 32 MiB keeps the M47 shape
/// (20 × ~1.1 MB Wikipedia ≈ 22 MB) intact for ordinary
/// pages. Past the cap, [`History::trim_to_byte_cap`]
/// strips the OLDEST entries' html first (url/title stay,
/// the M47 honest state), then drops the oldest entries;
/// the current entry is never dropped, and a single
/// current entry whose url/title alone exceed the cap is
/// kept intact (its identity is not truncatable) — the
/// only way `total_bytes()` can exceed the cap.
pub const MAX_HISTORY_TOTAL_BYTES: usize = 32 * 1024 * 1024;

/// One history entry. `html` is the document source at load
/// time — `Tab::load_html` stores it for every navigation
/// (local AND network), because back/forward restores the
/// document from it. Entries older than the last
/// `MAX_HISTORY_HTML_ENTRIES` have `html: None` (M47 Phase 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub html: Option<String>,
    /// M202: the document's header security policy, stored
    /// per entry so history traversal restores it (meta CSP
    /// is re-merged from the stored HTML on each load, so
    /// only the header policy is kept here). `None` = the
    /// entry was not loaded over HTTP (or pre-M202 shape).
    pub policy: Option<crate::policy::DocumentPolicy>,
}

impl HistoryEntry {
    /// M206 (A200-M33): stored payload bytes of this entry
    /// (string lengths; allocator overhead excluded — this
    /// is a budget accounting, not an exact heap measure).
    pub fn stored_bytes(&self) -> usize {
        let mut n = self.url.len() + self.title.len();
        if let Some(html) = &self.html {
            n += html.len();
        }
        if let Some(policy) = &self.policy {
            for csp in &policy.csp {
                for (name, tokens) in &csp.directives {
                    n += name.len() + tokens.iter().map(|t| t.len()).sum::<usize>();
                }
            }
            for (feature, tokens) in &policy.permissions {
                n += feature.len() + tokens.iter().map(|t| t.len()).sum::<usize>();
            }
            n += policy.referrer_policy.as_ref().map_or(0, |s| s.len());
            n += policy.x_frame_options.as_ref().map_or(0, |s| s.len());
            for (group, url) in &policy.reporting_endpoints {
                n += group.len() + url.len();
            }
        }
        n
    }
}

#[derive(Debug, Clone, Default)]
pub struct History {
    entries: Vec<HistoryEntry>,
    /// Index of the current entry; `None` when empty.
    index: Option<usize>,
    /// M203: cumulative count of oldest entries dropped by
    /// the `MAX_HISTORY_ENTRIES` cap. The engine's parallel
    /// `history_states` vector diffs this to stay aligned
    /// when entries shift under it.
    dropped_total: usize,
}

impl History {
    pub fn new() -> Self {
        History::default()
    }

    /// Push a new entry, dropping any forward entries.
    /// (M47 Phase 3: only the last `MAX_HISTORY_HTML_ENTRIES`
    /// entries keep their HTML — older entries drop it, so a
    /// long session's history HTML is bounded instead of
    /// growing ~1.1 MB per Wikipedia navigation forever.
    /// `len()` is unaffected: the entries still exist, with
    /// url/title intact.)
    pub fn push(&mut self, entry: HistoryEntry) {
        if let Some(index) = self.index {
            self.entries.truncate(index + 1);
        }
        self.entries.push(entry);
        self.index = Some(self.entries.len() - 1);
        // M203 A200-H8: cap total entries, dropping oldest.
        // The current entry is the just-pushed last one, so
        // dropping from the front can never remove it.
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            let excess = self.entries.len() - MAX_HISTORY_ENTRIES;
            self.entries.drain(..excess);
            self.dropped_total += excess;
            self.index = Some(self.entries.len() - 1);
        }
        if self.entries.len() > MAX_HISTORY_HTML_ENTRIES {
            let keep_from = self.entries.len() - MAX_HISTORY_HTML_ENTRIES;
            for e in &mut self.entries[..keep_from] {
                e.html = None;
            }
        }
        // M206 A200-M33: total-byte cap (see the constant).
        self.trim_to_byte_cap();
    }

    /// Replace the current entry (used by reload).
    pub fn replace_current(&mut self, entry: HistoryEntry) {
        match self.index {
            Some(index) => {
                self.entries[index] = entry;
                // M206 A200-M33: a reload can also blow the
                // byte budget; trim the same way `push` does.
                self.trim_to_byte_cap();
            }
            None => self.push(entry),
        }
    }

    /// M206 (A200-M33): enforce [`MAX_HISTORY_TOTAL_BYTES`].
    /// Sacrifice order, oldest first: (1) strip html from
    /// the oldest non-current entry that still has it,
    /// (2) strip the current entry's html, (3) drop the
    /// oldest entry (front — `dropped_total` counts it so
    /// the engine's parallel state vector stays aligned),
    /// (4) when the current entry IS the oldest, drop the
    /// farthest forward entry instead (end-drop: the state
    /// vector's resize truncates the same end, so no
    /// `dropped_total` increment). The current entry itself
    /// is never dropped and `index` is adjusted on every
    /// front-drop, so it always points at the same entry.
    fn trim_to_byte_cap(&mut self) {
        let mut total = self.total_bytes();
        while total > MAX_HISTORY_TOTAL_BYTES {
            let current = self.index.unwrap_or(usize::MAX);
            // (1) oldest non-current html.
            let strip = self
                .entries
                .iter()
                .enumerate()
                .position(|(i, e)| i != current && e.html.is_some())
                .or_else(|| {
                    // (2) only the current entry has html left.
                    self.entries
                        .get(current)
                        .filter(|e| e.html.is_some())
                        .map(|_| current)
                });
            if let Some(i) = strip {
                if let Some(html) = self.entries[i].html.take() {
                    total -= html.len();
                }
                continue;
            }
            if self.entries.len() <= 1 {
                // Single current entry, url/title alone over
                // cap: kept intact (see the constant doc).
                break;
            }
            if current > 0 {
                // (3) drop oldest; current shifts down one.
                total -= self.entries[0].stored_bytes();
                self.entries.remove(0);
                self.dropped_total += 1;
                self.index = Some(current - 1);
            } else {
                // (4) current is oldest: drop farthest forward.
                let last = self.entries.pop().expect("len > 1 checked");
                total -= last.stored_bytes();
            }
        }
    }

    /// M206 (A200-M33): total stored payload bytes.
    pub fn total_bytes(&self) -> usize {
        self.entries.iter().map(|e| e.stored_bytes()).sum()
    }

    /// Jump directly to `index` (M52: `navigateToHistoryEntry`
    /// resolves the entry id as the index). Bounds-checked:
    /// `false` when out of range, index untouched. Cleaner than
    /// stepping `back()`/`forward()` N times, and the forward
    /// stack is preserved — only a later `push` truncates it.
    pub fn go_to(&mut self, index: usize) -> bool {
        if index < self.entries.len() {
            self.index = Some(index);
            true
        } else {
            false
        }
    }

    /// Index of the current entry; `None` when empty.
    pub fn current_index(&self) -> Option<usize> {
        self.index
    }

    /// All entries, oldest first (read-only view for the CDP
    /// `Page.getNavigationHistory` surface, M52).
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// M202: stamp the header policy onto the current entry.
    pub fn set_current_policy(
        &mut self,
        policy: Option<crate::policy::DocumentPolicy>,
    ) {
        if let Some(index) = self.index {
            if let Some(entry) = self.entries.get_mut(index) {
                entry.policy = policy;
            }
        }
    }

    pub fn current(&self) -> Option<&HistoryEntry> {
        self.index.and_then(|i| self.entries.get(i))
    }

    pub fn back(&mut self) -> Option<&HistoryEntry> {
        match self.index {
            Some(index) if index > 0 => {
                self.index = Some(index - 1);
                self.current()
            }
            _ => None,
        }
    }

    pub fn forward(&mut self) -> Option<&HistoryEntry> {
        match self.index {
            Some(index) if index + 1 < self.entries.len() => {
                self.index = Some(index + 1);
                self.current()
            }
            _ => None,
        }
    }

    pub fn can_go_back(&self) -> bool {
        matches!(self.index, Some(index) if index > 0)
    }

    pub fn can_go_forward(&self) -> bool {
        match self.index {
            Some(index) => index + 1 < self.entries.len(),
            None => false,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Total bytes of stored history HTML (the unbounded part of
    /// history: url/title are small, the document source is not).
    /// M47 Phase 3: the diagnostic for the history-HTML cap.
    pub fn html_bytes(&self) -> usize {
        self.entries
            .iter()
            .filter_map(|e| e.html.as_ref().map(|h| h.len()))
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.index = None;
    }

    /// M203: cumulative oldest-entries dropped by the cap
    /// (see the field doc).
    pub fn dropped_total(&self) -> usize {
        self.dropped_total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(url: &str) -> HistoryEntry {
        HistoryEntry {
            url: url.to_string(),
            title: String::new(),
            html: None,
            policy: None,
        }
    }

    #[test]
    fn back_forward_and_truncate() {        let mut history = History::new();
        history.push(entry("a"));
        history.push(entry("b"));
        history.push(entry("c"));
        assert_eq!(history.current().unwrap().url, "c");
        assert_eq!(history.back().unwrap().url, "b");
        assert_eq!(history.back().unwrap().url, "a");
        assert!(history.back().is_none());
        assert_eq!(history.forward().unwrap().url, "b");
        history.push(entry("d"));
        assert_eq!(history.len(), 3); // "c" was dropped
        assert!(!history.can_go_forward());
    }

    /// M52: `go_to` jumps directly, bounds-checked; the
    /// forward stack survives the jump and is only truncated
    /// by the NEXT push.
    #[test]
    fn go_to_jumps_and_bounds_check() {
        let mut history = History::new();
        history.push(entry("a"));
        history.push(entry("b"));
        history.push(entry("c"));
        assert_eq!(history.current_index(), Some(2));
        assert!(history.go_to(0));
        assert_eq!(history.current().unwrap().url, "a");
        assert_eq!(history.current_index(), Some(0));
        assert!(history.can_go_forward());
        assert!(!history.go_to(3));
        assert!(!history.go_to(99));
        assert_eq!(history.current_index(), Some(0)); // untouched
        assert!(history.go_to(2));
        assert_eq!(history.current().unwrap().url, "c");
        // A push after jumping back truncates forward entries.
        assert!(history.go_to(1));
        history.push(entry("d"));
        assert_eq!(history.len(), 3); // "c" dropped
        assert_eq!(history.current().unwrap().url, "d");
        assert!(!history.can_go_forward());
        // Empty history: every go_to fails.
        let mut empty = History::new();
        assert!(!empty.go_to(0));
        assert_eq!(empty.current_index(), None);
    }

    /// M47 Phase 3: only the last `MAX_HISTORY_HTML_ENTRIES`
    /// entries keep their HTML; `len()` is unaffected and the
    /// stripped entries still carry url/title.
    #[test]
    fn html_kept_only_for_last_n_entries() {
        let mut history = History::new();
        for i in 0..MAX_HISTORY_HTML_ENTRIES + 1 {
            history.push(HistoryEntry {
                url: format!("https://example.com/{i}"),
                title: format!("page {i}"),
                html: Some("x".repeat(100)),
                policy: None,
            });
        }
        assert_eq!(history.len(), MAX_HISTORY_HTML_ENTRIES + 1);
        assert_eq!(history.html_bytes(), MAX_HISTORY_HTML_ENTRIES * 100);
        assert!(history.back().is_some());
        // Walk back to the first entry: its html was stripped.
        for _ in 0..MAX_HISTORY_HTML_ENTRIES - 1 {
            assert!(history.back().is_some());
        }
        let first = history.current().unwrap();
        assert_eq!(first.url, "https://example.com/0");
        assert_eq!(first.title, "page 0");
        assert!(first.html.is_none());
        // The newest entry still has its html.
        for _ in 0..MAX_HISTORY_HTML_ENTRIES {
            assert!(history.forward().is_some());
        }
        assert!(history.current().unwrap().html.is_some());
    }

    /// M203 A200-H8: entries capped, oldest dropped, current
    /// kept, dropped count cumulative.
    #[test]
    fn m203_entries_capped_oldest_dropped() {
        let mut history = History::new();
        for i in 0..MAX_HISTORY_ENTRIES + 50 {
            history.push(entry(&format!("https://example.com/{i}")));
        }
        assert_eq!(history.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(history.dropped_total(), 50);
        assert_eq!(
            history.current().unwrap().url,
            format!("https://example.com/{}", MAX_HISTORY_ENTRIES + 49)
        );
        assert_eq!(history.entries()[0].url, "https://example.com/50");
        assert_eq!(history.current_index(), Some(MAX_HISTORY_ENTRIES - 1));
        assert!(history.back().is_some());
    }

    fn big_entry(url: &str, html_bytes: usize) -> HistoryEntry {
        HistoryEntry {
            url: url.to_string(),
            title: String::new(),
            html: Some("x".repeat(html_bytes)),
            policy: None,
        }
    }

    /// M206 A200-M33: byte cap strips OLDEST html first,
    /// entries/url/title survive, current keeps its html
    /// while older html exists to sacrifice.
    #[test]
    fn m206_byte_cap_strips_oldest_html_first() {
        let mut history = History::new();
        // 4 × 10 MiB html = 40 MiB > 32 MiB cap.
        for i in 0..4 {
            history.push(big_entry(&format!("https://example.com/{i}"), 10 * 1024 * 1024));
        }
        assert!(history.total_bytes() <= MAX_HISTORY_TOTAL_BYTES);
        assert_eq!(history.len(), 4);
        assert_eq!(history.dropped_total(), 0);
        assert!(history.entries()[0].html.is_none(), "oldest html stripped");
        assert_eq!(history.entries()[0].url, "https://example.com/0");
        assert!(history.current().unwrap().html.is_some(), "current html kept");
        assert_eq!(history.current_index(), Some(3));
    }

    /// M206 A200-M33: when url/title bytes alone exceed the
    /// cap, oldest entries drop (counted in dropped_total),
    /// current entry + index stay correct.
    #[test]
    fn m206_byte_cap_drops_oldest_entries() {
        let mut history = History::new();
        // 40 entries × 1 MiB title, no html to strip.
        for i in 0..40 {
            history.push(HistoryEntry {
                url: format!("https://example.com/{i}"),
                title: "t".repeat(1024 * 1024),
                html: None,
                policy: None,
            });
        }
        assert!(history.total_bytes() <= MAX_HISTORY_TOTAL_BYTES);
        assert!(history.len() < 40);
        assert_eq!(history.dropped_total(), 40 - history.len());
        assert_eq!(history.current().unwrap().url, "https://example.com/39");
        assert_eq!(history.current_index(), Some(history.len() - 1));
        assert!(history.back().is_some());
        assert_eq!(history.current().unwrap().url, "https://example.com/38");
    }

    /// M206 A200-M33: a single entry bigger than the cap
    /// loses its html but is never dropped; replace_current
    /// trims too and keeps the index on the same entry even
    /// when the current entry is the oldest (forward stack
    /// sacrificed from the far end).
    #[test]
    fn m206_byte_cap_current_entry_never_dropped() {
        let mut history = History::new();
        history.push(big_entry("https://example.com/huge", MAX_HISTORY_TOTAL_BYTES + 1));
        assert_eq!(history.len(), 1);
        assert!(history.current().unwrap().html.is_none());
        assert_eq!(history.current().unwrap().url, "https://example.com/huge");

        let mut history = History::new();
        for i in 0..3 {
            history.push(HistoryEntry {
                url: format!("https://example.com/{i}"),
                title: "t".repeat(12 * 1024 * 1024),
                html: None,
                policy: None,
            });
        }
        // Push-trim already dropped entry 0 (36 MiB > cap).
        assert_eq!(history.len(), 2);
        assert!(history.go_to(0));
        let current_url = history.current().unwrap().url.clone();
        history.replace_current(HistoryEntry {
            url: current_url.clone(),
            title: "t".repeat(24 * 1024 * 1024),
            html: None,
            policy: None,
        });
        assert!(history.total_bytes() <= MAX_HISTORY_TOTAL_BYTES);
        assert_eq!(history.current_index(), Some(0));
        assert_eq!(history.current().unwrap().url, current_url);
        assert_eq!(history.len(), 1, "forward entry sacrificed");
    }
}
