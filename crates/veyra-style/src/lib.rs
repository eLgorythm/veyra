//! `veyra-style` — selector matching, cascade, inheritance and
//! computed styles over the Veyra DOM.
//!
//! Depends on `veyra-css` (parsing/CSSOM) and `veyra-dom` only.
//! No layout, paint, networking or JS here.

pub mod animation;
pub mod audit;
pub mod cascade;
pub mod compiled;
pub mod computed;
pub mod fxhash;
pub mod matching;
pub mod profile;
pub mod properties;
pub mod supports;

pub use audit::{css_name, PropertyStats, StyleStats, ALL_PROPS};
pub use cascade::{
    collect_matched_declarations, media_applies, winning_declarations, MatchedDeclaration, Origin,
};
pub use compiled::{compile_sheets, CompiledDecl, CompiledRule, RuleIndex};
pub use fxhash::{fx_map_with_capacity, FxHashMap, FxHasher};
pub use veyra_css::{ColorScheme, ReducedMotion, Viewport};
pub use computed::{
    adopted_list_ref, adopted_sheets_of, attach_sheet_state, collect_author_stylesheets,
    collect_author_stylesheets_ordered, materialize_for_cascade, parse_inline_style_for,
    sheet_state_of, style_element_sheet, sync_owner_attrs, user_agent_stylesheet, AuthorSheet,
    style_identity, ComputedStyle, ExternalStylesheet, StyleEngine, StyleMap,
};
pub use matching::{
    matches_pseudo_element, matches_selector, matches_selector_ctx, matches_selector_list,
    matches_selector_list_ctx, matches_selector_str, MatchContext,
};
/// M73 profiling counters — only present with the
/// `style-profiling` feature (OFF by default = zero cost in the
/// shipped hot path; see `profile.rs`).
#[cfg(feature = "style-profiling")]
pub use profile::{reset_style_profile, take_style_profile, StyleProfile};
pub use properties::{
    expand_shorthand, validate_value, PropertyId,
};
pub use supports::supports_condition;
