//! XPath 1.0 evaluation over Veyra's DOM (M103).
//!
//! One Rust core feeding two surfaces: the JS binding
//! `document.evaluate` + `XPathResult` (bindings.rs) and BiDi
//! `locateNodes {type: "xpath"}` (bidi_nodes.rs in veyra-engine-api).
//! Evaluation is delegated to the `xpath-eval` 0.4 crate (pure Rust,
//! zero dependencies, MIT — vetted in docs/XPATH_EVALUATION.md §0);
//! this module is the adapter between Veyra's `NodeRef` tree and the
//! crate's `Node`/`Document` traits, plus the result-type conversions
//! the DOM `XPathResult` contract needs.
//!
//! The adapter is Boa-free (like `inner_text`), so this module is
//! deliberately NOT gated on the `js` feature: the engine (and the
//! stub build) can evaluate XPath over a parsed document without a
//! JS runtime.
//!
//! # Handle soundness
//!
//! `XNode` is a `Copy` handle holding a raw `*const RefCell<Node>`
//! pointer (plus an attribute index for attribute nodes) and a
//! reference to a per-evaluation document-order map. It is sound
//! because:
//! * the `XpathDoc` that owns the order map also owns an `Rc` clone
//!   of the document root, so no node the handles point at can be
//!   freed while an evaluation is in flight;
//! * evaluation is synchronous and single-threaded, and nothing
//!   mutates the tree while `xpath_eval::evaluate` runs;
//! * every dereference goes through `RefCell::borrow`, so a
//!   re-entrant borrow (which cannot happen — the crate never calls
//!   back into Veyra mutably) would panic rather than alias.
//!
//! # Data-model decisions (XPath 1.0 §5, adapted to Veyra's DOM)
//!
//! * Namespace policy (Tier 1): HTML-namespace elements report
//!   `namespace_uri = None`, so an unprefixed `//div` matches them
//!   (the crate's unprefixed name test requires a null namespace,
//!   and browsers match `//div` against HTML divs). SVG/MathML
//!   report their real URIs; `Other(s)` reports `s`. Attributes
//!   always report `None`.
//! * The doctype is invisible to every axis (the XPath 1.0 data
//!   model has no doctype node): `children()` skips it, though the
//!   order walk still assigns it an index so a doctype context node
//!   converts back to a `NodeRef` correctly. It can only ever be
//!   observed as a context node, where `kind()` reports it as
//!   `Comment` (there is no doctype kind in the crate) — a
//!   documented deviation, unobservable in practice.
//! * `id()` returns an empty node-set: Veyra has no DTD/schema
//!   information, so no attribute is an ID attribute (the crate's
//!   default `is_id_attribute()` is `false`).
//! * No namespace nodes: `namespaces()` is empty (Veyra's tree
//!   carries no in-scope namespace declarations per element).
//! * Unbound prefixes match nothing instead of erroring — the
//!   crate's deliberate XPath 1.0 §2.3 deviation, documented on
//!   `EvaluationContext` in the crate.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::cell::RefCell;

use veyra_dom::{Namespace, Node, NodeKind as VNodeKind, NodeRef};
use veyra_dom::node::{MATHML_NS, SVG_NS};
use xpath_eval::{
    Document as XpathDocument, EvaluationContext, ExpandedName, Expr, FilterExpr, FunctionCall,
    LocationPath, Node as XpathNode, NodeKind as XNodeKind, NodeTest, PathExpr, PrimaryExpr,
    QName, Step, Value,
};

/// XPath 1.0 result-type constants, as on the `XPathResult` interface
/// (DOM Standard §4.9). Shared by the JS binding and the BiDi surface
/// so the two cannot drift apart.
pub const ANY_TYPE: u16 = 0;
pub const NUMBER_TYPE: u16 = 1;
pub const STRING_TYPE: u16 = 2;
pub const BOOLEAN_TYPE: u16 = 3;
pub const UNORDERED_NODE_ITERATOR_TYPE: u16 = 4;
pub const ORDERED_NODE_ITERATOR_TYPE: u16 = 5;
pub const UNORDERED_NODE_SNAPSHOT_TYPE: u16 = 6;
pub const ORDERED_NODE_SNAPSHOT_TYPE: u16 = 7;
pub const ANY_UNORDERED_NODE_TYPE: u16 = 8;
pub const FIRST_ORDERED_NODE_TYPE: u16 = 9;

