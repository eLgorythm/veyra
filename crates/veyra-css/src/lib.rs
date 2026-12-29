//! `veyra-css` — hand-written CSS Syntax Level 3 tokenizer, parser,
//! CSSOM, typed values and selector AST + parsing.
//!
//! No DOM dependency, no external dependencies, no I/O, no `unsafe`.
//! Selector *matching* lives in `veyra-style`; this crate only parses
//! selectors into an AST and computes specificity.

pub mod anchor;
pub mod calc;
pub mod cssom;
pub mod error;
pub mod media;
pub mod parser;
pub mod selector;
pub mod stylesheet;
pub mod tokenizer;
pub mod value;

pub use calc::{calc_is_length_percentage, calc_type, eval_calc, CalcContext, CalcType};

pub use error::CssError;
pub use media::{container_condition_applies, media_query_applies, ColorScheme, ReducedMotion, Viewport};
pub use selector::{
    parse_nth, AttrOp, AttrSelector, Combinator, ComplexSelector,
    CompoundSelector, PseudoClass, PseudoElement, RelativeSelector, SelectorList, TypeSelector,
};
pub use stylesheet::{
    parse_inline_style, CssRule, CssStyleDeclaration, Declaration, KeyframeRule, StyleRule,
    Stylesheet,
};
pub use tokenizer::{tokenize, tokens_to_css, Token, Tokenizer};
pub use value::{parse_color, Color, CssValue, LengthUnit, NAMED_COLORS};
