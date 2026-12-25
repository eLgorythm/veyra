//! M243: `DOMParser` (1b) — the five spec types over
//! Veyra's own parsers.
//!
//! `text/html` runs the hand-written HTML parser into a new
//! inert document: no browsing context, so scripts in the
//! parsed tree are never executed and no subresource is
//! ever loaded (loading is a separate engine step that only
//! ever runs for the main/frame documents). The four XML
//! types run the honest XML subset in `veyra_html::xml`;
//! a well-formedness failure does NOT throw — it returns
//! the spec parsererror document (root `parsererror` in
//! the Mozilla namespace, error detail as its text).
//!
//! The new document inherits the caller's URL/origin
//! (`document_url_for` falls back to the realm document for
//! an unregistered root), its content type is the requested
//! type, encoding is UTF-8. Primary interface: HTMLDocument
//! for `text/html` (the parser's document, browser-
//! observable), plain Document for the XML types.
//!
//! Window realm only: the worker global has no DOMParser
//! (spec `[Exposed=Window]`), absent stays absent there.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::JsFunction;
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::object::ObjectInitializer;
use boa_engine::{Context, JsData, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::node::Namespace;
use veyra_dom::{append_child, Node, NodeRef};

use crate::bindings::{
    arg_string, make_native, set_method, store_in_refs, this_is_constructed, type_error,
    wrap_node,
};
use crate::runtime::{HostState, JsError};

/// Brand data for DOMParser instances. Stateless — the
/// brand is the point (`parseFromString` on a fake
/// receiver, including `Object.create(DOMParser.prototype)`,
/// throws TypeError).
pub(crate) struct DomParserData;

unsafe impl Trace for DomParserData {
    custom_trace!(this, _mark, {});
}

impl Finalize for DomParserData {}

impl JsData for DomParserData {}

const SUPPORTED_TYPES: [&str; 5] = [
    "text/html",
    "text/xml",
    "application/xml",
    "application/xhtml+xml",
    "image/svg+xml",
];

fn stamp_content_type(root: &NodeRef, content_type: &str) {
    root.borrow_mut().document_content_type = Some(content_type.to_string());
}

/// The spec parsererror document: root `parsererror` in
/// `http://www.mozilla.org/newlayout/xml/parsererror.xml`
/// with the error detail as text. Content type stays the
/// requested XML type.
fn parsererror_document(detail: &str, content_type: &str) -> NodeRef {
    let doc = Node::plain_document();
    let root = Node::element_ns(
        "parsererror",
        Namespace::Other(
            "http://www.mozilla.org/newlayout/xml/parsererror.xml".to_string(),
        ),
    );
    let _ = append_child(&root, Node::text(detail));
    let _ = append_child(&doc, root);
    stamp_content_type(&doc, content_type);
    doc
}

fn parse_from_string(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, boa_engine::JsError> {
    if args.len() < 2 {
        return Err(type_error(
            "Failed to execute 'parseFromString' on 'DOMParser': 2 arguments required",
        ));
    }
    let source = arg_string(args, 0, ctx)?;
    let mime = arg_string(args, 1, ctx)?;
    if !SUPPORTED_TYPES.contains(&mime.as_str()) {
        return Err(type_error(format!(
            "Failed to execute 'parseFromString' on 'DOMParser': The provided value \
             '{mime}' is not a valid enum value of type DOMParserSupportedType."
        )));
    }
    let root = if mime == "text/html" {
        // Inert by construction: parse_document only builds
        // the tree. Script execution and resource loading
        // are engine steps over the main/frame documents;
        // nothing ever runs them for this root.
        let parsed = veyra_html::parse_document(&source);
        stamp_content_type(&parsed.document.root, "text/html");
        parsed.document.root
    } else {
        match veyra_html::parse_xml_document(&source) {
            Ok(parsed) => {
                stamp_content_type(&parsed.root, &mime);
                parsed.root
            }
            Err(error) => parsererror_document(&error.to_string(), &mime),
        }
    };
    Ok(BoaValue::from(wrap_node(&root, ctx, state)))
}

/// Build the DOMParser prototype + constructor and define
/// the global (registry row drives descriptor/tag/chain
/// normalization in the end-of-install sweep).
pub(crate) fn install_dom_parser(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let proto = ObjectInitializer::new(ctx).build();
    set_method(&proto, ctx, state, "parseFromString", 2, |this, args, state, ctx| {
        let branded = this
            .as_object()
            .is_some_and(|obj| obj.downcast_ref::<DomParserData>().is_some());
        if !branded {
            return Err(type_error(
                "Failed to execute 'parseFromString' on 'DOMParser': \
                 Illegal invocation",
            ));
        }
        parse_from_string(args, state, ctx)
    });
    store_in_refs(
        state,
        "__dom_parser_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );
    let native = make_native(state, |this, _args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'DOMParser': Please use the 'new' operator.",
            ));
        }
        let proto = crate::bindings::get_from_refs(state, "__dom_parser_proto", ctx)
            .and_then(|v| v.as_object())
            .ok_or_else(|| type_error("DOMParser prototype not installed"))?;
        let obj =
            ObjectInitializer::with_native_data_and_proto(DomParserData, proto, ctx).build();
        Ok(BoaValue::from(obj))
    });
    let ctor: JsFunction = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("DOMParser")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(ctx, "DOMParser", &proto, &ctor_obj)?;
    }
    crate::interface_registry::define_interface_global(
        ctx,
        "DOMParser",
        BoaValue::from(ctor),
    )
}
