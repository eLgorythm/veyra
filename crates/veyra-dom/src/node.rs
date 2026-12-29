//! DOM tree nodes: `Document`, `Element`, `Text`, `Comment`, `DocumentType`.
//!
//! Ownership model (Milestone 1): a tree of `Rc<RefCell<Node>>` with
//! `Weak` parent links, so no reference cycle can keep a detached subtree
//! alive. This is deliberately single-threaded; a multi-threaded redesign
//! is a Phase 2/7 item (see `docs/ARCHITECTURE.md` §6).

use std::cell::RefCell;
use std::fmt;
use std::rc::{Rc, Weak};

use crate::event::EventListener;

/// A strong reference to a DOM node.
pub type NodeRef = Rc<RefCell<Node>>;

/// Maximum tree depth. Deeper input is rejected with an error instead of
/// overflowing the stack during traversal / serialization.
pub const MAX_TREE_DEPTH: usize = 512;

/// HTML void elements: they never have children or an end tag.
pub fn is_void_element(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "source"
            | "track"
            | "wbr"
    )
}

/// XML namespace of an element. HTML elements use `Html`; SVG and
/// MathML elements carry their namespace so the tree builder can apply
/// foreign-content rules and the WPT dump can print `<svg tag>` /
/// `<math tag>`. `Other(uri)` (M86) holds an arbitrary namespace URI
/// from `document.createElementNS` — hence no `Copy`: the URI is a
/// heap string. `None` is the DOM null namespace: `createElementNS`
/// with a null/undefined/`""` namespace argument creates an element
/// whose `namespaceURI` is null (WPT
/// `Document-createElementNS.html`: "null namespace" / "undefined
/// namespace" / "empty string namespace" — the element is a plain
/// `Element`, NOT an `HTMLElement`). The parser never produces
/// `None`; only `createElementNS` does. `Node::namespace()` maps
/// this variant back to Rust `None`, so every `namespace()` caller
/// sees the DOM null.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Namespace {
    Html,
    Svg,
    MathMl,
    Other(String),
    None,
}

/// Well-known namespace URIs (DOM Standard).
pub const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
pub const SVG_NS: &str = "http://www.w3.org/2000/svg";
pub const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";
pub const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
pub const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

impl Namespace {
    /// Suffix used by the html5lib tree dump (`svg`, `math`); HTML
    /// elements have no suffix. `Other` never arises from parsing
    /// (the parser only produces the three known namespaces), so it
    /// prints the plain tag; `None` (null namespace) likewise.
    pub fn dump_suffix(&self) -> Option<&'static str> {
        match self {
            Namespace::Html => None,
            Namespace::Svg => Some("svg"),
            Namespace::MathMl => Some("math"),
            Namespace::Other(_) => None,
            Namespace::None => None,
        }
    }

    /// Resolve a `createElementNS` namespace argument (M86):
    /// `null` / `undefined` / `""` (all passed as `None` by the
    /// binding) is the DOM null namespace — NOT the HTML namespace
    /// (WPT `Document-createElementNS.html`: null/undefined/empty
    /// namespace gives `namespaceURI` null and a plain `Element`);
    /// the three known URIs map to their variants; anything else is
    /// kept verbatim as `Other`.
    pub fn from_uri(uri: Option<&str>) -> Option<Namespace> {
        match uri {
            None | Some("") => None,
            Some(XHTML_NS) => Some(Namespace::Html),
            Some(SVG_NS) => Some(Namespace::Svg),
            Some(MATHML_NS) => Some(Namespace::MathMl),
            Some(other) => Some(Namespace::Other(other.to_string())),
        }
    }

    /// The namespace URI for `Node.namespaceURI`. Only called with a
    /// non-null namespace (`Node::namespace()` filters `None` out);
    /// the `None` arm is unreachable through that path.
    pub fn uri(&self) -> String {
        match self {
            Namespace::Html => XHTML_NS.to_string(),
            Namespace::Svg => SVG_NS.to_string(),
            Namespace::MathMl => MATHML_NS.to_string(),
            Namespace::Other(uri) => uri.clone(),
            Namespace::None => String::new(),
        }
    }
}

/// Element payload: tag name + ordered attributes + namespace.
///
/// The tag is stored lower-cased for HTML elements; for foreign elements
/// the parser stores the spec-adjusted case (`foreignObject`,
/// `textPath`, …) — `tag_name()` therefore returns the stored form and
/// callers that need a case-insensitive comparison must lowercase it.
/// One attribute (M246): qualified name + value + namespace
/// URI (`None` = null namespace, the HTML-parser default).
/// Before M246 attributes were `(name, value)` pairs and the
/// NS family had nowhere honest to store the URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    pub name: String,
    pub value: String,
    pub namespace: Option<String>,
}