/// `true` for the six result types whose value is a node-set.
pub fn is_node_result_type(result_type: u16) -> bool {
    (4..=9).contains(&result_type)
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// A failed XPath evaluation. The `String` is the crate's error
/// message, verbatim, so the binding can surface it as the throw
/// reason without rewording.
#[derive(Debug, Clone)]
pub enum XpathError {
    /// The expression failed to parse.
    Parse(String),
    /// The expression parsed but evaluation failed (unknown function,
    /// unbound variable, wrong argument count, ...).
    Eval(String),
}

impl std::fmt::Display for XpathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            XpathError::Parse(msg) => write!(f, "{msg}"),
            XpathError::Eval(msg) => write!(f, "{msg}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Parsed expression + prefix collection (namespace pre-resolution)
// ---------------------------------------------------------------------------

/// A parsed XPath expression plus the distinct namespace prefixes it
/// references, in first-seen order. The binding resolves those
/// prefixes through the JS namespace resolver (one call per prefix,
/// before evaluation — the crate's `namespaces` hook is a plain `Fn`
/// and cannot call back into JS during evaluation).
pub struct ParsedXpath {
    ast: Expr,
    /// Distinct prefixes referenced by the expression (`foo` in
    /// `foo:bar`, `foo:*`, `$foo:bar`, `foo:fn(...)`).
    pub prefixes: Vec<String>,
}

/// Parse an XPath expression. On success the AST is returned with
/// the prefixes it references.
pub fn parse_xpath(expr: &str) -> Result<ParsedXpath, XpathError> {
    let ast = xpath_eval::parse(expr).map_err(|e| XpathError::Parse(e.to_string()))?;
    let mut seen = HashSet::new();
    let mut prefixes = Vec::new();
    collect_prefixes_expr(&ast, &mut seen, &mut prefixes);
    Ok(ParsedXpath { ast, prefixes })
}

fn collect_prefix(q: &QName, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    if let Some(prefix) = &q.prefix {
        if seen.insert(prefix.clone()) {
            out.push(prefix.clone());
        }
    }
}

fn collect_prefixes_expr(expr: &Expr, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    match expr {
        Expr::Or(a, b)
        | Expr::And(a, b)
        | Expr::Equality(a, _, b)
        | Expr::Relational(a, _, b)
        | Expr::Additive(a, _, b)
        | Expr::Multiplicative(a, _, b)
        | Expr::Union(a, b) => {
            collect_prefixes_expr(a, seen, out);
            collect_prefixes_expr(b, seen, out);
        }
        Expr::Negate(a) => collect_prefixes_expr(a, seen, out),
        Expr::Path(path) => collect_prefixes_path(path, seen, out),
    }
}

fn collect_prefixes_path(path: &PathExpr, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    match path {
        PathExpr::Location(loc) => collect_prefixes_location(loc, seen, out),
        PathExpr::Filter(filter) => collect_prefixes_filter(filter, seen, out),
        PathExpr::FilterLocation(filter, loc) => {
            collect_prefixes_filter(filter, seen, out);
            collect_prefixes_location(loc, seen, out);
        }
    }
}

fn collect_prefixes_location(loc: &LocationPath, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    for step in &loc.steps {
        collect_prefixes_step(step, seen, out);
    }
}

fn collect_prefixes_filter(filter: &FilterExpr, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    collect_prefixes_primary(&filter.primary, seen, out);
    for pred in &filter.predicates {
        collect_prefixes_expr(pred, seen, out);
    }
}

fn collect_prefixes_primary(primary: &PrimaryExpr, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    match primary {
        PrimaryExpr::Variable(q) => collect_prefix(q, seen, out),
        PrimaryExpr::Parenthesized(expr) => collect_prefixes_expr(expr, seen, out),
        PrimaryExpr::Function(FunctionCall { name, args }) => {
            collect_prefix(name, seen, out);
            for arg in args {
                collect_prefixes_expr(arg, seen, out);
            }
        }
        PrimaryExpr::Literal(_) | PrimaryExpr::Number(_) => {}
    }
}

fn collect_prefixes_step(step: &Step, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    match &step.node_test {
        NodeTest::QName(q) => collect_prefix(q, seen, out),
        NodeTest::NamespaceWildcard(prefix) => {
            if seen.insert(prefix.clone()) {
                out.push(prefix.clone());
            }
        }
        NodeTest::AnyName | NodeTest::Node | NodeTest::Text | NodeTest::Comment
        | NodeTest::ProcessingInstruction(_) => {}
    }
    for pred in &step.predicates {
        collect_prefixes_expr(pred, seen, out);
    }
}

// ---------------------------------------------------------------------------
// The adapter: XNode handles + XpathDoc
// ---------------------------------------------------------------------------

/// A `Copy` handle to one node in Veyra's DOM, viewed as an XPath 1.0
/// data-model node. `attr` is `Some(index)` for attribute nodes —
/// synthetic handles whose owner element is `ptr`.
#[derive(Clone, Copy)]
pub struct XNode<'a> {
    ptr: *const RefCell<Node>,
    attr: Option<u32>,
    order: &'a HashMap<usize, OrderEntry>,
}

/// One entry of the document-order map: the node's pre-order index
/// plus an `Rc` to the node itself, so a handle can be turned back
/// into a `NodeRef` without touching the refcount through a raw
/// pointer.
struct OrderEntry {
    ord: u32,
    node: NodeRef,
}

impl<'a> XNode<'a> {
    /// The document-order index of this node (attributes sort after
    /// their owner element, before its children, per the crate's
    /// rule). The fallback is defensive — every handle's node is in
    /// the map; it can only fire for a handle built outside the
    /// adapter.
    fn ord(self) -> u32 {
        self.order
            .get(&(self.ptr as usize))
            .map(|entry| entry.ord)
            .unwrap_or(u32::MAX)
    }

    /// The `NodeRef` this handle stands for (attribute handles map to
    /// their owner element — callers that need the attribute itself
    /// use `attr_pair`). Every handle's pointer is in the map: the
    /// walk visits every node (including the doctype), and
    /// `parent()`/`children()` only ever produce walked nodes.
    fn to_node_ref(self) -> NodeRef {
        self.order
            .get(&(self.ptr as usize))
            .map(|entry| entry.node.clone())
            .expect("every handle's node is in the order map")
    }

    /// `sub` key within one element: the element itself is 0, its
    /// attributes are 1 + index.
    fn sub(self) -> u32 {
        self.attr.map(|i| i + 1).unwrap_or(0)
    }

    fn node(self) -> &'a RefCell<Node> {
        // SAFETY: the owning `XpathDoc` holds an `Rc` to the document
        // root for the whole evaluation, so the pointed-at node cannot
        // be freed; evaluation is synchronous and single-threaded.
        unsafe { &*self.ptr }
    }

    /// The attribute `(name, value)` this handle stands for, if it is
    /// an attribute node.
    fn attr_pair(self) -> Option<(String, String)> {
        let i = self.attr? as usize;
        let borrowed = self.node().borrow();
        match &borrowed.kind {
            VNodeKind::Element(data) => data.attributes.get(i).map(|a| (a.name.clone(), a.value.clone())),
            _ => None,
        }
    }
}

