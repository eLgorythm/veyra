//! Resource loader for Veyra Core (Milestone 8).
//!
//! External subresources — `<link rel="stylesheet">`, `<script src>`,
//! `<img src>` and `background-image: url(...)` — are collected from
//! the document in document order, fetched through the SAME
//! `HttpClient` the page load used (so the M6 `CookieJar` and
//! `MemoryCache` apply automatically), gated by strict content-type
//! rules, and bounded by per-document caps (count, bytes per
//! resource, bytes total). A failed resource is recorded in
//! `errors()` and never stops the page.
//!
//! Loading is synchronous and blocking: the engine is synchronous
//! (M6's `block_on` per fetch), so a resource load blocks the engine
//! while it waits. There is no concurrent loading in M8 —
//! documented, not claimed otherwise.
//!
//! Image decoding: `image 0.25` with `default-features = false` +
//! `png`, `jpeg`, `gif`, `webp` (spike result in
//! `docs/RESOURCE_EVALUATION.md`). GIF decodes the first frame only;
//! animation is not in M8. `data:image/*;base64,...` URLs are
//! decoded inline (no network fetch).

mod cache;
mod digest_auth;
mod image;
mod intercept;
mod loader;
mod scan;

pub use cache::{ImageCache, IMAGE_CACHE_MAX_BYTES};
pub use digest_auth::{
    digest_auth_header, new_cnonce, parse_digest_challenges, request_target, DigestAlgorithm,
    DigestChallenge,
};
pub use intercept::{
    basic_auth_header, parse_auth_challenges, url_pattern_matches, InterceptDecision,
    InterceptPhase, InterceptQuery, InterceptResponse, InterceptionHook,
};
pub use image::{
    decode_base64, decode_data_image, decode_image, encode_base64, parse_data_image,
    DecodedImage, MAX_DECODED_PIXELS,
};
pub use loader::{
    cache_loaded_image, collect_background_images, collect_resources, same_origin, ApiFetch,
    verify_integrity, LoadedResource, ResourceError, ResourceKind, ResourceLoader,
    ResourceRequest,
    ResourceStats,
};
pub use scan::{scan_resources, MAX_SCAN_REQUESTS};
