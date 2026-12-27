//! `veyra-dom` — the Veyra Core DOM.
//!
//! `Document`, `Node`, `Element`, tree operations, traversal, events
//! (architecture) and serialization. No dependencies, no I/O, no `unsafe`.

pub mod document;
pub mod event;
pub mod live_range;
pub mod names;
pub mod node;
pub mod reactions;
pub mod serialize;
pub mod traversal;
pub mod validity;

pub use document::Document;
pub use event::{
    add_event_listener, add_event_listener_capture, dispatch_event, invoke_listeners,
    propagation_path, remove_event_listener, Event, EventListener, ListenerId,
};
pub use node::{
    append_child, assigned_nodes, assigned_slot, clone_node, composed_parent, detach,
    attach_declarative_shadow_roots, find_slot, insert_before, is_void_element,
    next_sibling, parent_node, valid_shadow_host,
    previous_sibling, remove_child, replace_child, root_of, shadow_host, text_content,
    DomError, Attr, ElementData, Namespace, Node, NodeKind, NodeRef, ShadowMode,
    MAX_TREE_DEPTH,
};
pub use serialize::{escape_attribute, escape_text, inner_html, outer_html};
pub use traversal::{
    descendants, descendants_inclusive, document_title, element_count,
    get_element_by_id, get_elements_by_class_name, get_elements_by_tag_name,
    matches_simple_selector, node_count, query_selector_all_simple,
};