impl PartialEq for XNode<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr && self.attr == other.attr
    }
}

impl Eq for XNode<'_> {}

/// Whether an element namespace and a requested namespace URI agree.
/// HTML and no-namespace report `None` (unprefixed name tests must
/// match HTML elements); SVG/MathML report their real URIs.
fn namespace_matches(ns: &Namespace, requested: Option<&str>) -> bool {
    match (ns, requested) {
        (Namespace::Html | Namespace::None, None) => true,
        (Namespace::Svg, Some(uri)) => uri == SVG_NS,
        (Namespace::MathMl, Some(uri)) => uri == MATHML_NS,
        (Namespace::Other(s), Some(uri)) => s == uri,
        _ => false,
    }
}

impl<'a> XpathNode<'a> for XNode<'a> {
    fn kind(self) -> XNodeKind {
        if self.attr.is_some() {
            return XNodeKind::Attribute;
        }
        match &self.node().borrow().kind {
            VNodeKind::Document
            | VNodeKind::DocumentFragment
            | VNodeKind::ShadowRoot { .. } => XNodeKind::Root,
            VNodeKind::Element(_) => XNodeKind::Element,
            // XPath 1.0 data model: CDATA is a text node; a
            // processing instruction has no kind in this
            // subset and reports as a comment (doctype
            // precedent below).
            VNodeKind::Text(_) | VNodeKind::CdataSection(_) => XNodeKind::Text,
            VNodeKind::Comment(_) | VNodeKind::ProcessingInstruction { .. } => {
                XNodeKind::Comment
            }
            // The XPath 1.0 data model has no doctype node; a doctype
            // can only be observed as a context node, where it
            // reports as a comment (see the module docs).
            VNodeKind::DocumentType { .. } => XNodeKind::Comment,
        }
    }

    fn parent(self) -> Option<Self> {
        if self.attr.is_some() {
            return Some(XNode { ptr: self.ptr, attr: None, order: self.order });
        }
        let parent = self.node().borrow().parent.clone()?;
        let upgraded = parent.upgrade()?;
        Some(XNode { ptr: Rc::as_ptr(&upgraded), attr: None, order: self.order })
    }

    fn children(self) -> impl Iterator<Item = Self> + 'a {
        let mut out: Vec<Self> = Vec::new();
        if self.attr.is_none() {
            let borrowed = self.node().borrow();
            if matches!(borrowed.kind, VNodeKind::Document | VNodeKind::Element(_)) {
                for child in &borrowed.children {
                    // Doctype nodes are invisible to every axis.
                    if matches!(child.borrow().kind, VNodeKind::DocumentType { .. }) {
                        continue;
                    }
                    out.push(XNode { ptr: Rc::as_ptr(child), attr: None, order: self.order });
                }
            }
        }
        out.into_iter()
    }

    fn attributes(self) -> impl Iterator<Item = Self> + 'a {
        let mut out: Vec<Self> = Vec::new();
        if self.attr.is_none() {
            let borrowed = self.node().borrow();
            if let VNodeKind::Element(data) = &borrowed.kind {
                for i in 0..data.attributes.len() {
                    out.push(XNode { ptr: self.ptr, attr: Some(i as u32), order: self.order });
                }
            }
        }
        out.into_iter()
    }

    fn namespaces(self) -> impl Iterator<Item = Self> + 'a {
        // Veyra's tree carries no in-scope namespace declarations per
        // element, so there are no namespace nodes.
        std::iter::empty()
    }

    fn expanded_name(self) -> Option<ExpandedName> {
        if let Some((name, _)) = self.attr_pair() {
            return Some(ExpandedName { namespace_uri: None, local_name: name });
        }
        match &self.node().borrow().kind {
            VNodeKind::Element(data) => Some(ExpandedName {
                namespace_uri: match &data.namespace {
                    Namespace::Html | Namespace::None => None,
                    Namespace::Svg => Some(SVG_NS.to_string()),
                    Namespace::MathMl => Some(MATHML_NS.to_string()),
                    Namespace::Other(s) => Some(s.clone()),
                },
                local_name: data.tag.clone(),
            }),
            _ => None,
        }
    }

    fn has_expanded_name(self, namespace_uri: Option<&str>, local_name: &str) -> bool {
        if let Some((name, _)) = self.attr_pair() {
            return namespace_uri.is_none() && name == local_name;
        }
        match &self.node().borrow().kind {
            VNodeKind::Element(data) => {
                local_name == data.tag && namespace_matches(&data.namespace, namespace_uri)
            }
            _ => false,
        }
    }

    fn string_value(self) -> String {
        match self.attr_pair() {
            Some((_, value)) => return value,
            None => {}
        }
        let borrowed = self.node().borrow();
        match &borrowed.kind {
            VNodeKind::Text(data)
            | VNodeKind::Comment(data)
            | VNodeKind::CdataSection(data)
            | VNodeKind::ProcessingInstruction { data, .. } => data.clone(),
            // Doctype has no string-value in the XPath data model.
            VNodeKind::DocumentType { .. } => String::new(),
            VNodeKind::Document
            | VNodeKind::Element(_)
            | VNodeKind::DocumentFragment
            | VNodeKind::ShadowRoot { .. } => {
                // Concatenation of all descendant text nodes, in
                // document order. A stack walk avoids holding a
                // borrow across the recursion.
                drop(borrowed);
                let mut out = String::new();
                let mut stack: Vec<XNode<'a>> = vec![self];
                while let Some(handle) = stack.pop() {
                    match &handle.node().borrow().kind {
                        VNodeKind::Text(data) | VNodeKind::CdataSection(data) => {
                            out.push_str(data)
                        }
                        VNodeKind::Document
                        | VNodeKind::Element(_)
                        | VNodeKind::DocumentFragment
                        | VNodeKind::ShadowRoot { .. } => {
                            let children: Vec<XNode<'a>> = handle.children().collect();
                            for child in children.into_iter().rev() {
                                stack.push(child);
                            }
                        }
                        _ => {}
                    }
                }
                out
            }
        }
    }

    fn with_string_value<R>(self, f: impl FnOnce(&str) -> R) -> R {
        // Lend the stored value without copying for the two kinds
        // that hold one (attribute values, text, comments).
        if let Some((_, value)) = self.attr_pair() {
            return f(&value);
        }
        let borrowed = self.node().borrow();
        match &borrowed.kind {
            VNodeKind::Text(data) | VNodeKind::Comment(data) => f(data),
            _ => {
                drop(borrowed);
                f(&self.string_value())
            }
        }
    }

    fn document_order(self, other: Self) -> Ordering {
        (self.ord(), self.sub()).cmp(&(other.ord(), other.sub()))
    }
}