impl Attr {
    pub fn new(name: &str, value: &str) -> Self {
        Attr { name: name.to_string(), value: value.to_string(), namespace: None }
    }
    pub fn prefix(&self) -> Option<&str> {
        self.name.split_once(':').map(|(p, _)| p)
    }
    pub fn local_name(&self) -> &str {
        self.name.split_once(':').map(|(_, l)| l).unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementData {
    pub tag: String,
    pub attributes: Vec<Attr>,
    pub namespace: Namespace,
}

impl ElementData {
    pub fn new(tag: &str) -> Self {
        ElementData {
            tag: tag.to_ascii_lowercase(),
            attributes: Vec::new(),
            namespace: Namespace::Html,
        }
    }

    pub fn new_ns(tag: &str, namespace: Namespace) -> Self {
        // Foreign tag names keep their adjusted case (`foreignObject`,
        // `textPath`, `linearGradient`): the WHATWG dump format and the
        // DOM both print them case-sensitively. Only HTML tags are
        // lower-cased (in `ElementData::new`).
        ElementData {
            tag: tag.to_string(),
            attributes: Vec::new(),
            namespace,
        }
    }

    /// Attribute lookup: exact match first, then ASCII case-insensitive.
    /// HTML attribute names are lower-cased on set, so the exact match
    /// normally hits; foreign attributes keep their adjusted case
    /// (`viewBox`, `definitionURL`) and are found exactly.
    pub fn get_attribute(&self, name: &str) -> Option<&str> {
        if let Some(a) = self.attributes.iter().find(|a| a.name == name) {
            return Some(a.value.as_str());
        }
        let lower = name.to_ascii_lowercase();
        self.attributes
            .iter()
            .find(|a| a.name == lower)
            .map(|a| a.value.as_str())
    }

    pub fn set_attribute(&mut self, name: &str, value: &str) {
        // M207 A200-M23: only HTML elements lowercase the name
        // (DOM setAttribute); foreign elements keep case, so
        // setAttribute("viewBox") on an SVG element replaces the
        // parsed viewBox instead of adding a second "viewbox".
        if self.namespace != Namespace::Html {
            self.set_attribute_raw(name, value);
            return;
        }
        let name = name.to_ascii_lowercase();
        if let Some(slot) = self.attributes.iter_mut().find(|a| a.name == name) {
            slot.value = value.to_string();
        } else {
            self.attributes.push(Attr::new(&name, value));
        }
    }

    /// Store an attribute name verbatim (foreign content only — the
    /// parser has already applied the spec's case adjustments, e.g.
    /// `viewBox`). Replaces an existing attribute of the same name.
    pub fn set_attribute_raw(&mut self, name: &str, value: &str) {
        if let Some(slot) = self.attributes.iter_mut().find(|a| a.name == name) {
            slot.value = value.to_string();
        } else {
            self.attributes.push(Attr::new(name, value));
        }
    }

    pub fn remove_attribute(&mut self, name: &str) -> bool {
        // M207 A200-M23: foreign names are case-sensitive
        // (removeAttribute("viewBox") must remove viewBox).
        let before = self.attributes.len();
        if self.namespace != Namespace::Html {
            self.attributes.retain(|a| a.name != name);
        } else {
            let name = name.to_ascii_lowercase();
            self.attributes.retain(|a| a.name != name);
        }
        self.attributes.len() != before
    }

    pub fn has_attribute(&self, name: &str) -> bool {
        self.get_attribute(name).is_some()
    }

    /// M246 NS family: find by (namespace, local name). A
    /// null/empty namespace matches only null-namespace
    /// attributes (DOM Standard getAttributeNS).
    pub fn attribute_ns(&self, namespace: Option<&str>, local: &str) -> Option<&Attr> {
        let namespace = namespace.filter(|n| !n.is_empty());
        self.attributes
            .iter()
            .find(|a| a.namespace.as_deref() == namespace && a.local_name() == local)
    }

    pub fn set_attribute_ns(&mut self, namespace: Option<&str>, qualified: &str, value: &str) {
        let namespace = namespace.filter(|n| !n.is_empty()).map(str::to_string);
        let local = qualified.split_once(':').map(|(_, l)| l).unwrap_or(qualified);
        if let Some(slot) = self
            .attributes
            .iter_mut()
            .find(|a| a.namespace == namespace && a.local_name() == local)
        {
            slot.name = qualified.to_string();
            slot.value = value.to_string();
        } else {
            self.attributes.push(Attr {
                name: qualified.to_string(),
                value: value.to_string(),
                namespace,
            });
        }
    }

    pub fn remove_attribute_ns(&mut self, namespace: Option<&str>, local: &str) -> bool {
        let namespace = namespace.filter(|n| !n.is_empty());
        let before = self.attributes.len();
        self.attributes
            .retain(|a| !(a.namespace.as_deref() == namespace && a.local_name() == local));
        self.attributes.len() != before
    }
}

/// Shadow root mode (M180, DOM Standard "shadow root mode").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowMode {
    Open,
    Closed,
}

/// What kind of node this is. `PartialEq` is manual: the
/// shadow-root host `Weak` has no `PartialEq`, so two shadow
/// roots compare by mode + host pointer identity.
#[derive(Debug, Clone)]
pub enum NodeKind {
    Document,
    DocumentType {
        name: String,
        public_id: String,
        system_id: String,
    },
    Element(ElementData),
    Text(String),
    Comment(String),
    /// `CDATASection` (M243): nodeType 4, a Text subclass in
    /// the IDL. Only the XML parser produces it (HTML parsing
    /// treats CDATA as bogus comment outside foreign content).
    CdataSection(String),
    /// `ProcessingInstruction` (M243): nodeType 7, a
    /// CharacterData subclass; `target` is the PI name,
    /// `data` everything after the first whitespace run.
    ProcessingInstruction {
        target: String,
        data: String,
    },
    /// `DocumentFragment` (M180): nodeType 11. Children move into
    /// the parent on append/insert (DOM "insert" algorithm).
    DocumentFragment,
    /// `ShadowRoot` (M180): nodeType 11, a DocumentFragment
    /// subclass whose tree is encapsulated — `parent` stays
    /// `None` (spec `parentNode === null`); the host link is the
    /// only way out, and only composed walks cross it. The host
    /// keeps the root alive via `Node::shadow_root`.
    ShadowRoot {
        mode: ShadowMode,
        host: Weak<RefCell<Node>>,
    },
}

impl PartialEq for NodeKind {
    fn eq(&self, other: &Self) -> bool {
        use NodeKind::*;
        match (self, other) {
            (Document, Document) => true,
            (
                DocumentType { name: a, public_id: b, system_id: c },
                DocumentType { name: d, public_id: e, system_id: f },
            ) => a == d && b == e && c == f,
            (Element(a), Element(b)) => a == b,
            (Text(a), Text(b)) => a == b,
            (Comment(a), Comment(b)) => a == b,
            (CdataSection(a), CdataSection(b)) => a == b,
            (
                ProcessingInstruction { target: a, data: b },
                ProcessingInstruction { target: c, data: d },
            ) => a == c && b == d,
            (DocumentFragment, DocumentFragment) => true,
            (
                ShadowRoot { mode: a, host: b },
                ShadowRoot { mode: c, host: d },
            ) => a == c && Weak::ptr_eq(b, d),
            _ => false,
        }
    }
}

/// A single DOM node.
pub struct Node {
    pub kind: NodeKind,
    pub parent: Option<Weak<RefCell<Node>>>,
    pub children: Vec<NodeRef>,
    pub listeners: Vec<EventListener>,
    /// The shadow root attached to this element (M180), if any.
    /// Strong: the host owns its shadow tree. Never cloned
    /// (spec: cloning a host does not clone its shadow root
    /// unless `clonable` — Tier 1 ignores `clonable`).
    pub shadow_root: Option<NodeRef>,
    /// M202: the current `style` attribute was last written
    /// through CSSOM (`el.style.*`), not the parser /
    /// `setAttribute`. CSP `style-src-attr` blocks the latter
    /// but not CSSOM writes (Chrome parity); since CSSOM
    /// writes back into the attribute here, provenance is
    /// tracked explicitly. Approximation: one CSSOM write
    /// unblocks the whole attribute (recorded deviation).
    pub style_from_cssom: bool,
    /// M222: `<dialog>` modal flag (spec internal slot; the
    /// `open` attribute alone does not make a dialog modal).
    pub dialog_modal: bool,
    /// M222: `<dialog>` returnValue slot (not an attribute).
    pub dialog_return_value: String,
    /// M222: top-layer sequence for modal dialogs (paint order).
    pub dialog_top_seq: u64,
    /// M262: popover showing state (spec internal slot; the
    /// single source style/paint/JS all read).
    pub popover_open: bool,
    /// M262: top-layer sequence for an open popover; shares
    /// the sequence space with `dialog_top_seq`.
    pub popover_top_seq: u64,
    /// M263: fullscreen state + shared top-layer sequence.
    pub fullscreen: bool,
    pub fullscreen_top_seq: u64,
    /// M264: interaction state for selector matching (spec
    /// internal slots, dialog_modal pattern). `focused` /
    /// `focus_visible` on the focused element only;
    /// `focus_within` / `hover` / `active` on the target AND
    /// its ancestors (Selectors 4 semantics), maintained by
    /// the focus/mouse paths that own the state.
    pub focused: bool,
    pub focus_visible: bool,
    pub focus_within: bool,
    pub hover: bool,
    pub active: bool,
    /// M264: on a Document node, the current URL fragment
    /// (percent-decoded, no `#`) for `:target`; `None` = no
    /// fragment. Maintained by the engine navigation paths.
    pub document_fragment: Option<String>,
    /// M239: live CSSOM sheet state for a `<style>`/`<link>`
    /// element (a `veyra_css::cssom::SheetRef`, type-erased —
    /// `veyra-dom` depends on nothing, so the concrete type
    /// lives behind `Any` and `veyra-style`/`veyra-js`
    /// downcast it). `None` until first CSSOM access or style
    /// collect; a clone starts with `None` (its own sheet).
    pub sheet_state: Option<Rc<dyn std::any::Any>>,
    /// M239: adopted constructed sheets for a Document or
    /// ShadowRoot node (`Rc<RefCell<Vec<SheetRef>>>`, likewise
    /// type-erased). Cascade order: after this root's own
    /// style/link sheets.
    pub adopted_sheets: Option<Rc<dyn std::any::Any>>,
    /// M242: a Document node whose primary interface is
    /// HTMLDocument (parsed/main document) vs plain Document
    /// (`new Document()`, XHR responseXML). Only meaningful
    /// for `NodeKind::Document`.
    pub html_document: bool,
    /// M243: a Document node's content type (`text/html` for
    /// the parsed/main document, the DOMParser type for a
    /// DOMParser document, `application/xml` for
    /// `new Document()`). `None` = derive from
    /// `html_document`. Only meaningful for
    /// `NodeKind::Document`.
    pub document_content_type: Option<String>,
    /// M243: a Document node's quirks flag (`compatMode`
    /// BackCompat). Stamped by the HTML parser; XML and
    /// plain documents stay false (CSS1Compat).
    pub quirks_mode: bool,
}

impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Node")
            .field("kind", &self.kind)
            .field("children", &self.children.len())
            .field("listeners", &self.listeners.len())
            .finish()
    }
}

