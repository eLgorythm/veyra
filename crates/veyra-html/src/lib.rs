//! `veyra-html` — the Veyra Core HTML parser.
//!
//! Hand-written tokenizer + tree builder producing a `veyra_dom::Document`.
//! No dependencies, no I/O, no `unsafe`. See `docs/ARCHITECTURE.md` for
//! the deliberate simplifications vs the full WHATWG algorithm.

pub mod dump;
pub mod entities;
mod entities_table;
pub mod tokenizer;
pub mod tree_builder;
pub mod xml;

pub use dump::{dump_document, dump_nodes};
pub use entities::decode_entities;
pub use tokenizer::{is_raw_text_element, is_rcdata_element, Token, Tokenizer};
pub use tree_builder::{parse_document, parse_fragment, ParseOutput};
pub use xml::{parse_xml_document, XmlError};