/// A Veyra document, viewed as an XPath 1.0 document. Owns the
/// document-order map and an `Rc` to the root, keeping every handle
/// alive for the whole evaluation.
pub struct XpathDoc {
    root: NodeRef,
    order: HashMap<usize, OrderEntry>,
}

impl XpathDoc {
    /// Build the order map with one pre-order walk from `root`.
    /// Every node gets an index — including the doctype, so a
    /// doctype context node converts back to a `NodeRef` correctly;
    /// `children()` still never yields it (the XPath data model has
    /// no doctype node).
    pub fn new(root: NodeRef) -> Self {
        let mut order = HashMap::new();
        let mut next: u32 = 0;
        let mut stack: Vec<NodeRef> = vec![root.clone()];
        while let Some(node) = stack.pop() {
            let ptr = Rc::as_ptr(&node) as usize;
            if order.contains_key(&ptr) {
                continue;
            }
            order.insert(ptr, OrderEntry { ord: next, node: node.clone() });
            next += 1;
            let borrowed = node.borrow();
            if matches!(borrowed.kind, VNodeKind::Document | VNodeKind::Element(_)) {
                for child in borrowed.children.iter().rev() {
                    stack.push(child.clone());
                }
            }
        }
        XpathDoc { root, order }
    }

    fn root_handle(&self) -> XNode<'_> {
        XNode { ptr: Rc::as_ptr(&self.root), attr: None, order: &self.order }
    }
}