impl Node {
    pub fn new(kind: NodeKind) -> NodeRef {
        Rc::new(RefCell::new(Node {
            kind,
            parent: None,
            children: Vec::new(),
            listeners: Vec::new(),
            shadow_root: None,
            style_from_cssom: false,
            dialog_modal: false,
            dialog_return_value: String::new(),
            dialog_top_seq: 0,
            popover_open: false,
            popover_top_seq: 0,
            fullscreen: false,
            fullscreen_top_seq: 0,
            focused: false,
            focus_visible: false,
            focus_within: false,
            hover: false,
            active: false,
            document_fragment: None,
            sheet_state: None,
            adopted_sheets: None,
            html_document: false,
            document_content_type: None,
            quirks_mode: false,
        }))
    }

    /// A parsed/main document: primary interface
    /// HTMLDocument (M242).
    pub fn document() -> NodeRef {
        let node = Self::new(NodeKind::Document);
        node.borrow_mut().html_document = true;
        node
    }

    /// A plain Document (`new Document()`, XHR responseXML):
    /// primary interface Document, not HTMLDocument (M242).
    pub fn plain_document() -> NodeRef {
        Self::new(NodeKind::Document)
    }

    /// M246: a DocumentType node (createDocumentType).
    pub fn document_type(name: &str, public_id: &str, system_id: &str) -> NodeRef {
        Self::new(NodeKind::DocumentType {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        })
    }

