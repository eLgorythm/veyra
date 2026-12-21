//! `Browser`: tabs, navigation, global history, bookmarks.
//!
//! Milestone 1 navigation truth: only `about:blank`, `veyra:home`, and
//! `data:text/html,…` load content. `http(s)` input is classified
//! correctly (including search queries) and then refused with
//! `NavigationError::NetworkNotImplemented` — the engine never pretends
//! to have fetched a page.

use std::fmt;

use crate::bookmark::BookmarkStore;
use crate::config::Config;
use crate::history::HistoryEntry;
use crate::tab::Tab;
use crate::url::{decode_percent, is_search_query, parse_url, VeyraUrl};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationError {
    EmptyInput,
    InvalidUrl(String),
    UnsupportedScheme(String),
    UnsupportedDataUrl(String),
    /// Honest refusal: there is no networking stack yet (Phase 3/4).
    NetworkNotImplemented(String),
    /// The server answered with a non-2xx status.
    HttpStatus(u16),
    /// The response was fetched but is not an HTML page.
    UnsupportedContentType(String),
    /// A networking failure. The string is the `NetError` display;
    /// it never contains URL userinfo (credentials are stripped at
    /// parse time and never put into error messages).
    Network(String),
}

impl fmt::Display for NavigationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NavigationError::EmptyInput => write!(f, "empty address"),
            NavigationError::InvalidUrl(details) => write!(f, "invalid URL: {details}"),
            NavigationError::UnsupportedScheme(scheme) => {
                write!(f, "unsupported URL scheme: {scheme}")
            }
            NavigationError::UnsupportedDataUrl(details) => {
                write!(f, "unsupported data URL: {details}")
            }
            NavigationError::NetworkNotImplemented(url) => write!(
                f,
                "networking is not implemented yet (Phase 3/4); cannot fetch {url}"
            ),
            NavigationError::HttpStatus(status) => {
                write!(f, "HTTP status {status}")
            }
            NavigationError::UnsupportedContentType(ct) => {
                write!(f, "unsupported content type: {ct}")
            }
            NavigationError::Network(details) => write!(f, "network error: {details}"),
        }
    }
}

impl std::error::Error for NavigationError {}

