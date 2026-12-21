//! Browser configuration and defaults.
//!
//! Privacy-first defaults: DuckDuckGo as the search engine, DevTools
//! disabled, private mode off (until Phase 3 storage profiles exist).

/// A search engine: display name + URL template containing `{q}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchEngine {
    pub name: String,
    pub template: String,
}

impl SearchEngine {
    pub fn duckduckgo() -> Self {
        SearchEngine {
            name: "DuckDuckGo".to_string(),
            template: "https://duckduckgo.com/?q={q}".to_string(),
        }
    }

    pub fn google() -> Self {
        SearchEngine {
            name: "Google".to_string(),
            template: "https://www.google.com/search?q={q}".to_string(),
        }
    }

    pub fn search_url(&self, query: &str) -> String {
        self.template
            .replace("{q}", &crate::url::encode_query(query))
    }
}

/// Whole-browser configuration.
/// The ONE Veyra user-agent string (M134): the identity the engine
/// sends on the wire (`NetConfig::default()`), reports over CDP
/// `Browser.getVersion` (`Config::default()`), and exposes to pages
/// as `navigator.userAgent`. One const, three readers — never a
/// copied literal, never a spoofed Chrome string (anti-detect
/// research 2026-11-11: TRUTH first, one coherent identity).
pub const VEYRA_USER_AGENT: &str = "Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)";

#[derive(Debug, Clone)]
pub struct Config {
    pub homepage: String,
    pub default_search_engine: SearchEngine,
    /// Private browsing: no history/bookmark persistence. In Milestone 1
    /// persistence does not exist yet, so this only gates the in-memory
    /// global history.
    pub private_mode: bool,
    /// Veyra DevTools (CDP server). Disabled by default; Phase 6.
    /// The port is configured but never bound while disabled.
    pub devtools_enabled: bool,
    pub devtools_port: u16,
    pub user_agent: String,
    /// Accepted in Milestone 1 but inert until the JS runtime lands
    /// (Phase 4): there is no JavaScript to enable yet.
    pub javascript_enabled: bool,
    pub images_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            homepage: "veyra:home".to_string(),
            default_search_engine: SearchEngine::duckduckgo(),
            private_mode: false,
            devtools_enabled: false,
            devtools_port: 9222,
            user_agent: VEYRA_USER_AGENT.to_string(),
            javascript_enabled: true,
            images_enabled: true,
        }
    }
}

impl Config {
    pub fn private() -> Self {
        let mut config = Config::default();
        config.private_mode = true;
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_private_by_default() {
        let config = Config::default();
        assert!(!config.devtools_enabled);
        assert_eq!(config.devtools_port, 9222);
        assert_eq!(config.default_search_engine.name, "DuckDuckGo");
        assert_eq!(
            config.default_search_engine.search_url("rust browser"),
            "https://duckduckgo.com/?q=rust+browser"
        );
    }
}