    pub fn element(tag: &str) -> NodeRef {
        Self::new(NodeKind::Element(ElementData::new(tag)))
    }

    pub fn element_ns(tag: &str, namespace: Namespace) -> NodeRef {
        Self::new(NodeKind::Element(ElementData::new_ns(tag, namespace)))
    }

    /// Shallow clone: same tag, attributes and namespace, no children,
    /// no listeners. Used by the adoption agency algorithm.
    pub fn clone_shallow(node: &NodeRef) -> NodeRef {
        match &node.borrow().kind {
            NodeKind::Element(data) => {
                Self::new(NodeKind::Element(data.clone()))
            }
            _ => node.clone(),
        }
    }

    pub fn text(data: &str) -> NodeRef {
        Self::new(NodeKind::Text(data.to_string()))
    }

    pub fn comment(data: &str) -> NodeRef {
        Self::new(NodeKind::Comment(data.to_string()))
    }

    pub fn cdata_section(data: &str) -> NodeRef {
        Self::new(NodeKind::CdataSection(data.to_string()))
    }

    pub fn processing_instruction(target: &str, data: &str) -> NodeRef {
        Self::new(NodeKind::ProcessingInstruction {
            target: target.to_string(),
            data: data.to_string(),
        })
    }

    pub fn document_fragment() -> NodeRef {
        Self::new(NodeKind::DocumentFragment)
    }

    /// Create a shadow root for `host` and attach it (M180).
    /// The caller checked the host has no shadow root yet.
    pub fn shadow_root(host: &NodeRef, mode: ShadowMode) -> NodeRef {
        let root = Self::new(NodeKind::ShadowRoot {
            mode,
            host: Rc::downgrade(host),
        });
        host.borrow_mut().shadow_root = Some(root.clone());
        root
    }

    pub fn doctype(name: &str, public_id: &str, system_id: &str) -> NodeRef {
        Self::new(NodeKind::DocumentType {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        })
    }

    /// DOM `nodeName`: upper-cased tag for elements, `#text`,
    /// `#comment`, `#document`, doctype name otherwise.
    pub fn node_name(&self) -> String {
        match &self.kind {
            NodeKind::Document => "#document".to_string(),
            NodeKind::DocumentType { name, .. } => name.clone(),
            NodeKind::Element(data) => data.tag.to_ascii_uppercase(),
            NodeKind::Text(_) => "#text".to_string(),
            NodeKind::Comment(_) => "#comment".to_string(),
            NodeKind::CdataSection(_) => "#cdata-section".to_string(),
            NodeKind::ProcessingInstruction { target, .. } => target.clone(),
            NodeKind::DocumentFragment | NodeKind::ShadowRoot { .. } => {
                "#document-fragment".to_string()
            }
        }
    }

    pub fn tag_name(&self) -> Option<&str> {
        match &self.kind {
            NodeKind::Element(data) => Some(&data.tag),
            _ => None,
        }
    }

    pub fn namespace(&self) -> Option<Namespace> {
        match &self.kind {
            // `Namespace::None` is the DOM null namespace: report it
            // as Rust `None` so `namespaceURI` is null and no
            // namespace comparison ever matches it.
            NodeKind::Element(data) => match data.namespace {
                Namespace::None => None,
                ref ns => Some(ns.clone()),
            },
            _ => None,
        }
    }

    /// Tag name lower-cased (foreign adjusted names fold back, so
    /// `foreignObject` compares as `foreignobject`).
    pub fn tag_name_lower(&self) -> Option<String> {
        self.tag_name().map(|t| t.to_ascii_lowercase())
    }

    /// Case-insensitive tag comparison without allocating (hot path:
    /// stack scans call this once per element per token).
    pub fn tag_eq_ignore_case(&self, tag: &str) -> bool {
        match self.tag_name() {
            Some(t) => t.eq_ignore_ascii_case(tag),
            None => false,
        }
    }

    /// Whether this element fetches, sizes and paints like an
    /// `<img>`: an `<img>` itself, or an `<input type=image>`
    /// (the `type` value is compared ASCII case-insensitively,
    /// per the HTML spec). ONE predicate shared by the resource
    /// collector, the preload scan, the size feed, the layout
    /// intrinsic-size branches and paint (M56) — do not
    /// re-implement the tag check per crate.
    pub fn is_image_element(&self) -> bool {
        if self.tag_eq_ignore_case("img") {
            return true;
        }
        if !self.tag_eq_ignore_case("input") {
            return false;
        }
        self.get_attribute("type")
            .is_some_and(|t| t.eq_ignore_ascii_case("image"))
    }

    /// `<canvas>` (M85): a replaced element whose bitmap is
    /// owned by the JS canvas surface, not by the resource
    /// loader — kept separate from `is_image_element` on
    /// purpose (no `src`, no image cache entry).
    pub fn is_canvas_element(&self) -> bool {
        self.tag_eq_ignore_case("canvas")
    }

    pub fn set_attribute_raw(&mut self, name: &str, value: &str) {
        if let NodeKind::Element(data) = &mut self.kind {
            data.set_attribute_raw(name, value);
        }
    }

    /// M246: set an attribute with its namespace URI (XML
    /// parser + setAttributeNS).
    pub fn set_attribute_ns(&mut self, namespace: Option<&str>, name: &str, value: &str) {
        if let NodeKind::Element(data) = &mut self.kind {
            data.set_attribute_ns(namespace, name, value);
        }
    }

    pub fn is_element(&self) -> bool {
        matches!(self.kind, NodeKind::Element(_))
    }

