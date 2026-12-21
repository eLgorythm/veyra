//! `veyra-core` — the Veyra Core browser core.
//!
//! `Browser`, `Tab`, navigation, history, bookmarks, config. Depends only
//! on `veyra-dom` and `veyra-html`; no platform code, no I/O, no `unsafe`.

pub mod bookmark;
pub mod browser;
pub mod config;
pub mod credentials;
pub mod history;
pub mod policy;
pub mod resource_url;
pub mod tab;
pub mod timezone;
pub mod url;

/// Engine name (Veyra Core).
pub const ENGINE_NAME: &str = "Veyra Core";
/// Browser name.
pub const BROWSER_NAME: &str = "Veyra";
/// Branding line.
pub const BRANDING: &str = "Veyra by 0xFND Labs";
/// Tagline.
pub const TAGLINE: &str = "A lighter way to explore the web.";

pub use bookmark::{Bookmark, BookmarkStore};
pub use browser::{home_page_html, resolve_input, Browser, NavigationError};
pub use config::{Config, SearchEngine, VEYRA_USER_AGENT};
pub use credentials::{credentials_mode_from_crossorigin, CredentialsMode};
pub use history::{History, HistoryEntry, MAX_HISTORY_ENTRIES, MAX_HISTORY_TOTAL_BYTES};
pub use policy::{loopback_headers_ok, random_token, random_u64, referer_for, upgraded_url, CspPolicy, DocumentPolicy, SandboxFlags};
pub use resource_url::{choose_srcset_candidate, document_base_url, document_base_url_from_root, img_element_source_url, img_source_url, img_source_url_dpr, parse_srcset, source_size_px, supported_image_type, SrcsetCandidate};
pub use tab::Tab;
pub use url::{decode_percent, encode_fragment, encode_query, is_search_query, is_secure_context_url, parse_url, UrlError, VeyraUrl};
