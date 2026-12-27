//! `veyra-net` — the Veyra Core HTTP(S) page loader.
//!
//! The real client is `hyper` + `rustls` (with `webpki-roots`); TLS
//! verification is always on — there is no flag, config field, or
//! code path that disables it. Redirect, cookie and cache policy are
//! Veyra Core code on top of hyper, not delegated to a framework.
//!
//! The crate is synchronous from the outside: `HttpClient::fetch`
//! blocks on an owned tokio current-thread runtime. No async leaks
//! into the engine, the browser, or the CLI.
//!
//! Feature `network` (default ON) enables the whole client. Without
//! it the crate still exposes the error types, the policy modules
//! (`redirect`, `cookies`, `cache`) and `NullClient`.

pub mod cache;
pub mod client;
pub mod cookies;
pub mod decode;
pub mod redirect;
#[cfg(feature = "network")]
pub mod sse_client;
#[cfg(feature = "network")]
pub mod ws_client;

pub use cache::{CachedResponse, MemoryCache};
pub use client::{address_space_of_host, address_space_of_ip, cookies_allowed, net_error_text, pna_applies, pna_preflight_needed, same_origin_url, AddressSpace, EgressPolicy, FetchCredentials, FetchRequest, RequestContext, RequestKind, check_request_policy, is_private_host, site_of_host, HttpClient, HttpResponse, NetConfig, NetError, NullClient, RedirectHop};
/// M140: the mode enum lives in `veyra-core` (see `client.rs`
/// header) — re-exported here so callers use one path.
pub use veyra_core::CredentialsMode;
pub use cookies::{default_cookie_path, CookieInput, CookieJar, CookieView};
pub use redirect::{is_redirect, resolve_redirect};
#[cfg(feature = "network")]
pub use client::{HyperClient, HyperTransport, Transport};