    pub fn is_text(&self) -> bool {
        matches!(self.kind, NodeKind::Text(_))
    }

    pub fn is_shadow_root(&self) -> bool {
        matches!(self.kind, NodeKind::ShadowRoot { .. })
    }

    pub fn shadow_mode(&self) -> Option<ShadowMode> {
        match &self.kind {
            NodeKind::ShadowRoot { mode, .. } => Some(*mode),
            _ => None,
        }
    }

    pub fn get_attribute(&self, name: &str) -> Option<&str> {
        match &self.kind {
            NodeKind::Element(data) => data.get_attribute(name),
            _ => None,
        }
    }

    pub fn set_attribute(&mut self, name: &str, value: &str) {
        if let NodeKind::Element(data) = &mut self.kind {
            data.set_attribute(name, value);
        }
    }

    pub fn remove_attribute(&mut self, name: &str) -> bool {
        match &mut self.kind {
            NodeKind::Element(data) => data.remove_attribute(name),
            _ => false,
        }
    }
}

/// Errors from tree mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomError {
    /// The reference node is not a child of the parent.
    NotAChild,
    /// The operation would create a cycle or exceed the depth limit.
    HierarchyRequest,
    /// The node type cannot be inserted here (e.g. a Document as a child).
    InvalidNodeType,
}

impl fmt::Display for DomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DomError::NotAChild => write!(f, "reference node is not a child"),
            DomError::HierarchyRequest => {
                write!(f, "operation would create a cycle or exceed max depth")
            }
            DomError::InvalidNodeType => write!(f, "node type cannot be inserted here"),
        }
    }
}

impl std::error::Error for DomError {}

/// The host element of a shadow root node (M180), if `node` is
/// one and the host is still alive.
pub fn shadow_host(node: &NodeRef) -> Option<NodeRef> {
    match &node.borrow().kind {
        NodeKind::ShadowRoot { host, .. } => host.upgrade(),
        _ => None,
    }
}

/// Shadow-including parent (M180): the tree parent, or — for a
/// shadow root — its host. Composed walks (event path,
/// `isConnected`, cycle checks) cross the boundary through
/// this; plain tree walks use `parent_node` and stop.
pub fn composed_parent(node: &NodeRef) -> Option<NodeRef> {
    parent_node(node).or_else(|| shadow_host(node))
}

/// The root of `node`'s tree (M180, DOM `getRootNode`): walk
/// parents to the top; with `composed`, keep crossing shadow
/// roots into their hosts until the document (or a detached
/// top) is reached.
pub fn root_of(node: &NodeRef, composed: bool) -> NodeRef {
    let mut current = node.clone();
    loop {
        let next = if composed {
            composed_parent(&current)
        } else {
            parent_node(&current)
        };
        match next {
            Some(parent) => current = parent,
            None => return current,
        }
    }
}

/// The slot a light child is assigned to (M180 Tier 1): the
/// parent must be a shadow host; the child's `slot` attribute
/// (default "") names the slot; the first `<slot>` in the
/// shadow tree with that `name` wins. `None` when the parent
/// has no shadow root or no slot matches.
pub fn assigned_slot(node: &NodeRef) -> Option<NodeRef> {
    let parent = parent_node(node)?;
    let root = parent.borrow().shadow_root.clone()?;
    let wanted = node
        .borrow()
        .get_attribute("slot")
        .unwrap_or_default()
        .to_string();
    find_slot(&root, &wanted)
}

/// First `<slot name=wanted>` in tree order under `root`
/// (descending into nested shadow trees is NOT done — slots
/// only assign from their own tree).
pub fn find_slot(root: &NodeRef, wanted: &str) -> Option<NodeRef> {
    let children = root.borrow().children.clone();
    for child in children {
        let is_match = {
            let borrowed = child.borrow();
            borrowed.tag_name_lower().as_deref() == Some("slot")
                && borrowed.get_attribute("name").unwrap_or_default() == wanted
        };
        if is_match {
            return Some(child);
        }
        if let Some(found) = find_slot(&child, wanted) {
            return Some(found);
        }
    }
    None
}