/// The built-in home page (Veyra branding, dark-first palette).
pub fn home_page_html() -> String {
    let version = env!("CARGO_PKG_VERSION");
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Veyra</title>\n\
         <style>body{{background:#0D1117;color:#E6EDF3;font-family:sans-serif;margin:0;padding:48px 24px;text-align:center}}\
         h1{{color:#5B8CFF}}p{{color:#8B949E}}input{{background:#161B22;border:1px solid #30363D;color:#E6EDF3;padding:10px 14px;border-radius:8px;width:min(480px,80%)}}</style>\n\
         </head>\n<body>\n<h1>Veyra</h1>\n<p>A lighter way to explore the web.</p>\n\
         <p>Veyra by 0xFND Labs · Veyra Core {version}</p>\n\
         <form action=\"https://duckduckgo.com/\" method=\"get\"><input type=\"text\" name=\"q\" placeholder=\"Search or type a URL\"></form>\n\
         </body>\n</html>\n"
    )
}

/// Resolve raw address-bar input into a URL: a real URL stays one, a
/// bare host gains `https://`, anything else becomes a search URL.
/// Public so the engine can classify input before delegating to
/// `Browser::navigate` (which refuses `http(s)` without networking).
pub fn resolve_input(input: &str, config: &Config) -> Result<VeyraUrl, NavigationError> {
    // M220 A200-M32: `host:port[/path]` is an address, not a
    // scheme — `localhost:8080` used to parse as scheme
    // `localhost`. Loopback defaults to http (local dev, like
    // Chrome's omnibox), other hosts to https.
    let trimmed = input.trim();
    if let Some(url) = parse_host_port_input(trimmed) {
        return Ok(url);
    }
    if let Ok(url) = parse_url(input) {
        return Ok(url);
    }
    if is_search_query(input) {
        let search = config.default_search_engine.search_url(input);
        return parse_url(&search).map_err(|e| NavigationError::InvalidUrl(e.to_string()));
    }
    let with_scheme = format!("https://{input}");
    parse_url(&with_scheme).map_err(|e| NavigationError::InvalidUrl(e.to_string()))
}


/// M220 A200-M32: recognize `host:port`, `host:port/path` and
/// `[ipv6]:port` address-bar input. Returns `None` for real
/// schemes (a scheme is never followed by a bare numeric port
/// as the whole authority) and for anything with whitespace.
fn parse_host_port_input(input: &str) -> Option<VeyraUrl> {
    if input.is_empty() || input.contains(char::is_whitespace) {
        return None;
    }
    // Already a hierarchical URL.
    if input.contains("://") {
        return None;
    }
    let authority_end = input.find(['/', '?', '#']).unwrap_or(input.len());
    let authority = &input[..authority_end];
    let (host, port_str) = if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let port = rest[end + 1..].strip_prefix(':')?;
        (&authority[..end + 2], port)
    } else {
        authority.rsplit_once(':')?
    };
    if host.is_empty()
        || port_str.is_empty()
        || !port_str.chars().all(|c| c.is_ascii_digit())
        || port_str.parse::<u16>().is_err()
    {
        return None;
    }
    // Host must look like a host, not a scheme word with a
    // numeric path: a dot, loopback name, IP, or bracketed IPv6.
    let bare = host.trim_matches(|c| c == '[' || c == ']');
    let looks_like_host = host.starts_with('[')
        || bare.contains('.')
        || bare.eq_ignore_ascii_case("localhost")
        || bare.parse::<std::net::IpAddr>().is_ok();
    if !looks_like_host {
        return None;
    }
    let loopback = bare.eq_ignore_ascii_case("localhost")
        || bare
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    let scheme = if loopback { "http" } else { "https" };
    parse_url(&format!("{scheme}://{input}")).ok()
}

/// Decode a `data:` URL. Only `text/html` (optionally with
/// `charset` / `;base64`) is supported as a document.
fn decode_data_url(url: &VeyraUrl) -> Result<(String, String), NavigationError> {
    // For data: URLs, `path` holds everything after `data:`.
    let payload = &url.path;
    let Some((meta, data)) = payload.split_once(',') else {
        return Err(NavigationError::UnsupportedDataUrl(
            "missing ',' separator".to_string(),
        ));
    };
    let media_type = meta.split(';').next().unwrap_or("");
    if !media_type.is_empty() && media_type != "text/html" {
        return Err(NavigationError::UnsupportedDataUrl(format!(
            "media type `{media_type}` is not supported"
        )));
    }
    // M220 A200-M32: `;base64` payloads decode (they used to be
    // refused); invalid base64 is an honest error.
    if meta
        .split(';')
        .any(|part| part.trim().eq_ignore_ascii_case("base64"))
    {
        let bytes = decode_base64(data).ok_or_else(|| {
            NavigationError::UnsupportedDataUrl("invalid base64 payload".to_string())
        })?;
        return Ok((
            "text/html".to_string(),
            String::from_utf8_lossy(&bytes).into_owned(),
        ));
    }
    Ok(("text/html".to_string(), decode_percent(data)))
}


/// Standard-alphabet base64 decode (whitespace tolerated,
/// padding optional). `None` on any invalid character/length.
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut acc: u32 = 0;
        for (i, &c) in chunk.iter().enumerate() {
            acc |= val(c)? << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

pub struct Browser {
    pub config: Config,
    tabs: Vec<Tab>,
    active: usize,
    /// M192: the foreground tab (user-visible), distinct from
    /// `active` (transient command routing in the actor).
    /// `document.visibilityState` reads this.
    foreground: u64,
    pub bookmarks: BookmarkStore,
    /// Append-only global history (skipped in private mode).
    /// M206 (A200-M33): capped like session history
    /// (`MAX_HISTORY_ENTRIES` + `MAX_HISTORY_TOTAL_BYTES`,
    /// oldest dropped) — it used to grow without bound.
    pub global_history: Vec<HistoryEntry>,
}

impl Browser {
    pub fn new(config: Config) -> Self {
        // M202 H12: tab ids are unpredictable (39-bit random,
        // inside the tab partition below the worker/frame
        // bases at 1<<40 / 2<<40) — the id IS the CDP target
        // id, BiDi context id and main-frame id, so random
        // allocation preserves main-frame-id == target-id.
        let first_id = Self::random_tab_id(&[]);
        let mut browser = Browser {
            config,
            tabs: vec![Tab::new(first_id)],
            active: 0,
            foreground: first_id,
            bookmarks: BookmarkStore::new(),
            global_history: Vec::new(),
        };
        browser.tabs[0].load_html("about:blank", "");
        browser
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn tab_ids(&self) -> Vec<u64> {
        self.tabs.iter().map(|t| t.id).collect()
    }

    /// Open a blank tab and make it active. Returns the new tab id.
    pub fn new_tab(&mut self) -> u64 {
        self.new_tab_in_context("default")
    }

    /// Create a tab in the given CDP browser context (M40).
    /// The context id is a tag only — see `Tab::browser_context_id`.
    fn random_tab_id(existing: &[Tab]) -> u64 {
        loop {
            let id = (crate::policy::random_u64() & ((1u64 << 39) - 1)) | (1u64 << 38);
            if !existing.iter().any(|t| t.id == id) {
                return id;
            }
        }
    }

    pub fn new_tab_in_context(&mut self, browser_context_id: &str) -> u64 {
        let id = Self::random_tab_id(&self.tabs);
        let mut tab = Tab::new_in_context(id, browser_context_id);
        tab.load_html("about:blank", "");
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.foreground = id;
        id
    }

    /// Close a tab. The last tab cannot be closed. Returns false when
    /// the id was unknown or was the last tab.
    pub fn close_tab(&mut self, id: u64) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tabs.remove(index);
        if self.foreground == id {
            self.foreground = self.tabs[self.active.min(self.tabs.len()-1)].id;
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if index < self.active {
            self.active -= 1;
        }
        true
    }

    pub fn foreground_tab_id(&self) -> u64 { self.foreground }

    /// M192: make `id` the foreground tab (bringToFront /
    /// activateTarget). False when unknown.
    pub fn set_foreground_tab(&mut self, id: u64) -> bool {
        if self.tabs.iter().any(|t| t.id == id) {
            self.foreground = id;
            true
        } else { false }
    }

    pub fn switch_to_tab(&mut self, id: u64) -> bool {
        match self.tabs.iter().position(|t| t.id == id) {
            Some(index) => {
                self.active = index;
                true
            }
            None => false,
        }
    }

    /// Load HTML source into the active tab under `url`.
    pub fn load_html_in_active(&mut self, url: &str, html: &str) {
        let title: String;
        {
            let tab = self.active_tab_mut();
            tab.load_html(url, html);
            title = tab.title.clone();
        }
        self.record_global_history(url, &title);
    }

    /// Load HTML source into the active tab under `url`,
    /// REPLACING the current history entry instead of pushing
    /// (M52: history traversal — a back/forward is not a new
    /// visit, so it adds no global-history row either).
    pub fn load_html_in_active_replace(&mut self, url: &str, html: &str) {
        self.active_tab_mut().load_html_no_push(url, html);
    }

    fn record_global_history(&mut self, url: &str, title: &str) {
        if self.config.private_mode {
            return;
        }
        self.global_history.push(HistoryEntry {
            url: url.to_string(),
            title: title.to_string(),
            html: None,
            policy: None,
        });
        // M206 A200-M33: same caps as session history; the
        // newest entry is always kept.
        use crate::history::{MAX_HISTORY_ENTRIES, MAX_HISTORY_TOTAL_BYTES};
        let mut total: usize = self.global_history.iter().map(|e| e.stored_bytes()).sum();
        while self.global_history.len() > 1
            && (self.global_history.len() > MAX_HISTORY_ENTRIES
                || total > MAX_HISTORY_TOTAL_BYTES)
        {
            total -= self.global_history[0].stored_bytes();
            self.global_history.remove(0);
        }
    }

    /// Navigate the active tab to `input` (URL, bare host, or search
    /// query). Returns the resulting document title.
    pub fn navigate(&mut self, input: &str) -> Result<String, NavigationError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(NavigationError::EmptyInput);
        }
        let url = resolve_input(input, &self.config)?;
        match url.scheme.as_str() {
            "about" if url.path == "blank" => {
                self.load_html_in_active("about:blank", "");
                Ok(String::new())
            }
            "veyra" if url.path == "home" => {
                let html = home_page_html();
                self.load_html_in_active("veyra:home", &html);
                Ok("Veyra".to_string())
            }
            "data" => {
                let (_, html) = decode_data_url(&url)?;
                let full = url.raw.clone();
                self.load_html_in_active(&full, &html);
                Ok(self.active_tab().title.clone())
            }
            "http" | "https" => Err(NavigationError::NetworkNotImplemented(url.raw.clone())),
            other => Err(NavigationError::UnsupportedScheme(other.to_string())),
        }
    }

    pub fn go_back(&mut self) -> bool {
        let entry = {
            let tab = self.active_tab_mut();
            tab.history.back().cloned()
        };
        match entry {
            Some(entry) => {
                self.active_tab_mut().restore_entry(&entry);
                true
            }
            None => false,
        }
    }

    pub fn go_forward(&mut self) -> bool {
        let entry = {
            let tab = self.active_tab_mut();
            tab.history.forward().cloned()
        };
        match entry {
            Some(entry) => {
                self.active_tab_mut().restore_entry(&entry);
                true
            }
            None => false,
        }
    }

    pub fn reload(&mut self) -> bool {
        self.active_tab_mut().reload()
    }

    pub fn stop(&mut self) {
        self.active_tab_mut().stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigate_local_schemes_and_search() {
        let mut browser = Browser::new(Config::default());
        browser
            .navigate("data:text/html,<title>Hi</title><p>x</p>")
            .unwrap();
        assert_eq!(browser.active_tab().title, "Hi");
        assert!(browser.go_back());
        assert_eq!(browser.active_tab().url, "about:blank");
        assert!(browser.go_forward());
        assert_eq!(browser.active_tab().title, "Hi");

        browser.navigate("veyra:home").unwrap();
        assert_eq!(browser.active_tab().title, "Veyra");

        let err = browser.navigate("rust browser").unwrap_err();
        assert!(matches!(
            err,
            NavigationError::NetworkNotImplemented(_)
        ));

        let err = browser.navigate("ftp://example.com").unwrap_err();
        assert!(matches!(err, NavigationError::UnsupportedScheme(_)));
    }

    #[test]
    fn tabs_open_switch_close() {
        let mut browser = Browser::new(Config::default());
        // M202 H12: tab ids are random, not 1/2.
        let first = browser.active_tab().id;
        let second = browser.new_tab();
        assert_ne!(first, second);
        assert_eq!(browser.tabs().len(), 2);
        assert!(browser.switch_to_tab(first));
        assert!(browser.close_tab(second));
        assert_eq!(browser.tabs().len(), 1);
        assert!(!browser.close_tab(first)); // last tab stays
    }

    /// M47 Phase 3: going back past the history-HTML cap is
    /// honest, never stale — the entry exists (go_back returns
    /// true, url/title correct) but its document is `None`.
    #[test]
    fn go_back_past_history_html_cap_is_honest_not_stale() {
        use crate::history::MAX_HISTORY_HTML_ENTRIES;
        let mut browser = Browser::new(Config::default());
        for i in 0..MAX_HISTORY_HTML_ENTRIES + 1 {
            browser
                .navigate(&format!("data:text/html,<title>Page {i}</title><p>{i}</p>"))
                .unwrap();
        }
        // about:blank + 21 pages; the first two lost their HTML.
        assert_eq!(
            browser.active_tab().history.len(),
            MAX_HISTORY_HTML_ENTRIES + 2
        );
        assert_eq!(browser.active_tab().title, "Page 20");
        // Back 20 steps to the first data page.
        for _ in 0..MAX_HISTORY_HTML_ENTRIES {
            assert!(browser.go_back());
        }
        let tab = browser.active_tab();
        assert!(tab.url.starts_with("data:text/html,"));
        assert_eq!(tab.title, "Page 0");
        assert!(tab.document.is_none());
        // Forward again to the newest page: its HTML was kept,
        // so the document restores.
        for _ in 0..MAX_HISTORY_HTML_ENTRIES {
            assert!(browser.go_forward());
        }
        assert_eq!(browser.active_tab().title, "Page 20");
        assert!(browser.active_tab().document.is_some());
    }

    /// M206 A200-M33: global history is capped (entries +
    /// bytes, oldest dropped, newest kept).
    #[test]
    fn m206_global_history_capped() {
        use crate::history::{MAX_HISTORY_ENTRIES, MAX_HISTORY_TOTAL_BYTES};
        let mut browser = Browser::new(Config::default());
        for i in 0..MAX_HISTORY_ENTRIES + 50 {
            browser.record_global_history(&format!("https://example.com/{i}"), "t");
        }
        assert_eq!(browser.global_history.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(
            browser.global_history.last().unwrap().url,
            format!("https://example.com/{}", MAX_HISTORY_ENTRIES + 49)
        );
        // Byte cap: huge titles trim oldest first.
        let mut browser = Browser::new(Config::default());
        for i in 0..40 {
            browser.record_global_history(
                &format!("https://example.com/{i}"),
                &"t".repeat(1024 * 1024),
            );
        }
        let total: usize = browser
            .global_history
            .iter()
            .map(|e| e.stored_bytes())
            .sum();
        assert!(total <= MAX_HISTORY_TOTAL_BYTES);
        assert_eq!(
            browser.global_history.last().unwrap().url,
            "https://example.com/39"
        );
    }
}