impl XpathDocument for XpathDoc {
    type N<'a> = XNode<'a>
    where
        Self: 'a;

    fn root(&self) -> Self::N<'_> {
        self.root_handle()
    }
}

// ---------------------------------------------------------------------------
// Evaluation entry point
// ---------------------------------------------------------------------------

/// The outcome of an XPath evaluation, with every XPath 1.0 §3.3–§3.5
/// conversion pre-computed while the crate's `Value` is alive, so the
/// binding never re-implements conversion semantics:
/// * `nodes` is `Some` (in document order) for node-set results,
///   `None` for scalar results;
/// * `string_value` / `number_value` / `boolean_value` are the
///   string/number/boolean conversions of the result, whatever its
///   natural type;
/// * `natural_type` is the `XPathResult` constant the DOM spec
///   assigns when `resultType` is `ANY_TYPE`: the scalar type for
///   scalar results, `UNORDERED_NODE_ITERATOR_TYPE` for node-sets.
pub struct XpathOutcome {
    pub nodes: Option<Vec<NodeRef>>,
    pub string_value: String,
    pub number_value: f64,
    pub boolean_value: bool,
    pub natural_type: u16,
}

/// Evaluate a parsed expression against a document.
///
/// `doc_root` is the document root the order map is built from;
/// `context` is the context node (the document itself for
/// `document.evaluate` with a null context, a start node for BiDi
/// `locateNodes`). `namespaces` maps each prefix the expression
/// references to the URI the resolver returned, or `None` when the
/// resolver answered null (an unbound prefix matches nothing, per
/// the crate's policy — the map simply has no entry for it).
pub fn evaluate_xpath(
    doc_root: &NodeRef,
    context: &NodeRef,
    parsed: &ParsedXpath,
    namespaces: &HashMap<String, Option<String>>,
) -> Result<XpathOutcome, XpathError> {
    let doc = XpathDoc::new(doc_root.clone());
    let context_handle = XNode {
        ptr: Rc::as_ptr(context),
        attr: None,
        order: &doc.order,
    };
    let lookup = |prefix: &str| -> Option<String> {
        namespaces.get(prefix).cloned().flatten()
    };
    let mut ctx = EvaluationContext::new(context_handle);
    ctx.namespaces = Some(&lookup);
    let value = xpath_eval::evaluate(&parsed.ast, &ctx)
        .map_err(|e| XpathError::Eval(e.to_string()))?;
    // The crate's own conversions, computed while the Value (and its
    // handles) are alive.
    let string_value = value.to_xpath_string();
    let number_value = value.to_number();
    let boolean_value = value.to_boolean();
    match value {
        Value::NodeSet(nodes) => {
            // The crate does not promise document order in the
            // returned set; sort it here (the core owns the order
            // map, so this is a cheap key sort).
            let mut ordered: Vec<XNode<'_>> = nodes;
            ordered.sort_by(|a, b| a.document_order(*b));
            let node_refs: Vec<NodeRef> = ordered.iter().map(|h| h.to_node_ref()).collect();
            Ok(XpathOutcome {
                nodes: Some(node_refs),
                string_value,
                number_value,
                boolean_value,
                natural_type: UNORDERED_NODE_ITERATOR_TYPE,
            })
        }
        Value::Number(_) => Ok(XpathOutcome {
            nodes: None,
            string_value,
            number_value,
            boolean_value,
            natural_type: NUMBER_TYPE,
        }),
        Value::String(_) => Ok(XpathOutcome {
            nodes: None,
            string_value,
            number_value,
            boolean_value,
            natural_type: STRING_TYPE,
        }),
        Value::Boolean(_) => Ok(XpathOutcome {
            nodes: None,
            string_value,
            number_value,
            boolean_value,
            natural_type: BOOLEAN_TYPE,
        }),
    }
}

/// Parse and evaluate in one call, with no namespace resolver
/// (every prefix is unbound and matches nothing). Convenience for
/// the BiDi `locateNodes` surface, which has no resolver.
pub fn evaluate_xpath_simple(
    doc_root: &NodeRef,
    context: &NodeRef,
    expr: &str,
) -> Result<XpathOutcome, XpathError> {
    let parsed = parse_xpath(expr)?;
    evaluate_xpath(doc_root, context, &parsed, &HashMap::new())
}