/// Nodes assigned to `slot` (M180): the host's light children
/// whose `slot` attribute names this slot, in tree order.
/// With `flatten`, an unassigned slot yields its fallback
/// children (recursively flattened when a fallback child is
/// itself an assigned slot).
pub fn assigned_nodes(slot: &NodeRef, flatten: bool) -> Vec<NodeRef> {
    let root = root_of(slot, false);
    let Some(host) = shadow_host(&root) else {
        return Vec::new();
    };
    let wanted = slot
        .borrow()
        .get_attribute("name")
        .unwrap_or_default()
        .to_string();
    // Only the FIRST slot of a given name receives assignment.
    let assigned: Vec<NodeRef> = if find_slot(&root, &wanted)
        .map(|first| Rc::ptr_eq(&first, slot))
        .unwrap_or(false)
    {
        host.borrow()
            .children
            .iter()
            .filter(|child| {
                child.borrow().get_attribute("slot").unwrap_or_default() == wanted
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    if !assigned.is_empty() || !flatten {
        return assigned;
    }
    // Fallback content: the slot's own children, flattened.
    let mut out = Vec::new();
    let fallback = slot.borrow().children.clone();
    for child in fallback {
        if child.borrow().tag_name_lower().as_deref() == Some("slot") {
            let inner = assigned_nodes(&child, true);
            if inner.is_empty() {
                out.push(child);
            } else {
                out.extend(inner);
            }
        } else {
            out.push(child);
        }
    }
    out
}

/// Elements that may host a shadow root (DOM Standard
/// `attachShadow` valid-shadow-host list) plus any custom
/// element name (contains a hyphen, not a reserved name).
pub fn valid_shadow_host(tag: &str) -> bool {
    matches!(
        tag,
        "article"
            | "aside"
            | "blockquote"
            | "body"
            | "div"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "main"
            | "nav"
            | "p"
            | "section"
            | "span"
    ) || (tag.contains('-')
        && !matches!(
            tag,
            "annotation-xml"
                | "color-profile"
                | "font-face"
                | "font-face-src"
                | "font-face-uri"
                | "font-face-format"
                | "font-face-name"
                | "missing-glyph"
        ))
}

/// Declarative shadow DOM (M180 Tier 1): every
/// `<template shadowrootmode="open|closed">` whose parent is a
/// valid host without a shadow root becomes that host's
/// shadow tree (template children move in, template removed).
/// Runs as a post-parse transform — the parser itself keeps
/// template contents as direct children. Recurses into light
/// children and into attached shadow trees (nested DSD).
pub fn attach_declarative_shadow_roots(root: &NodeRef) {
    let children = root.borrow().children.clone();
    for child in children {
        let mode = if child.borrow().tag_name_lower().as_deref() == Some("template") {
            match child.borrow().get_attribute("shadowrootmode") {
                Some("open") => Some(ShadowMode::Open),
                Some("closed") => Some(ShadowMode::Closed),
                _ => None,
            }
        } else {
            None
        };
        if let Some(mode) = mode {
            let host_ok = root.borrow().tag_name_lower().map(|t| valid_shadow_host(&t)).unwrap_or(false)
                && root.borrow().shadow_root.is_none();
            if host_ok {
                let shadow = Node::shadow_root(root, mode);
                let grandchildren = child.borrow().children.clone();
                for grandchild in grandchildren {
                    let _ = append_child(&shadow, grandchild);
                }
                let _ = remove_child(root, &child);
                attach_declarative_shadow_roots(&shadow);
                continue;
            }
        }
        attach_declarative_shadow_roots(&child);
        if let Some(shadow) = child.borrow().shadow_root.clone() {
            attach_declarative_shadow_roots(&shadow);
        }
    }
}

fn depth_of(node: &NodeRef) -> usize {
    let mut depth = 0;
    let mut current = composed_parent(node);
    while let Some(p) = current {
        depth += 1;
        if depth > MAX_TREE_DEPTH {
            return depth;
        }
        current = composed_parent(&p);
    }
    depth
}


/// M200 A200-H18: height of a subtree (iterative, capped).
fn subtree_height(root: &NodeRef) -> usize {
    let mut max = 0usize;
    let mut stack: Vec<(NodeRef, usize)> = vec![(root.clone(), 1)];
    while let Some((n, d)) = stack.pop() {
        max = max.max(d);
        if max > MAX_TREE_DEPTH { return max; }
        for c in &n.borrow().children {
            stack.push((c.clone(), d + 1));
        }
        if let Some(sr) = &n.borrow().shadow_root {
            stack.push((sr.clone(), d + 1));
        }
    }
    max
}

fn is_ancestor(possible_ancestor: &NodeRef, node: &NodeRef) -> bool {
    // Shadow-including (M180): appending a host into its own
    // shadow tree must be a cycle, not a loop.
    let mut current = composed_parent(node);
    while let Some(p) = current {
        if Rc::ptr_eq(&p, possible_ancestor) {
            return true;
        }
        current = composed_parent(&p);
    }
    false
}

/// Detach `child` from its current parent, if any.
pub fn detach(child: &NodeRef) {
    let had_parent = parent_node(child).is_some();
    let was_connected = crate::reactions::is_connected(child);
    if let Some(parent) = parent_node(child) {
        // M236: pre-remove live-range step (move = remove +
        // insert; boundaries inside the moved subtree relocate
        // to the removal point per DOM "remove", then the
        // insert step shifts parent boundaries).
        if let Some(index) = parent
            .borrow()
            .children
            .iter()
            .position(|c| Rc::ptr_eq(c, child))
        {
            crate::live_range::on_pre_remove(&parent, index, child);
        }
        let mut parent = parent.borrow_mut();
        parent.children.retain(|c| !Rc::ptr_eq(c, child));
    }
    child.borrow_mut().parent = None;
    if had_parent {
        crate::reactions::emit(crate::reactions::ReactionEvent::Removed(
            child.clone(),
            was_connected,
        ));
    }
}

/// M207 A200-M23: pre-validate every child of a fragment before
/// moving any of them, so a failing insert is atomic (no partial
/// move). Mirrors the checks in append_child/insert_before.
fn validate_fragment_children(parent: &NodeRef, fragment: &NodeRef) -> Result<(), DomError> {
    for grandchild in fragment.borrow().children.clone() {
        if matches!(
            grandchild.borrow().kind,
            NodeKind::Document | NodeKind::ShadowRoot { .. }
        ) {
            return Err(DomError::InvalidNodeType);
        }
        if Rc::ptr_eq(parent, &grandchild) || is_ancestor(&grandchild, parent) {
            return Err(DomError::HierarchyRequest);
        }
        if depth_of(parent) + subtree_height(&grandchild) > MAX_TREE_DEPTH {
            return Err(DomError::HierarchyRequest);
        }
    }
    Ok(())
}

/// Append `child` to `parent`. The child is first detached from any
/// previous parent. Fails on cycles, depth overflow, and Document children.
pub fn append_child(parent: &NodeRef, child: NodeRef) -> Result<(), DomError> {
    if matches!(
        child.borrow().kind,
        NodeKind::Document | NodeKind::ShadowRoot { .. }
    ) {
        return Err(DomError::InvalidNodeType);
    }
    // DocumentFragment (M180): its children move, in order;
    // the fragment itself is left empty (DOM "insert").
    if matches!(child.borrow().kind, NodeKind::DocumentFragment) {
        validate_fragment_children(parent, &child)?;
        let grandchildren = child.borrow().children.clone();
        for grandchild in grandchildren {
            append_child(parent, grandchild)?;
        }
        return Ok(());
    }
    if Rc::ptr_eq(parent, &child) || is_ancestor(&child, parent) {
        return Err(DomError::HierarchyRequest);
    }
    if depth_of(parent) + subtree_height(&child) > MAX_TREE_DEPTH {
        return Err(DomError::HierarchyRequest);
    }
    detach(&child);
    child.borrow_mut().parent = Some(Rc::downgrade(parent));
    crate::live_range::on_insert(parent, parent.borrow().children.len(), 1);
    parent.borrow_mut().children.push(child.clone());
    let connected = crate::reactions::is_connected(&child);
    crate::reactions::emit(crate::reactions::ReactionEvent::Inserted(child, connected));
    Ok(())
}

/// Insert `child` before `reference` (or append when `reference` is `None`).
pub fn insert_before(
    parent: &NodeRef,
    child: NodeRef,
    reference: Option<&NodeRef>,
) -> Result<(), DomError> {
    let Some(reference) = reference else {
        return append_child(parent, child);
    };
    let index = parent
        .borrow()
        .children
        .iter()
        .position(|c| Rc::ptr_eq(c, reference))
        .ok_or(DomError::NotAChild)?;
    if matches!(
        child.borrow().kind,
        NodeKind::Document | NodeKind::ShadowRoot { .. }
    ) {
        return Err(DomError::InvalidNodeType);
    }
    if matches!(child.borrow().kind, NodeKind::DocumentFragment) {
        validate_fragment_children(parent, &child)?;
        // Children move in order before the reference; insert
        // in reverse so order is preserved.
        let grandchildren = child.borrow().children.clone();
        for grandchild in grandchildren.into_iter().rev() {
            insert_before(parent, grandchild, Some(reference))?;
        }
        return Ok(());
    }
    if Rc::ptr_eq(parent, &child) || is_ancestor(&child, parent) {
        return Err(DomError::HierarchyRequest);
    }
    if depth_of(parent) + subtree_height(&child) > MAX_TREE_DEPTH {
        return Err(DomError::HierarchyRequest);
    }
    detach(&child);
    child.borrow_mut().parent = Some(Rc::downgrade(parent));
    // Recompute: detaching may have shifted the reference.
    let index = parent
        .borrow()
        .children
        .iter()
        .position(|c| Rc::ptr_eq(c, reference))
        .unwrap_or(index.min(parent.borrow().children.len()));
    crate::live_range::on_insert(parent, index, 1);
    parent.borrow_mut().children.insert(index, child.clone());
    let connected = crate::reactions::is_connected(&child);
    crate::reactions::emit(crate::reactions::ReactionEvent::Inserted(child, connected));
    Ok(())
}

/// Remove `child` from `parent` and return it.
pub fn remove_child(parent: &NodeRef, child: &NodeRef) -> Result<NodeRef, DomError> {
    let index = parent
        .borrow()
        .children
        .iter()
        .position(|c| Rc::ptr_eq(c, child))
        .ok_or(DomError::NotAChild)?;
    crate::live_range::on_pre_remove(parent, index, child);
    let was_connected = crate::reactions::is_connected(child);
    let removed = parent.borrow_mut().children.remove(index);
    removed.borrow_mut().parent = None;
    crate::reactions::emit(crate::reactions::ReactionEvent::Removed(
        removed.clone(),
        was_connected,
    ));
    Ok(removed)
}

/// Replace `old` with `new` under `parent`.
pub fn replace_child(
    parent: &NodeRef,
    new_child: NodeRef,
    old_child: &NodeRef,
) -> Result<NodeRef, DomError> {
    // M207 A200-M23: replaceChild(x, x) is a no-op returning x
    // (the old insert-then-remove deleted x). Also verify old is
    // a child and new is insertable BEFORE mutating, so a failed
    // replace leaves the tree untouched.
    if Rc::ptr_eq(&new_child, old_child) {
        if parent.borrow().children.iter().any(|c| Rc::ptr_eq(c, old_child)) {
            return Ok(new_child);
        }
        return Err(DomError::NotAChild);
    }
    if !parent.borrow().children.iter().any(|c| Rc::ptr_eq(c, old_child)) {
        return Err(DomError::NotAChild);
    }
    if matches!(
        new_child.borrow().kind,
        NodeKind::Document | NodeKind::ShadowRoot { .. }
    ) {
        return Err(DomError::InvalidNodeType);
    }
    if matches!(new_child.borrow().kind, NodeKind::DocumentFragment) {
        validate_fragment_children(parent, &new_child)?;
    } else {
        if Rc::ptr_eq(parent, &new_child) || is_ancestor(&new_child, parent) {
            return Err(DomError::HierarchyRequest);
        }
        if depth_of(parent) + subtree_height(&new_child) > MAX_TREE_DEPTH {
            return Err(DomError::HierarchyRequest);
        }
    }
    insert_before(parent, new_child, Some(old_child))?;
    remove_child(parent, old_child)
}

/// Clone a node. Listeners are not cloned. Children are cloned when
/// `deep` is true.
pub fn clone_node(node: &NodeRef, deep: bool) -> NodeRef {
    let borrowed = node.borrow();
    // A shadow root clones as a plain DocumentFragment (M180
    // Tier 1 adjudication); a host clone never carries its
    // shadow root (`Node::new` starts with `shadow_root: None`).
    let kind = match &borrowed.kind {
        NodeKind::ShadowRoot { .. } => NodeKind::DocumentFragment,
        other => other.clone(),
    };
    let cloned = Node::new(kind);
    cloned.borrow_mut().html_document = borrowed.html_document;
    cloned.borrow_mut().document_content_type =
        borrowed.document_content_type.clone();
    cloned.borrow_mut().quirks_mode = borrowed.quirks_mode;
    if deep {
        drop(borrowed);
        for child in node.borrow().children.iter() {
            let child_clone = clone_node(child, true);
            let _ = append_child(&cloned, child_clone);
        }
    }
    cloned
}

/// Strong reference to the parent, if it is still alive.
pub fn parent_node(node: &NodeRef) -> Option<NodeRef> {
    node.borrow().parent.as_ref()?.upgrade()
}

pub fn previous_sibling(node: &NodeRef) -> Option<NodeRef> {
    let parent = parent_node(node)?;
    let siblings = &parent.borrow().children;
    let index = siblings.iter().position(|c| Rc::ptr_eq(c, node))?;
    if index == 0 {
        None
    } else {
        Some(siblings[index - 1].clone())
    }
}

pub fn next_sibling(node: &NodeRef) -> Option<NodeRef> {
    let parent = parent_node(node)?;
    let siblings = &parent.borrow().children;
    let index = siblings.iter().position(|c| Rc::ptr_eq(c, node))?;
    siblings.get(index + 1).cloned()
}

/// Concatenated text of a node and its descendants.
pub fn text_content(node: &NodeRef) -> String {
    let borrowed = node.borrow();
    match &borrowed.kind {
        NodeKind::Text(data) | NodeKind::CdataSection(data) => data.clone(),
        NodeKind::Comment(_)
        | NodeKind::ProcessingInstruction { .. }
        | NodeKind::DocumentType { .. } => String::new(),
        NodeKind::Document
        | NodeKind::Element(_)
        | NodeKind::DocumentFragment
        | NodeKind::ShadowRoot { .. } => {
            let children = borrowed.children.clone();
            drop(borrowed);
            let mut out = String::new();
            for child in children {
                out.push_str(&text_content(&child));
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_parent_links() {
        let doc = Node::document();
        let html = Node::element("html");
        append_child(&doc, html.clone()).unwrap();
        assert_eq!(parent_node(&html).unwrap().borrow().node_name(), "#document");
        assert_eq!(doc.borrow().children.len(), 1);
    }

    #[test]
    fn cycle_is_rejected() {
        let a = Node::element("div");
        let b = Node::element("span");
        append_child(&a, b.clone()).unwrap();
        assert_eq!(append_child(&b, a.clone()), Err(DomError::HierarchyRequest));
    }

    #[test]
    fn attributes_are_case_insensitive_and_replaceable() {
        let el = Node::element("DIV");
        el.borrow_mut().set_attribute("ID", "main");
        assert_eq!(el.borrow().get_attribute("id"), Some("main"));
        // set_attribute replaces (DOM semantics); first-wins applies at
        // parse time for duplicate attributes in markup (see tokenizer).
        el.borrow_mut().set_attribute("id", "other");
        assert_eq!(el.borrow().get_attribute("id"), Some("other"));
        assert_eq!(el.borrow().tag_name(), Some("div"));
    }

    #[test]
    fn shadow_root_tree_is_encapsulated() {
        let host = Node::element("div");
        let root = Node::shadow_root(&host, ShadowMode::Open);
        let inner = Node::element("span");
        append_child(&root, inner.clone()).unwrap();
        assert!(parent_node(&root).is_none());
        assert_eq!(shadow_host(&root).unwrap().borrow().node_name(), "DIV");
        assert!(Rc::ptr_eq(&root_of(&inner, false), &root));
        assert!(Rc::ptr_eq(&root_of(&inner, true), &host));
        // Host into its own shadow tree is a cycle.
        assert_eq!(
            append_child(&inner, host.clone()),
            Err(DomError::HierarchyRequest)
        );
        // A shadow root itself cannot be inserted.
        assert_eq!(
            append_child(&host, root.clone()),
            Err(DomError::InvalidNodeType)
        );
    }

    #[test]
    fn fragment_children_move_on_append() {
        let frag = Node::document_fragment();
        append_child(&frag, Node::element("b")).unwrap();
        append_child(&frag, Node::text("x")).unwrap();
        let host = Node::element("div");
        append_child(&host, frag.clone()).unwrap();
        assert_eq!(host.borrow().children.len(), 2);
        assert_eq!(frag.borrow().children.len(), 0);
        assert_eq!(text_content(&host), "x");
    }

    #[test]
    fn slot_assignment_and_fallback() {
        let host = Node::element("div");
        let root = Node::shadow_root(&host, ShadowMode::Open);
        let slot = Node::element("slot");
        append_child(&slot, Node::text("fallback")).unwrap();
        append_child(&root, slot.clone()).unwrap();
        let named = Node::element("slot");
        named.borrow_mut().set_attribute("name", "title");
        append_child(&root, named.clone()).unwrap();
        let light = Node::element("p");
        append_child(&host, light.clone()).unwrap();
        let titled = Node::element("h1");
        titled.borrow_mut().set_attribute("slot", "title");
        append_child(&host, titled.clone()).unwrap();
        assert_eq!(assigned_nodes(&slot, false).len(), 1);
        assert!(Rc::ptr_eq(&assigned_nodes(&named, false)[0], &titled));
        assert!(Rc::ptr_eq(&assigned_slot(&light).unwrap(), &slot));
        // Remove the light child: fallback shows when flattened.
        remove_child(&host, &light).unwrap();
        let flat = assigned_nodes(&slot, true);
        assert_eq!(flat.len(), 1);
        assert_eq!(text_content(&flat[0]), "fallback");
    }

    #[test]
    fn clone_deep_is_independent() {
        let root = Node::element("div");
        let kid = Node::text("hello");
        append_child(&root, kid).unwrap();
        let copy = clone_node(&root, true);
        assert_eq!(text_content(&copy), "hello");
        assert_eq!(copy.borrow().children.len(), 1);
        assert!(parent_node(&copy.borrow().children[0]).is_some());
    }
}
