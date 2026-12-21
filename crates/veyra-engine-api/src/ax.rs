//! Accessibility tree (M153, CDP `Accessibility` domain, Tier 1).
//!
//! Builds a Chrome-shaped accessibility tree from the DOM plus
//! computed style — no geometry (no layout boxes), no events, no
//! shadow DOM / iframes. One stateless rebuild per call: the tree
//! is computed fresh from the live document every time, so the
//! `AXNodeId`s are stable within a document: each id IS the
//! node's backend DOM id (`DomRegistry::id_for` — assigned
//! lazily on first sight, never reused while the document
//! lives; M163 D1). That is what `getChildAXNodes` relies on
//! and what makes a `nodesUpdated` diff-by-id correct — a
//! per-build counter would shift after any mutation and a
//! previously-handed-out id could resolve to a different node
//! (the M153 scheme; see the M163 eval §2). Ids are NOT stable
//! across documents: the registry is cleared on every load, so
//! a new document re-mints ids from 1.
//!
//! Spec sources (live text, read 2026-11-30 — see the eval §2
//! for the exact sections and the plan corrections they forced):
//! * WAI-ARIA 1.2 §5.2.8.4/§5.2.8.5/§5.2.8.6 (name-from-author,
//!   name-from-content roles, name-prohibited roles).
//! * Accessible Name and Description Computation 1.2, §4.1/§4.2
//!   (steps 2A–2I, description precedence).
//! * HTML-AAM 1.0 (implicit roles, per-element name/description
//!   steps — `img` alt handling, `fieldset`/`legend`,
//!   `table`/`caption`, `figure`/`figcaption`).
//! * `browser_protocol.json` (master, version 1.3) Accessibility
//!   domain + the bundled `devtools-protocol` 0.0.1724436 types.
//!
//! Tier 1 deviations (all recorded in the eval §5):
//! * No `StaticText` omission — text runs ARE nodes
//!   (`role: "StaticText"`), matching Chrome; whitespace-only
//!   runs are skipped.
//! * No `::before`/`::after`/`::marker` generated content
//!   (Veyra has none) in name-from-content.
//! * `input`/`textarea` `value` comes from the `value`
//!   attribute / text content — JS-mutated `.value` lives in
//!   the veyra-js `InputState`, unreachable from a pure
//!   DOM+style build without evaluating JS (same class of
//!   limitation as `checked`, which reads the attribute).
//! * `focused` reads the real `document.activeElement` via a
//!   new 5-line `BoaRuntime::active_element_node` accessor
//!   (`veyra-js/src/runtime.rs`) — no new state.
//! * The `hidden` AXProperty is NOT emitted: hiddenness is
//!   carried by `ignored` + `ignoredReasons`
//!   (`notVisible`, `ariaHiddenElement`, `ariaHiddenSubtree`)
//!   instead of duplicating it as a property.
//! * `<html>` is not an AX node (it IS the document); the
//!   `RootWebArea` node's children are the AX children of the
//!   document element. `<body>` is a plain `generic` node.
//! * `fetchRelatives=true` returns the target, its subtree,
//!   its ancestors, and the siblings of the target and of each
//!   ancestor — siblings WITHOUT their subtrees (the protocol
//!   text does not pin it; this matches the incremental-fetch
//!   use and is a one-line change if Chrome shows otherwise).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde_json::{json, Value};
use veyra_css::CssValue;
use veyra_dom::{ElementData, NodeKind, NodeRef};
use veyra_js::JsObjectId;
use veyra_style::{ComputedStyle, PropertyId};

use crate::Engine;

/// One AX property value, serialized to the CDP `AXValue`
/// shape `{"type": ..., "value": ...}`.
#[derive(Debug, Clone, PartialEq)]
pub enum AxValue {
    Str(String),
    Num(f64),
    Bool(bool),
    Int(i64),
    /// CDP `tristate`: the value is the string `"true"`,
    /// `"false"` or `"mixed"` (Chrome's wire encoding).
    Tristate(&'static str),
    Token(String),
    TokenList(Vec<String>),
    Role(String),
}

impl AxValue {
    pub fn to_json(&self) -> Value {
        match self {
            AxValue::Str(s) => json!({"type": "string", "value": s}),
            AxValue::Num(n) => json!({"type": "number", "value": n}),
            AxValue::Bool(b) => json!({"type": "boolean", "value": b}),
            AxValue::Int(i) => json!({"type": "integer", "value": i}),
            AxValue::Tristate(s) => json!({"type": "tristate", "value": s}),
            AxValue::Token(s) => json!({"type": "token", "value": s}),
            AxValue::TokenList(v) => json!({"type": "tokenList", "value": v}),
            AxValue::Role(s) => json!({"type": "role", "value": s}),
        }
    }
}

/// One node of the built tree. The tree is a flat `Vec` in
/// document order; `parent` / `children` are indices into it.
/// `dropped` nodes were pruned as uninteresting after their
/// children were built — they stay in the vec (indices must
/// not shift) but are never serialized and never referenced.
#[derive(Debug, Clone)]
pub struct AxNode {
    pub ax_id: String,
    pub backend_dom_node_id: u64,
    pub role: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub value: Option<AxValue>,
    pub properties: Vec<(&'static str, AxValue)>,
    pub ignored: bool,
    pub ignored_reasons: Vec<&'static str>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub dropped: bool,
}

impl AxNode {
    pub fn to_json(&self, nodes: &[AxNode]) -> Value {
        let mut obj = json!({
            "nodeId": self.ax_id,
            "backendDOMNodeId": self.backend_dom_node_id,
            "name": {"type": "string", "value": self.name},
            "ignored": self.ignored,
        });
        if let Some(role) = &self.role {
            obj["role"] = AxValue::Role(role.clone()).to_json();
        }
        if let Some(d) = &self.description {
            obj["description"] = AxValue::Str(d.clone()).to_json();
        }
        if let Some(v) = &self.value {
            obj["value"] = v.to_json();
        }
        if !self.properties.is_empty() {
            obj["properties"] = json!(self
                .properties
                .iter()
                .map(|(name, v)| json!({"name": name, "value": v.to_json()}))
                .collect::<Vec<_>>());
        }
        if !self.ignored_reasons.is_empty() {
            obj["ignoredReasons"] = json!(self
                .ignored_reasons
                .iter()
                .map(|r| json!({"name": r, "value": {"type": "boolean", "value": true}}))
                .collect::<Vec<_>>());
        }
        if let Some(p) = self.parent {
            if !nodes[p].dropped {
                obj["parentId"] = json!(nodes[p].ax_id);
            }
        }
        let child_ids: Vec<Value> = self
            .children
            .iter()
            .filter(|&&c| !nodes[c].dropped)
            .map(|&c| json!(nodes[c].ax_id))
            .collect();
        if !child_ids.is_empty() {
            obj["childIds"] = json!(child_ids);
        }
        obj
    }
}

/// Serialize the kept nodes of a built tree as the CDP
/// `{"nodes": [...]}` payload (document order).
pub fn nodes_json(nodes: &[AxNode]) -> Value {
    json!({
        "nodes": nodes
            .iter()
            .filter(|n| !n.dropped)
            .map(|n| n.to_json(nodes))
            .collect::<Vec<_>>(),
    })
}

// ----------------------------------------------------------------
// Small DOM helpers (borrow-safe: every helper returns owned
// data, never a borrow held across a recursive call).
// ----------------------------------------------------------------

fn el_tag(node: &NodeRef) -> Option<String> {
    match &node.borrow().kind {
        NodeKind::Element(data) => Some(data.tag.clone()),
        _ => None,
    }
}

fn el_data(node: &NodeRef) -> Option<ElementData> {
    match &node.borrow().kind {
        NodeKind::Element(data) => Some(data.clone()),
        _ => None,
    }
}

fn el_attr(node: &NodeRef, name: &str) -> Option<String> {
    el_data(node)
        .and_then(|d| d.get_attribute(name).map(str::to_string))
}

fn el_has_attr(node: &NodeRef, name: &str) -> bool {
    el_data(node).map(|d| d.has_attribute(name)).unwrap_or(false)
}

fn el_children(node: &NodeRef) -> Vec<NodeRef> {
    node.borrow().children.clone()
}

fn el_parent(node: &NodeRef) -> Option<NodeRef> {
    node.borrow().parent.as_ref().and_then(|w| w.upgrade())
}

fn text_content(node: &NodeRef) -> String {
    match &node.borrow().kind {
        NodeKind::Text(t) => t.clone(),
        _ => el_children(node).iter().map(text_content).collect(),
    }
}

fn node_ptr(node: &NodeRef) -> usize {
    Rc::as_ptr(node) as usize
}

/// Collapse every whitespace run to a single space and trim
/// (AccName 1.2 flat-string rule, §4.1 step 2).
fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ----------------------------------------------------------------
// Role tables (WAI-ARIA 1.2 §5.2.8.5/§5.2.8.6, HTML-AAM 1.0).
// ----------------------------------------------------------------

/// Roles whose accessible name may come from content
/// (WAI-ARIA 1.2 §5.2.8.5, Recommendation 06 June 2023).
/// NOTE: the plan §3.3 list was wrong here — it included
/// `listitem` and `term` (neither is name-from-content) and
/// omitted `checkbox`, `gridcell`, the `menuitem` family,
/// `radio`, `row`, `sectionhead`, `switch`, `tab`, `tooltip`
/// and `treeitem`. This is the Recommendation's list.
const NAME_FROM_CONTENT: &[&str] = &[
    "button",
    "cell",
    "checkbox",
    "columnheader",
    "gridcell",
    "heading",
    "link",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "radio",
    "row",
    "rowheader",
    "sectionhead",
    "switch",
    "tab",
    "tooltip",
    "treeitem",
];

/// Roles that prohibit naming (WAI-ARIA 1.2 §5.2.8.6) —
/// AccName step 1 returns "" for these, whatever attributes
/// the element carries.
const NAME_PROHIBITED: &[&str] = &[
    "caption",
    "code",
    "deletion",
    "emphasis",
    "generic",
    "insertion",
    "paragraph",
    "presentation",
    "strong",
    "subscript",
    "superscript",
    "time",
];

/// Recognized explicit-role tokens (ARIA 1.2 + the 1.3
/// additions Chrome reports: `generic`, `image`, `search`,
/// `blockquote`, `meter`). `none` and `presentation` are in
/// here so an explicit `role="none"` is recognized as a role
/// (the node is then ignored with `presentationalRole`).
const KNOWN_ROLES: &[&str] = &[
    "alert",
    "alertdialog",
    "application",
    "article",
    "banner",
    "blockquote",
    "button",
    "caption",
    "cell",
    "checkbox",
    "code",
    "columnheader",
    "combobox",
    "complementary",
    "contentinfo",
    "definition",
    "deletion",
    "dialog",
    "directory",
    "document",
    "emphasis",
    "feed",
    "figure",
    "form",
    "generic",
    "grid",
    "gridcell",
    "group",
    "heading",
    "image",
    "img",
    "insertion",
    "link",
    "list",
    "listbox",
    "listitem",
    "log",
    "main",
    "marquee",
    "math",
    "menu",
    "menubar",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "meter",
    "navigation",
    "none",
    "note",
    "option",
    "paragraph",
    "presentation",
    "progressbar",
    "radio",
    "radiogroup",
    "region",
    "row",
    "rowgroup",
    "rowheader",
    "scrollbar",
    "search",
    "searchbox",
    "separator",
    "slider",
    "spinbutton",
    "status",
    "strong",
    "subscript",
    "superscript",
    "switch",
    "tab",
    "table",
    "tablist",
    "tabpanel",
    "term",
    "textbox",
    "time",
    "timer",
    "toolbar",
    "tooltip",
    "tree",
    "treegrid",
    "treeitem",
];

/// Roles that count as embedded controls for AccName step 2C
/// (value-as-name inside another element's name) and the step
/// 2D exception (their `aria-label` is ignored when they are
/// consulted as part of another element's name-from-content).
const CONTROL_ROLES: &[&str] = &[
    "textbox", "searchbox", "combobox", "listbox", "slider", "spinbutton", "checkbox", "radio",
];

/// Elements that never reach the tree (plus their subtrees):
/// metadata and scripting, which have no AT representation.
const NON_RENDERED: &[&str] = &[
    "head", "title", "script", "style", "meta", "link", "base", "noscript", "template",
];

/// Which step of the name computation produced the name
/// (the description computation needs to know whether the
/// name already consumed the `title` / `caption` / `value`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameSource {
    None,
    LabelledBy,
    AriaLabel,
    Label,
    Alt,
    Value,
    Title,
    Placeholder,
    Caption,
    Legend,
    Figcaption,
    Content,
}

/// The live-engine side of the builder: computed style,
/// backend DOM ids, and the focused element. The engine
/// implements this for `Engine`; tests use a fake.
pub trait AxContext {
    fn style_for(&mut self, node: &NodeRef) -> Option<ComputedStyle>;
    fn backend_id_for(&mut self, node: &NodeRef) -> u64;
    fn focused(&mut self) -> Option<NodeRef>;
}

impl AxContext for Engine {
    fn style_for(&mut self, node: &NodeRef) -> Option<ComputedStyle> {
        self.computed_style_for(node)
    }

    fn backend_id_for(&mut self, node: &NodeRef) -> u64 {
        self.tab_js().dom_registry.id_for(node)
    }

    fn focused(&mut self) -> Option<NodeRef> {
        self.tab_js()
            .runtime_ref()
            .and_then(|rt| rt.active_element_node())
    }
}

/// Hiddenness inherited down a subtree (visibility is also
/// inherited by computed style, so the flag doubles as the
/// test seam; `aria-hidden` is not inherited by CSS, so the
/// flag is the only carrier).
#[derive(Clone, Copy, Default)]
struct HiddenCtx {
    visibility_hidden: bool,
    aria_hidden: bool,
}

// ----------------------------------------------------------------
// The builder.
// ----------------------------------------------------------------

pub struct AxBuilder<'a> {
    nodes: Vec<AxNode>,
    document_root: NodeRef,
    id_index: HashMap<String, NodeRef>,
    title: String,
    ctx: &'a mut dyn AxContext,
    focused: Option<NodeRef>,
}

/// Build the full accessibility tree for a document root.
/// Returns the flat node vec in document order; index 0 is
/// always the `RootWebArea` node.
pub fn build_ax_tree(document_root: &NodeRef, ctx: &mut dyn AxContext) -> Vec<AxNode> {
    let mut b = AxBuilder {
        nodes: Vec::new(),
        document_root: document_root.clone(),
        id_index: HashMap::new(),
        title: String::new(),
        ctx,
        focused: None,
    };
    b.focused = b.ctx.focused();
    b.index_ids(document_root);
    b.title = b.find_title(document_root);
    let root_backend = b.ctx.backend_id_for(document_root);
    let root_idx = b.add_node(
        "RootWebArea",
        b.title.clone(),
        root_backend,
        None,
        false,
        Vec::new(),
    );
    b.append_children(root_idx, document_root, HiddenCtx::default());
    b.nodes
}

/// Per-call computed-role / accessible-name resolver for the
/// BiDi `accessibility` locator (M164 D1). It reuses the tree
/// builder's `resolve_role` + `accessible_name` — the single
/// source of truth — without building or walking the pruned
/// tree: the tree drops uninteresting nodes (`dropped`) and
/// hides `display:none` ones, but the locator must match ALL
/// elements (a plain `<div>` for `{role: "generic"}`, a
/// `display:none` element — the spec has no visibility
/// filter). The `id_index` is built once per call
/// (`accessible_name` resolves `aria-labelledby` through it);
/// `title` / `focused` are built the same way
/// `build_ax_tree` builds them, because the name computation
/// reads them. This is the ONLY place outside the tree builder
/// that invokes the two computations; the locator arm calls
/// it, nothing else re-implements role/name logic.
pub struct AxRoleName<'a> {
    inner: AxBuilder<'a>,
}

impl<'a> AxRoleName<'a> {
    pub fn new(document_root: &NodeRef, ctx: &'a mut dyn AxContext) -> Self {
        let mut inner = AxBuilder {
            nodes: Vec::new(),
            document_root: document_root.clone(),
            id_index: HashMap::new(),
            title: String::new(),
            ctx,
            focused: None,
        };
        inner.focused = inner.ctx.focused();
        inner.index_ids(document_root);
        inner.title = inner.find_title(document_root);
        AxRoleName { inner }
    }

    /// The computed role and accessible name of an element, in
    /// one call. Non-elements have no role and no name.
    pub fn role_and_name(&mut self, node: &NodeRef) -> (String, String) {
        let Some(tag) = el_tag(node) else {
            return (String::new(), String::new());
        };
        let role = self.inner.resolve_role(node, &tag);
        let (name, _) = self.inner.accessible_name(node, &role);
        (role, name)
    }
}

impl<'a> AxBuilder<'a> {
    fn add_node(
        &mut self,
        role: &str,
        name: String,
        backend_dom_node_id: u64,
        parent: Option<usize>,
        ignored: bool,
        ignored_reasons: Vec<&'static str>,
    ) -> usize {
        // M163 D1: the AX id IS the backend DOM id — stable
        // within a document (the registry never reuses an id
        // while the document lives), so an id handed out by one
        // call still resolves to the same node after any
        // mutation. At most one AX node exists per DOM node.
        let ax_id = backend_dom_node_id.to_string();
        self.nodes.push(AxNode {
            ax_id,
            backend_dom_node_id,
            role: Some(role.to_string()),
            name,
            description: None,
            value: None,
            properties: Vec::new(),
            ignored,
            ignored_reasons,
            parent,
            children: Vec::new(),
            dropped: false,
        });
        self.nodes.len() - 1
    }

    /// Walk the document once: `id` → element (first wins,
    /// per HTML) and the `<title>` text for the root name.
    fn index_ids(&mut self, node: &NodeRef) {
        if let Some(id) = el_attr(node, "id") {
            if !id.is_empty() && !self.id_index.contains_key(&id) {
                self.id_index.insert(id, node.clone());
            }
        }
        for child in el_children(node) {
            self.index_ids(&child);
        }
    }

    fn find_title(&self, node: &NodeRef) -> String {
        if el_tag(node).as_deref() == Some("title") {
            return text_content(node);
        }
        for child in el_children(node) {
            let t = self.find_title(&child);
            if !t.is_empty() {
                return t;
            }
        }
        String::new()
    }

    fn first_child_element(&self, node: &NodeRef, tag: &str) -> Option<NodeRef> {
        el_children(node)
            .into_iter()
            .find(|c| el_tag(c).as_deref() == Some(tag))
    }

    // -- role resolution -------------------------------------

    /// Explicit role first (first recognized token wins;
    /// `image` normalizes to `img`, the string Chrome
    /// reports), else the implicit role from HTML-AAM.
    fn resolve_role(&self, node: &NodeRef, tag: &str) -> String {
        if let Some(role_attr) = el_attr(node, "role") {
            for tok in role_attr.split_whitespace() {
                if KNOWN_ROLES.contains(&tok) {
                    return if tok == "image" {
                        "img".to_string()
                    } else {
                        tok.to_string()
                    };
                }
            }
        }
        self.implicit_role(node, tag)
    }

    /// The HTML-AAM implicit role. Context rules that need
    /// ancestors (`footer`/`header`, `td` gridcell, `th`
    /// scope) walk the parent chain.
    fn implicit_role(&self, node: &NodeRef, tag: &str) -> String {
        match tag {
            "a" | "area" => {
                if el_has_attr(node, "href") {
                    "link".to_string()
                } else {
                    "generic".to_string()
                }
            }
            "article" => "article".to_string(),
            "aside" => "complementary".to_string(),
            "blockquote" => "blockquote".to_string(),
            "button" => "button".to_string(),
            "caption" => "caption".to_string(),
            "datalist" => "listbox".to_string(),
            "dd" => "definition".to_string(),
            "del" => "deletion".to_string(),
            "details" => "group".to_string(),
            "dialog" => "dialog".to_string(),
            "dl" => "list".to_string(),
            "dt" => "term".to_string(),
            "fieldset" => "group".to_string(),
            "figure" => "figure".to_string(),
            "footer" => {
                if self.has_sectioning_ancestor(node) {
                    "generic".to_string()
                } else {
                    "contentinfo".to_string()
                }
            }
            "form" => {
                if self.is_aria_named(node) {
                    "form".to_string()
                } else {
                    "generic".to_string()
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading".to_string(),
            "header" => {
                if self.has_sectioning_ancestor(node) {
                    "generic".to_string()
                } else {
                    "banner".to_string()
                }
            }
            "hr" => "separator".to_string(),
            "img" => "img".to_string(),
            "input" => self.input_role(node),
            "ins" => "insertion".to_string(),
            "li" => "listitem".to_string(),
            "main" => "main".to_string(),
            "menu" => "list".to_string(),
            "meter" => "meter".to_string(),
            "nav" => "navigation".to_string(),
            "ol" | "ul" => "list".to_string(),
            "optgroup" => "group".to_string(),
            "option" => "option".to_string(),
            "output" => "status".to_string(),
            "progress" => "progressbar".to_string(),
            "search" => "search".to_string(),
            "section" => {
                if self.is_aria_named(node) {
                    "region".to_string()
                } else {
                    "generic".to_string()
                }
            }
            "select" => {
                if el_has_attr(node, "multiple")
                    || el_attr(node, "size")
                        .and_then(|s| s.parse::<u32>().ok())
                        .map(|n| n > 1)
                        .unwrap_or(false)
                {
                    "listbox".to_string()
                } else {
                    "combobox".to_string()
                }
            }
            "summary" => "button".to_string(),
            "table" => "table".to_string(),
            "tbody" | "thead" | "tfoot" => "rowgroup".to_string(),
            "td" => {
                if self.has_grid_ancestor(node) {
                    "gridcell".to_string()
                } else {
                    "cell".to_string()
                }
            }
            "textarea" => "textbox".to_string(),
            "th" => self.th_role(node),
            "tr" => "row".to_string(),
            _ => "generic".to_string(),
        }
    }

    fn input_role(&self, node: &NodeRef) -> String {
        match el_attr(node, "type")
            .unwrap_or_else(|| "text".to_string())
            .to_ascii_lowercase()
            .as_str()
        {
            "button" | "submit" | "reset" | "image" => "button".to_string(),
            "checkbox" => "checkbox".to_string(),
            "radio" => "radio".to_string(),
            "range" => "slider".to_string(),
            "number" => "spinbutton".to_string(),
            "search" => "searchbox".to_string(),
            _ => "textbox".to_string(),
        }
    }

    /// Named via `aria-label` / `aria-labelledby` / `title`
    /// (the form/section role check — a name that would come
    /// from content does not count, since neither role takes
    /// name-from-content).
    fn is_aria_named(&self, node: &NodeRef) -> bool {
        el_attr(node, "aria-label")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
            || el_attr(node, "aria-labelledby")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
            || el_attr(node, "title")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
    }

    fn has_sectioning_ancestor(&self, node: &NodeRef) -> bool {
        let mut cur = el_parent(node);
        while let Some(anc) = cur {
            match el_tag(&anc).as_deref() {
                Some("article") | Some("aside") | Some("main") | Some("nav")
                | Some("section") => return true,
                _ => {}
            }
            cur = el_parent(&anc);
        }
        false
    }

    fn has_grid_ancestor(&self, node: &NodeRef) -> bool {
        let mut cur = el_parent(node);
        while let Some(anc) = cur {
            if let Some(role_attr) = el_attr(&anc, "role") {
                if role_attr
                    .split_whitespace()
                    .any(|t| t == "grid" || t == "treegrid")
                {
                    return true;
                }
            }
            cur = el_parent(&anc);
        }
        false
    }

    /// `th`: `scope=row` → `rowheader`, `scope=col` →
    /// `columnheader`; no scope → `columnheader` in the
    /// table's first row, `rowheader` otherwise (HTML-AAM).
    fn th_role(&self, node: &NodeRef) -> String {
        match el_attr(node, "scope").as_deref() {
            Some("row") => return "rowheader".to_string(),
            Some("col") => return "columnheader".to_string(),
            _ => {}
        }
        let mut cur = el_parent(node);
        while let Some(anc) = cur {
            if el_tag(&anc).as_deref() == Some("tr") {
                // Is this `tr` the first row of its table?
                let mut up = el_parent(&anc);
                while let Some(t) = up {
                    if el_tag(&t).as_deref() == Some("table") {
                        let mut first_tr: Option<NodeRef> = None;
                        self.first_tr(&t, &mut first_tr);
                        if let Some(first) = first_tr {
                            if Rc::ptr_eq(&first, &anc) {
                                return "columnheader".to_string();
                            }
                            return "rowheader".to_string();
                        }
                        return "columnheader".to_string();
                    }
                    up = el_parent(&t);
                }
                return "columnheader".to_string();
            }
            cur = el_parent(&anc);
        }
        "columnheader".to_string()
    }

    fn first_tr(&self, node: &NodeRef, out: &mut Option<NodeRef>) {
        if out.is_some() {
            return;
        }
        if el_tag(node).as_deref() == Some("tr") {
            *out = Some(node.clone());
            return;
        }
        for child in el_children(node) {
            self.first_tr(&child, out);
            if out.is_some() {
                return;
            }
        }
    }

    // -- name computation (AccName 1.2 §4.1) -----------------

    /// AccName step 1 (role prohibits naming) + the §4.1
    /// computation, flat-string-normalized. Returns the name
    /// and which step produced it.
    fn accessible_name(&mut self, node: &NodeRef, role: &str) -> (String, NameSource) {
        if NAME_PROHIBITED.contains(&role) {
            return (String::new(), NameSource::None);
        }
        let mut visited = HashSet::new();
        let (name, source) = self.text_alternative(node, false, true, &mut visited);
        (normalize(&name), source)
    }

    /// The AccName §4.1 steps 2A–2I for one node.
    /// `in_labelledby`: the node is being traversed via
    /// `aria-labelledby` / `aria-describedby` / a native label
    /// (step 2A hiddenness does not apply, and 2F applies
    /// regardless of role). `is_root`: the node is the one
    /// whose name is being computed (step 2C does not apply
    /// to the root — a textbox's own name is not its value —
    /// and step 2D's embedded-control exception does not
    /// apply). `visited` breaks `labelledby` cycles.
    fn text_alternative(
        &mut self,
        node: &NodeRef,
        in_labelledby: bool,
        is_root: bool,
        visited: &mut HashSet<usize>,
    ) -> (String, NameSource) {
        match &node.borrow().kind {
            NodeKind::Text(t) => return (t.clone(), NameSource::None),
            NodeKind::Element(_) => {}
            _ => return (String::new(), NameSource::None),
        }
        let tag = match el_tag(node) {
            Some(t) => t,
            None => return (String::new(), NameSource::None),
        };
        // Step 2A (Hidden Not Referenced): a hidden node
        // contributes nothing — unless traversed via
        // labelledby/describedby/native-label, or it is the
        // root of the computation (an aria-hidden node's own
        // name is still computed; the tree marks it ignored).
        if !is_root && !in_labelledby && self.is_hidden_for_name(node) {
            return (String::new(), NameSource::None);
        }
        if !visited.insert(node_ptr(node)) {
            return (String::new(), NameSource::None);
        }
        let role = self.resolve_role(node, &tag);
        // Step 2B: LabelledBy (IDREFs in attribute order,
        // each computed from step 2, space-joined).
        if let Some(by) = el_attr(node, "aria-labelledby") {
            let mut parts = Vec::new();
            for id in by.split_whitespace() {
                if let Some(target) = self.id_index.get(id).cloned() {
                    let (s, _) = self.text_alternative(&target, true, false, visited);
                    let s = normalize(&s);
                    if !s.is_empty() {
                        parts.push(s);
                    }
                }
            }
            if !parts.is_empty() {
                return (parts.join(" "), NameSource::LabelledBy);
            }
        }
        // Step 2C: Embedded Control — only when the control is
        // consulted as part of ANOTHER element's name (a
        // textbox's own name is not its value; Chrome reports
        // an empty name for an unlabeled textbox and exposes
        // the text through the `value` property instead).
        if !is_root && CONTROL_ROLES.contains(&role.as_str()) {
            if let Some(v) = self.control_value(node, &role, &tag) {
                return (v, NameSource::Value);
            }
        }
        // Step 2D: AriaLabel — ignored for embedded controls
        // consulted inside another element's name-from-content.
        let is_embedded_control = !is_root && CONTROL_ROLES.contains(&role.as_str());
        if !is_embedded_control {
            if let Some(label) = el_attr(node, "aria-label") {
                let label = label.trim().to_string();
                if !label.is_empty() {
                    return (label, NameSource::AriaLabel);
                }
            }
        }
        // Step 2E: Host Language Label.
        if let Some((s, src)) = self.host_label(node, &tag, visited) {
            return (s, src);
        }
        // Step 2F: Name From Content (role allows it, or the
        // node is referenced / traversed as a text
        // alternative). Each descendant is consulted once
        // (the `visited` set); empty falls through to 2I.
        if NAME_FROM_CONTENT.contains(&role.as_str()) || in_labelledby {
            let mut acc = String::new();
            for child in el_children(node) {
                let (s, _) = self.text_alternative(&child, in_labelledby, false, visited);
                acc.push_str(&s);
            }
            let acc = normalize(&acc);
            if !acc.is_empty() {
                return (acc, NameSource::Content);
            }
        }
        // Step 2I: Tooltip (`title`, last resort).
        if let Some(t) = el_attr(node, "title") {
            let t = t.trim().to_string();
            if !t.is_empty() {
                return (t, NameSource::Title);
            }
        }
        // Placeholder (HTML-AAM, after `title` — the plan
        // §3.3 order): the last resort for text inputs.
        if matches!(tag.as_str(), "input" | "textarea") {
            if let Some(p) = el_attr(node, "placeholder") {
                let p = p.trim().to_string();
                if !p.is_empty() {
                    return (p, NameSource::Placeholder);
                }
            }
        }
        (String::new(), NameSource::None)
    }

    /// Step 2A hiddenness: `display:none`,
    /// `visibility:hidden|collapse`, or `aria-hidden="true"`.
    fn is_hidden_for_name(&mut self, node: &NodeRef) -> bool {
        if el_attr(node, "aria-hidden").as_deref() == Some("true") {
            return true;
        }
        if let Some(style) = self.ctx.style_for(node) {
            if let Some(CssValue::Keyword(k)) = style.get(PropertyId::Display) {
                if k == "none" {
                    return true;
                }
            }
            if let Some(CssValue::Keyword(k)) = style.get(PropertyId::Visibility) {
                if k == "hidden" || k == "collapse" {
                    return true;
                }
            }
        }
        false
    }

    /// The value a control contributes when embedded in
    /// another element's name (step 2C). `None` for roles
    /// with no text value (checkbox/radio fall through to
    /// their content instead).
    fn control_value(&mut self, node: &NodeRef, role: &str, tag: &str) -> Option<String> {
        match role {
            "textbox" | "searchbox" => {
                if tag == "textarea" {
                    Some(text_content(node))
                } else {
                    Some(el_attr(node, "value").unwrap_or_default())
                }
            }
            "combobox" | "listbox" => Some(self.select_value(node)),
            "slider" | "spinbutton" => Some(
                el_attr(node, "aria-valuetext")
                    .or_else(|| el_attr(node, "aria-valuenow"))
                    .or_else(|| el_attr(node, "value"))
                    .unwrap_or_default(),
            ),
            _ => None,
        }
    }

    /// Step 2E host-language label rules (HTML-AAM).
    /// Returns `Some` when the step applies — even when the
    /// resulting name is empty (`img alt=""` names the image
    /// "" and stops the computation).
    fn host_label(
        &mut self,
        node: &NodeRef,
        tag: &str,
        visited: &mut HashSet<usize>,
    ) -> Option<(String, NameSource)> {
        match tag {
            "img" => {
                // HTML-AAM img steps: 1. aria-* (handled in
                // 2B/2D) → 2. `alt` (even empty) → 3. `title` →
                // 4. `figcaption` fallback → 5. no name.
                if let Some(alt) = el_attr(node, "alt") {
                    return Some((alt, NameSource::Alt));
                }
                if let Some(t) = el_attr(node, "title") {
                    if !t.trim().is_empty() {
                        return Some((t.trim().to_string(), NameSource::Title));
                    }
                }
                if let Some(fig) = self.figure_caption(node) {
                    let (s, _) = self.text_alternative(&fig, true, false, visited);
                    let s = normalize(&s);
                    if !s.is_empty() {
                        return Some((s, NameSource::Figcaption));
                    }
                }
                None
            }
            "input" => {
                let input_type = el_attr(node, "type")
                    .unwrap_or_else(|| "text".to_string())
                    .to_ascii_lowercase();
                match input_type.as_str() {
                    "button" => Some((
                        el_attr(node, "value").unwrap_or_default(),
                        NameSource::Value,
                    )),
                    "submit" => Some((
                        el_attr(node, "value").unwrap_or_else(|| "Submit".to_string()),
                        NameSource::Value,
                    )),
                    "reset" => Some((
                        el_attr(node, "value").unwrap_or_else(|| "Reset".to_string()),
                        NameSource::Value,
                    )),
                    "image" => el_attr(node, "alt").map(|a| (a, NameSource::Alt)),
                    _ => self.label_text(node, visited),
                }
            }
            "fieldset" => {
                if let Some(legend) = self.first_child_element(node, "legend") {
                    let (s, _) = self.text_alternative(&legend, true, false, visited);
                    let s = normalize(&s);
                    if !s.is_empty() {
                        return Some((s, NameSource::Legend));
                    }
                }
                None
            }
            "figure" => {
                if let Some(cap) = self.first_child_element(node, "figcaption") {
                    let (s, _) = self.text_alternative(&cap, true, false, visited);
                    let s = normalize(&s);
                    if !s.is_empty() {
                        return Some((s, NameSource::Figcaption));
                    }
                }
                None
            }
            "table" => {
                if let Some(cap) = self.first_child_element(node, "caption") {
                    let (s, _) = self.text_alternative(&cap, true, false, visited);
                    let s = normalize(&s);
                    if !s.is_empty() {
                        return Some((s, NameSource::Caption));
                    }
                }
                None
            }
            "optgroup" => el_attr(node, "label").map(|l| (l, NameSource::Label)),
            _ => {
                if is_labellable(tag) {
                    self.label_text(node, visited)
                } else {
                    None
                }
            }
        }
    }

    /// `<label for=id>` or a wrapping `<label>` ancestor:
    /// the label's text alternative (native-label traversal,
    /// so hidden content inside the label is included).
    fn label_text(
        &mut self,
        node: &NodeRef,
        visited: &mut HashSet<usize>,
    ) -> Option<(String, NameSource)> {
        if let Some(id) = el_attr(node, "id") {
            if !id.is_empty() {
                // Find a <label for=id> anywhere in the document.
                let label = self.find_label_for(&id)?;
                let (s, _) = self.text_alternative(&label, true, false, visited);
                let s = normalize(&s);
                return Some((s, NameSource::Label));
            }
        }
        // Wrapping label: nearest <label> ancestor.
        let mut cur = el_parent(node);
        while let Some(anc) = cur {
            if el_tag(&anc).as_deref() == Some("label") {
                let (s, _) = self.text_alternative(&anc, true, false, visited);
                return Some((normalize(&s), NameSource::Label));
            }
            cur = el_parent(&anc);
        }
        None
    }

    fn find_label_for(&self, id: &str) -> Option<NodeRef> {
        self.find_label_for_in(&self.document_root, id)
    }

    fn find_label_for_in(&self, node: &NodeRef, id: &str) -> Option<NodeRef> {
        if el_tag(node).as_deref() == Some("label")
            && el_attr(node, "for").as_deref() == Some(id)
        {
            return Some(node.clone());
        }
        for child in el_children(node) {
            if let Some(found) = self.find_label_for_in(&child, id) {
                return Some(found);
            }
        }
        None
    }

    /// The `<figcaption>` of the enclosing `<figure>`, if any
    /// (the `img`-without-`alt` fallback).
    fn figure_caption(&self, node: &NodeRef) -> Option<NodeRef> {
        let mut cur = el_parent(node);
        while let Some(anc) = cur {
            if el_tag(&anc).as_deref() == Some("figure") {
                return self.first_child_element(&anc, "figcaption");
            }
            cur = el_parent(&anc);
        }
        None
    }

    // -- description (AccName §4.2) --------------------------

    /// Description precedence (AccName 1.2 §4.2 + HTML-AAM):
    /// `aria-describedby` → `aria-description` → table
    /// caption / input-button value (only when not already
    /// used as the name) → `title` (only when not used as
    /// the name).
    fn accessible_description(
        &mut self,
        node: &NodeRef,
        tag: &str,
        name_source: NameSource,
    ) -> Option<String> {
        let mut visited = HashSet::new();
        if let Some(by) = el_attr(node, "aria-describedby") {
            let mut parts = Vec::new();
            for id in by.split_whitespace() {
                if let Some(target) = self.id_index.get(id).cloned() {
                    let (s, _) = self.text_alternative(&target, true, false, &mut visited);
                    let s = normalize(&s);
                    if !s.is_empty() {
                        parts.push(s);
                    }
                }
            }
            if !parts.is_empty() {
                return Some(parts.join(" "));
            }
        }
        if let Some(d) = el_attr(node, "aria-description") {
            if !d.trim().is_empty() {
                return Some(d.trim().to_string());
            }
        }
        if tag == "table" && name_source != NameSource::Caption {
            if let Some(cap) = self.first_child_element(node, "caption") {
                let (s, _) = self.text_alternative(&cap, true, false, &mut visited);
                let s = normalize(&s);
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        if tag == "input" && name_source != NameSource::Value {
            let input_type = el_attr(node, "type")
                .unwrap_or_else(|| "text".to_string())
                .to_ascii_lowercase();
            if matches!(input_type.as_str(), "button" | "submit" | "reset") {
                if let Some(v) = el_attr(node, "value") {
                    if !v.is_empty() {
                        return Some(v);
                    }
                }
            }
        }
        if name_source != NameSource::Title {
            if let Some(t) = el_attr(node, "title") {
                if !t.trim().is_empty() {
                    return Some(t.trim().to_string());
                }
            }
        }
        None
    }

    // -- state properties ------------------------------------

    /// `disabled`: the `disabled` attribute on disableable
    /// elements, `aria-disabled="true"`, a disabled
    /// `<optgroup>` parent, or a disabled `<fieldset>`
    /// ancestor (except inside its first `<legend>` child).
    fn is_disabled(&self, node: &NodeRef) -> bool {
        if el_attr(node, "aria-disabled").as_deref() == Some("true") {
            return true;
        }
        let tag = match el_tag(node) {
            Some(t) => t,
            None => return false,
        };
        if matches!(
            tag.as_str(),
            "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
        ) && el_has_attr(node, "disabled")
        {
            return true;
        }
        if tag == "option" {
            if let Some(p) = el_parent(node) {
                if el_tag(&p).as_deref() == Some("optgroup") && el_has_attr(&p, "disabled") {
                    return true;
                }
            }
        }
        let mut cur = el_parent(node);
        while let Some(anc) = cur {
            if el_tag(&anc).as_deref() == Some("fieldset") && el_has_attr(&anc, "disabled") {
                if !self.inside_first_legend(node, &anc) {
                    return true;
                }
            }
            cur = el_parent(&anc);
        }
        false
    }

    /// Is `node` inside the first `<legend>` child of
    /// `fieldset` (the one pocket a disabled fieldset does
    /// not disable)?
    fn inside_first_legend(&self, node: &NodeRef, fieldset: &NodeRef) -> bool {
        let first_legend = el_children(fieldset)
            .into_iter()
            .find(|c| el_tag(c).as_deref() == Some("legend"));
        let Some(legend) = first_legend else {
            return false;
        };
        let mut cur = Some(node.clone());
        while let Some(n) = cur {
            if Rc::ptr_eq(&n, &legend) {
                return true;
            }
            if Rc::ptr_eq(&n, fieldset) {
                return false;
            }
            cur = el_parent(&n);
        }
        false
    }

    /// Natively focusable, or made focusable by `tabindex`
    /// / `contenteditable` — and not disabled. `tabindex`
    /// -1 still counts (programmatic focus, per Chrome).
    fn is_focusable(&self, node: &NodeRef, tag: &str) -> bool {
        if self.is_disabled(node) {
            return false;
        }
        if el_has_attr(node, "tabindex") || el_has_attr(node, "contenteditable") {
            return true;
        }
        match tag {
            "a" | "area" => el_has_attr(node, "href"),
            "button" | "select" | "textarea" | "summary" => true,
            "input" => {
                el_attr(node, "type")
                    .unwrap_or_else(|| "text".to_string())
                    .to_ascii_lowercase()
                    != "hidden"
            }
            "audio" | "video" => el_has_attr(node, "controls"),
            _ => false,
        }
    }

    /// An `<option>` is selected when it carries the
    /// `selected` attribute, or — when no option in its
    /// `<select>` does — when it is the first option (HTML
    /// default selectedness).
    fn option_selected(&self, node: &NodeRef) -> bool {
        if el_has_attr(node, "selected") {
            return true;
        }
        let mut cur = el_parent(node);
        while let Some(anc) = cur {
            if el_tag(&anc).as_deref() == Some("select") {
                let mut options = Vec::new();
                self.collect_options(&anc, &mut options);
                if options.iter().any(|o| el_has_attr(o, "selected")) {
                    return false;
                }
                return options.first().map(|o| Rc::ptr_eq(o, node)).unwrap_or(false);
            }
            cur = el_parent(&anc);
        }
        false
    }

    fn collect_options(&self, node: &NodeRef, out: &mut Vec<NodeRef>) {
        if el_tag(node).as_deref() == Some("option") {
            out.push(node.clone());
        }
        for child in el_children(node) {
            self.collect_options(&child, out);
        }
    }

    /// The text of the selected option (first selected, else
    /// the first option, else "").
    fn select_value(&self, node: &NodeRef) -> String {
        let mut options = Vec::new();
        self.collect_options(node, &mut options);
        let selected = options
            .iter()
            .find(|o| self.option_selected(o))
            .or_else(|| options.first());
        match selected {
            Some(o) => normalize(&text_content(o)),
            None => String::new(),
        }
    }

    /// The `value` AXValue for a node, or `None` when the
    /// role carries none. Text-family values come from the
    /// `value` attribute / text content (Tier 1 — see the
    /// module doc); range values prefer `aria-valuetext`,
    /// then `aria-valuenow`, then the `value` attribute.
    fn ax_value(&self, node: &NodeRef, role: &str, tag: &str) -> Option<AxValue> {
        match role {
            "textbox" | "searchbox" => {
                if tag == "textarea" {
                    Some(AxValue::Str(text_content(node)))
                } else {
                    Some(AxValue::Str(el_attr(node, "value").unwrap_or_default()))
                }
            }
            "combobox" | "listbox" => Some(AxValue::Str(self.select_value(node))),
            "slider" | "spinbutton" => {
                if let Some(t) = el_attr(node, "aria-valuetext") {
                    return Some(AxValue::Str(t));
                }
                if let Some(n) = el_attr(node, "aria-valuenow") {
                    if let Ok(f) = n.parse::<f64>() {
                        return Some(AxValue::Num(f));
                    }
                    return Some(AxValue::Str(n));
                }
                if tag == "input" {
                    // HTML default for <input type=range> with
                    // no value is the midpoint (min 0, max 100).
                    let raw = el_attr(node, "value").unwrap_or_else(|| "50".to_string());
                    if let Ok(f) = raw.parse::<f64>() {
                        return Some(AxValue::Num(f));
                    }
                    return Some(AxValue::Str(raw));
                }
                None
            }
            _ => None,
        }
    }

    fn compute_properties(
        &mut self,
        node: &NodeRef,
        role: &str,
        tag: &str,
    ) -> (Vec<(&'static str, AxValue)>, Option<AxValue>) {
        let mut props: Vec<(&'static str, AxValue)> = Vec::new();
        if self.is_disabled(node) {
            props.push(("disabled", AxValue::Bool(true)));
        }
        if matches!(
            role,
            "checkbox" | "radio" | "menuitemcheckbox" | "menuitemradio" | "switch"
        ) {
            let v = match el_attr(node, "aria-checked").as_deref() {
                Some("true") => "true",
                Some("false") => "false",
                Some("mixed") => "mixed",
                _ => {
                    if el_has_attr(node, "checked") {
                        "true"
                    } else {
                        "false"
                    }
                }
            };
            props.push(("checked", AxValue::Tristate(v)));
        }
        if role == "option" {
            props.push(("selected", AxValue::Bool(self.option_selected(node))));
        }
        if let Some(e) = el_attr(node, "aria-expanded") {
            props.push(("expanded", AxValue::Bool(e == "true")));
        }
        // `pressed` is not in the plan's Tier 1 list — added
        // (3 lines): the toggle-button analogue of `checked`,
        // same `aria-*` shape; recorded in the eval §5.
        if let Some(p) = el_attr(node, "aria-pressed") {
            let v = match p.as_str() {
                "true" => "true",
                "mixed" => "mixed",
                _ => "false",
            };
            props.push(("pressed", AxValue::Tristate(v)));
        }
        if role == "heading" {
            let level = el_attr(node, "aria-level")
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|&n| (1..=6).contains(&n))
                .or_else(|| match tag {
                    "h1" => Some(1),
                    "h2" => Some(2),
                    "h3" => Some(3),
                    "h4" => Some(4),
                    "h5" => Some(5),
                    "h6" => Some(6),
                    _ => None,
                });
            if let Some(l) = level {
                props.push(("level", AxValue::Int(l)));
            }
        }
        if el_has_attr(node, "required")
            || el_attr(node, "aria-required").as_deref() == Some("true")
        {
            props.push(("required", AxValue::Bool(true)));
        }
        if el_has_attr(node, "readonly")
            || el_attr(node, "aria-readonly").as_deref() == Some("true")
        {
            props.push(("readonly", AxValue::Bool(true)));
        }
        if let Some(inv) = el_attr(node, "aria-invalid") {
            if inv != "false" {
                props.push(("invalid", AxValue::Bool(true)));
            }
        }
        if tag == "textarea" || el_attr(node, "aria-multiline").as_deref() == Some("true") {
            props.push(("multiline", AxValue::Bool(true)));
        }
        if self.is_focusable(node, tag) {
            props.push(("focusable", AxValue::Bool(true)));
        }
        if let Some(f) = &self.focused {
            if Rc::ptr_eq(f, node) {
                props.push(("focused", AxValue::Bool(true)));
            }
        }
        if let Some(l) = el_attr(node, "aria-live") {
            props.push(("live", AxValue::Token(l)));
        }
        if el_attr(node, "aria-atomic").as_deref() == Some("true") {
            props.push(("atomic", AxValue::Bool(true)));
        }
        if let Some(r) = el_attr(node, "aria-relevant") {
            props.push((
                "relevant",
                AxValue::TokenList(r.split_whitespace().map(str::to_string).collect()),
            ));
        }
        let value = self.ax_value(node, role, tag);
        (props, value)
    }

    // -- tree build ------------------------------------------

    fn append_children(&mut self, parent_idx: usize, dom_node: &NodeRef, hidden: HiddenCtx) {
        for child in el_children(dom_node) {
            let (is_text, text, is_element) = match &child.borrow().kind {
                NodeKind::Text(t) => (true, Some(t.clone()), false),
                NodeKind::Element(_) => (false, None, true),
                _ => (false, None, false),
            };
            if is_text {
                let t = text.unwrap();
                if t.trim().is_empty() {
                    continue;
                }
                let mut reasons = Vec::new();
                if hidden.visibility_hidden {
                    reasons.push("notVisible");
                }
                if hidden.aria_hidden {
                    reasons.push("ariaHiddenSubtree");
                }
                let ignored = !reasons.is_empty();
                let backend = self.ctx.backend_id_for(&child);
                let idx = self.add_node("StaticText", t, backend, Some(parent_idx), ignored, reasons);
                self.nodes[parent_idx].children.push(idx);
            } else if is_element {
                if let Some(idx) = self.build_element(parent_idx, &child, hidden) {
                    self.nodes[parent_idx].children.push(idx);
                }
            }
        }
    }

    /// Build one element's AX node (or `None` when the
    /// element is omitted / its children are promoted).
    /// Pruning order (§3.4): non-rendered → `display:none`
    /// → `hidden` / `type=hidden` → visibility / aria-hidden
    /// (ignored, children inherit) → presentation (ignored,
    /// children promoted) → empty-`alt` img (ignored) →
    /// uninteresting generic (dropped when childless).
    fn build_element(
        &mut self,
        parent_idx: usize,
        el: &NodeRef,
        hidden: HiddenCtx,
    ) -> Option<usize> {
        let tag = el_tag(el)?;
        if NON_RENDERED.contains(&tag.as_str()) {
            return None;
        }
        // `<html>` is not an AX node (it IS the document):
        // its children attach to the `RootWebArea` directly.
        if tag == "html" {
            self.append_children(parent_idx, el, hidden);
            return None;
        }
        if el_has_attr(el, "hidden") {
            return None;
        }
        if tag == "input" {
            let input_type = el_attr(el, "type")
                .unwrap_or_else(|| "text".to_string())
                .to_ascii_lowercase();
            if input_type == "hidden" {
                return None;
            }
        }
        let style = self.ctx.style_for(el);
        if let Some(CssValue::Keyword(k)) = style.as_ref().and_then(|s| s.get(PropertyId::Display))
        {
            if k == "none" {
                return None;
            }
        }
        let vis_hidden_self = matches!(
            style.as_ref().and_then(|s| s.get(PropertyId::Visibility)),
            Some(CssValue::Keyword(k)) if k == "hidden" || k == "collapse"
        );
        let vis_hidden = hidden.visibility_hidden || vis_hidden_self;
        let aria_hidden_self = el_attr(el, "aria-hidden").as_deref() == Some("true");
        let aria_hidden = hidden.aria_hidden || aria_hidden_self;
        let child_hidden = HiddenCtx {
            visibility_hidden: vis_hidden,
            aria_hidden,
        };

        let role = self.resolve_role(el, &tag);
        if role == "presentation" || role == "none" {
            self.append_children(parent_idx, el, child_hidden);
            return None;
        }

        let mut ignored = false;
        let mut reasons: Vec<&'static str> = Vec::new();
        if vis_hidden {
            ignored = true;
            reasons.push("notVisible");
        }
        if aria_hidden_self {
            ignored = true;
            reasons.push("ariaHiddenElement");
        } else if hidden.aria_hidden {
            ignored = true;
            reasons.push("ariaHiddenSubtree");
        }

        // `img alt=""` with no other naming mechanism is
        // presentational (HTML-AAM) — ignored `emptyAlt`
        // (unless `aria-label`/`aria-labelledby` names it,
        // in which case it is a real `img`).
        if tag == "img" && el_attr(el, "alt").as_deref() == Some("") && !self.is_aria_named(el) {
            ignored = true;
            reasons.push("emptyAlt");
            let backend = self.ctx.backend_id_for(el);
            return Some(self.add_node("img", String::new(), backend, Some(parent_idx), ignored, reasons));
        }

        let (name, name_source) = self.accessible_name(el, &role);
        let description = self.accessible_description(el, &tag, name_source);
        let (properties, value) = self.compute_properties(el, &role, &tag);
        let focusable = properties
            .iter()
            .any(|(n, v)| *n == "focusable" && matches!(v, AxValue::Bool(true)));

        let backend = self.ctx.backend_id_for(el);
        let idx = self.add_node(&role, name.clone(), backend, Some(parent_idx), ignored, reasons);
        self.nodes[idx].description = description;
        self.nodes[idx].value = value;
        self.nodes[idx].properties = properties;
        self.append_children(idx, el, child_hidden);

        // Uninteresting: a nameless `generic` with no AX
        // children at all (and not focusable) carries no
        // information — drop it. Its children (if any) would
        // have kept it alive as a structural wrapper.
        if role == "generic"
            && name.is_empty()
            && self.nodes[idx].children.is_empty()
            && !focusable
        {
            self.nodes[idx].dropped = true;
            return None;
        }
        Some(idx)
    }
}

/// Labellable elements (HTML): the ones a `<label>` can
/// name (step 2E host-language label).
fn is_labellable(tag: &str) -> bool {
    matches!(
        tag,
        "button" | "input" | "meter" | "output" | "progress" | "select" | "textarea"
    )
}

// ----------------------------------------------------------------
// Engine entry points (CDP `Accessibility` domain, Tier 1).
// ----------------------------------------------------------------

impl Engine {
    /// Build the tree for the active document (one stateless
    /// rebuild per call — see the module doc).
    fn ax_build(&mut self) -> Result<Vec<AxNode>, String> {
        let (_, root) = self
            .dom_document()
            .ok_or_else(|| "no document loaded".to_string())?;
        Ok(build_ax_tree(&root, self))
    }

    fn ax_backend_id(&mut self, node: &NodeRef) -> u64 {
        self.tab_js().dom_registry.id_for(node)
    }

    /// The AX node for a DOM node in a built tree (backend
    /// DOM id match; at most one node per DOM node).
    fn ax_find(nodes: &[AxNode], backend_id: u64) -> Option<usize> {
        nodes
            .iter()
            .position(|n| !n.dropped && n.backend_dom_node_id == backend_id)
    }

    /// M163 D3: how many DOM mutations landed since the last
    /// AX drain for `tab_id` — and advance the AX cursor past
    /// them (the drain lives in `SharedDocState`, over the M23
    /// mutation log, with its own cursor — it never consumes
    /// the MutationObserver cursor). `None` when the tab has
    /// no JS runtime yet (no document, or the `js` feature is
    /// off — then there is no mutation log at all, and no
    /// `nodesUpdated` can ever fire). The count is the trigger
    /// for the server's post-command `nodesUpdated` diff; the
    /// diff itself — not this count — decides what is emitted.
    pub fn ax_mutation_count(&mut self, tab_id: u64) -> Option<usize> {
        #[cfg(feature = "js")]
        {
            let tab = self.tab_js_ref(tab_id)?;
            let runtime = tab.runtime.as_ref()?;
            let shared = runtime.borrow().shared_doc();
            let count = shared.borrow().ax_drain_mutation_count();
            Some(count)
        }
        #[cfg(not(feature = "js"))]
        {
            let _ = tab_id;
            None
        }
    }

    /// `Accessibility.getFullAXTree`: the whole tree, or the
    /// root plus `depth` levels (`depth` absent / -1 =
    /// unlimited; other negatives are an error).
    pub fn ax_get_full_tree(&mut self, depth: Option<i32>) -> Result<Value, String> {
        let mut nodes = self.ax_build()?;
        match depth {
            None | Some(-1) => {}
            Some(d) if d >= 0 => mark_beyond_depth(&mut nodes, d as usize),
            Some(d) => return Err(format!("depth must be -1 or >= 0, got {d}")),
        }
        Ok(nodes_json(&nodes))
    }

    /// `Accessibility.getPartialAXTree`: the subtree of one
    /// DOM node (all three ids absent = the document root).
    /// `fetchRelatives` adds the ancestors and the siblings
    /// of the node and of each ancestor (siblings without
    /// their subtrees).
    pub fn ax_get_partial_tree(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        fetch_relatives: bool,
    ) -> Result<Value, String> {
        let node = if node_id.is_none() && backend_node_id.is_none() && object_id.is_none() {
            None
        } else {
            Some(self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?)
        };
        let mut nodes = self.ax_build()?;
        let target_backend = match &node {
            Some(n) => self.ax_backend_id(n),
            None => nodes[0].backend_dom_node_id,
        };
        let idx = Self::ax_find(&nodes, target_backend)
            .ok_or_else(|| "no accessibility node for the given DOM node".to_string())?;
        let mut included = HashSet::new();
        collect_subtree(&nodes, idx, &mut included);
        if fetch_relatives {
            let mut cur = Some(idx);
            while let Some(i) = cur {
                included.insert(i);
                if let Some(p) = nodes[i].parent {
                    for &s in &nodes[p].children {
                        included.insert(s);
                    }
                    cur = Some(p);
                } else {
                    cur = None;
                }
            }
        }
        for (i, n) in nodes.iter_mut().enumerate() {
            if !included.contains(&i) {
                n.dropped = true;
            }
        }
        Ok(nodes_json(&nodes))
    }

    /// `Accessibility.getRootAXNode`: the single root node.
    pub fn ax_get_root_node(&mut self) -> Result<Value, String> {
        let nodes = self.ax_build()?;
        Ok(json!({ "node": nodes[0].to_json(&nodes) }))
    }

    /// `Accessibility.getAXNodeAndAncestors`: the node plus
    /// its ancestors, target first (Chrome's append order).
    pub fn ax_get_node_and_ancestors(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Result<Value, String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        let nodes = self.ax_build()?;
        let backend = self.ax_backend_id(&node);
        let idx = Self::ax_find(&nodes, backend)
            .ok_or_else(|| "no accessibility node for the given DOM node".to_string())?;
        let mut chain = vec![idx];
        let mut cur = nodes[idx].parent;
        while let Some(p) = cur {
            chain.push(p);
            cur = nodes[p].parent;
        }
        Ok(json!({
            "nodes": chain.iter().map(|&i| nodes[i].to_json(&nodes)).collect::<Vec<_>>(),
        }))
    }

    /// `Accessibility.getChildAXNodes`: the direct children
    /// of one AX node, by its (deterministic) `AXNodeId`.
    pub fn ax_get_child_nodes(&mut self, ax_id: &str) -> Result<Value, String> {
        let nodes = self.ax_build()?;
        let idx = nodes
            .iter()
            .position(|n| !n.dropped && n.ax_id == ax_id)
            .ok_or_else(|| format!("no accessibility node with id {ax_id}"))?;
        Ok(json!({
            "nodes": nodes[idx]
                .children
                .iter()
                .filter(|&&c| !nodes[c].dropped)
                .map(|&c| nodes[c].to_json(&nodes))
                .collect::<Vec<_>>(),
        }))
    }

    /// `Accessibility.queryAXTree`: every node in one DOM
    /// node's subtree (including ignored ones) whose role
    /// and/or computed name match exactly (case-sensitive).
    /// With neither filter, the whole subtree is returned.
    pub fn ax_query_tree(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        accessible_name: Option<String>,
        role: Option<String>,
    ) -> Result<Value, String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        let nodes = self.ax_build()?;
        let backend = self.ax_backend_id(&node);
        let idx = Self::ax_find(&nodes, backend)
            .ok_or_else(|| "no accessibility node for the given DOM node".to_string())?;
        let mut in_subtree = HashSet::new();
        collect_subtree(&nodes, idx, &mut in_subtree);
        let hits: Vec<Value> = nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                !n.dropped
                    && in_subtree.contains(i)
                    && role.as_ref().map(|r| n.role.as_deref() == Some(r.as_str())).unwrap_or(true)
                    && accessible_name
                        .as_ref()
                        .map(|a| &n.name == a)
                        .unwrap_or(true)
            })
            .map(|(_, n)| n.to_json(&nodes))
            .collect();
        Ok(json!({ "nodes": hits }))
    }
}

/// Mark every node deeper than `max_depth` (root = 0) as
/// dropped, so the serializer omits it and its subtree.
fn mark_beyond_depth(nodes: &mut [AxNode], max_depth: usize) {
    for i in 0..nodes.len() {
        let mut depth = 0;
        let mut cur = nodes[i].parent;
        while let Some(p) = cur {
            depth += 1;
            cur = nodes[p].parent;
        }
        if depth > max_depth {
            nodes[i].dropped = true;
        }
    }
}

/// A node plus all its descendants (skipping dropped ones).
fn collect_subtree(nodes: &[AxNode], idx: usize, out: &mut HashSet<usize>) {
    if nodes[idx].dropped || !out.insert(idx) {
        return;
    }
    for &c in &nodes[idx].children {
        collect_subtree(nodes, c, out);
    }
}

// ----------------------------------------------------------------
// Tests (hermetic: hand-built DOM trees, a fake AxContext with
// no styles unless a test installs one).
// ----------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use veyra_dom::{Node, NodeKind, NodeRef};
    use veyra_style::FxHashMap;

    struct TestCtx {
        next_id: u64,
        ids: HashMap<usize, u64>,
        styles: HashMap<usize, ComputedStyle>,
        focused: Option<NodeRef>,
    }

    impl TestCtx {
        fn new() -> Self {
            TestCtx {
                next_id: 0,
                ids: HashMap::new(),
                styles: HashMap::new(),
                focused: None,
            }
        }

        fn with_style(mut self, node: &NodeRef, display: &str, visibility: &str) -> Self {
            let mut values: FxHashMap<PropertyId, Rc<CssValue>> = FxHashMap::default();
            values.insert(
                PropertyId::Display,
                Rc::new(CssValue::Keyword(display.to_string())),
            );
            values.insert(
                PropertyId::Visibility,
                Rc::new(CssValue::Keyword(visibility.to_string())),
            );
            self.styles.insert(
                node_ptr(node),
                ComputedStyle {
                    values,
                    custom_properties: Rc::new(HashMap::new()),
                },
            );
            self
        }
    }

    impl AxContext for TestCtx {
        fn style_for(&mut self, node: &NodeRef) -> Option<ComputedStyle> {
            self.styles.get(&node_ptr(node)).cloned()
        }

        fn backend_id_for(&mut self, node: &NodeRef) -> u64 {
            let ptr = node_ptr(node);
            let next = &mut self.next_id;
            *self.ids.entry(ptr).or_insert_with(|| {
                *next += 1;
                *next
            })
        }

        fn focused(&mut self) -> Option<NodeRef> {
            self.focused.clone()
        }
    }

    fn el(tag: &str) -> NodeRef {
        Node::element(tag)
    }

    fn txt(s: &str) -> NodeRef {
        Node::new(NodeKind::Text(s.to_string()))
    }

    fn set(node: &NodeRef, name: &str, value: &str) {
        if let NodeKind::Element(data) = &mut node.borrow_mut().kind {
            data.set_attribute(name, value);
        }
    }

    fn add(parent: &NodeRef, child: &NodeRef) {
        child.borrow_mut().parent = Some(Rc::downgrade(parent));
        parent.borrow_mut().children.push(child.clone());
    }

    /// `<html><head><title>T</title></head><body>…` with the
    /// given body children. Returns (document root, body).
    fn doc(title: &str, body_children: &[NodeRef]) -> (NodeRef, NodeRef) {
        let doc = Node::document();
        let html = el("html");
        let head = el("head");
        let title_el = el("title");
        add(&title_el, &txt(title));
        add(&head, &title_el);
        let body = el("body");
        for c in body_children {
            add(&body, c);
        }
        add(&html, &head);
        add(&html, &body);
        add(&doc, &html);
        (doc, body)
    }

    fn build(doc_root: &NodeRef, ctx: &mut TestCtx) -> Vec<AxNode> {
        build_ax_tree(doc_root, ctx)
    }

    /// Find the first kept node with this role (and,
    /// optionally, this name) in a built tree.
    fn find<'a>(nodes: &'a [AxNode], role: &str, name: Option<&str>) -> Option<&'a AxNode> {
        nodes.iter().find(|n| {
            !n.dropped
                && n.role.as_deref() == Some(role)
                && name.map(|nm| n.name == nm).unwrap_or(true)
        })
    }

    fn prop<'a>(node: &'a AxNode, name: &str) -> Option<&'a AxValue> {
        node.properties
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v)
    }

    #[test]
    fn root_and_heading() {
        let h1 = el("h1");
        add(&h1, &txt("Welcome"));
        let (doc_root, _) = doc("AX Fixture", &[h1]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let root = &nodes[0];
        assert_eq!(root.role.as_deref(), Some("RootWebArea"));
        assert_eq!(root.name, "AX Fixture");
        let heading = find(&nodes, "heading", Some("Welcome")).expect("heading");
        assert_eq!(prop(heading, "level"), Some(&AxValue::Int(1)));
        // The heading's text is also a StaticText child, and
        // the heading itself hangs under the body generic.
        let text = find(&nodes, "StaticText", Some("Welcome")).expect("static text");
        assert_eq!(
            nodes[heading.parent.unwrap()].role.as_deref(),
            Some("generic")
        );
        assert!(nodes[text.parent.unwrap()].ax_id == heading.ax_id);
    }

    #[test]
    fn button_aria_label_wins_over_content() {
        let b = el("button");
        set(&b, "aria-label", "Save it");
        add(&b, &txt("Save"));
        let (doc_root, _) = doc("T", &[b]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let btn = find(&nodes, "button", Some("Save it")).expect("button");
        assert_eq!(btn.name, "Save it");
    }

    #[test]
    fn textbox_labelled_by_for_label() {
        let label = el("label");
        set(&label, "for", "name");
        add(&label, &txt("Name"));
        let input = el("input");
        set(&input, "id", "name");
        set(&input, "type", "text");
        let (doc_root, _) = doc("T", &[label, input]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let tb = find(&nodes, "textbox", Some("Name")).expect("textbox");
        // Value is always present for textboxes (empty here).
        assert!(matches!(tb.value, Some(AxValue::Str(ref s)) if s.is_empty()));
    }

    #[test]
    fn textbox_aria_label_and_wrapping_label() {
        let input = el("input");
        set(&input, "aria-label", "Email");
        set(&input, "type", "text");
        set(&input, "value", "a@b.c");
        let label = el("label");
        add(&label, &input);
        add(&label, &txt("Remember"));
        let (doc_root, _) = doc("T", &[label]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let tb = find(&nodes, "textbox", Some("Email")).expect("textbox");
        assert!(matches!(tb.value, Some(AxValue::Str(ref s)) if s == "a@b.c"));
    }

    #[test]
    fn checkbox_wrapping_label_checked() {
        let input = el("input");
        set(&input, "type", "checkbox");
        set(&input, "checked", "");
        let label = el("label");
        add(&label, &input);
        add(&label, &txt("Remember me"));
        let (doc_root, _) = doc("T", &[label]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let cb = find(&nodes, "checkbox", Some("Remember me")).expect("checkbox");
        assert_eq!(prop(cb, "checked"), Some(&AxValue::Tristate("true")));
    }

    #[test]
    fn link_and_navigation() {
        let a = el("a");
        set(&a, "href", "/x");
        add(&a, &txt("Go"));
        let nav = el("nav");
        add(&nav, &a);
        let (doc_root, _) = doc("T", &[nav]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "navigation", None).expect("navigation");
        find(&nodes, "link", Some("Go")).expect("link");
    }

    #[test]
    fn disabled_button_and_aria_disabled() {
        let b = el("button");
        set(&b, "disabled", "");
        add(&b, &txt("Off"));
        let d = el("div");
        set(&d, "role", "button");
        set(&d, "aria-disabled", "true");
        add(&d, &txt("Nope"));
        let (doc_root, _) = doc("T", &[b, d]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        for name in ["Off", "Nope"] {
            let btn = find(&nodes, "button", Some(name)).expect("button");
            assert_eq!(prop(btn, "disabled"), Some(&AxValue::Bool(true)));
        }
    }

    #[test]
    fn img_alt_rules() {
        let named = el("img");
        set(&named, "alt", "Logo");
        let empty = el("img");
        set(&empty, "alt", "");
        let titled = el("img");
        set(&titled, "title", "Pic");
        let (doc_root, _) = doc("T", &[named, empty, titled]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "img", Some("Logo")).expect("named img");
        find(&nodes, "img", Some("Pic")).expect("titled img");
        // The empty-alt img is ignored with emptyAlt.
        let empty_ax = nodes
            .iter()
            .find(|n| !n.dropped && n.ignored && n.ignored_reasons.contains(&"emptyAlt"))
            .expect("empty-alt ignored node");
        assert_eq!(empty_ax.role.as_deref(), Some("img"));
    }

    #[test]
    fn display_none_subtree_omitted() {
        let b = el("button");
        add(&b, &txt("Hidden"));
        let div = el("div");
        add(&div, &b);
        let (doc_root, _) = doc("T", &[div.clone()]);
        let mut ctx = TestCtx::new().with_style(&div, "none", "visible");
        let nodes = build(&doc_root, &mut ctx);
        assert!(find(&nodes, "button", Some("Hidden")).is_none());
    }

    #[test]
    fn aria_hidden_subtree_ignored() {
        let b = el("button");
        add(&b, &txt("Shh"));
        let div = el("div");
        set(&div, "aria-hidden", "true");
        add(&div, &b);
        let (doc_root, _) = doc("T", &[div]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let div_ax = nodes
            .iter()
            .find(|n| !n.dropped && n.ignored_reasons.contains(&"ariaHiddenElement"))
            .expect("aria-hidden div");
        assert!(div_ax.ignored);
        let btn = find(&nodes, "button", Some("Shh")).expect("hidden button still in tree");
        assert!(btn.ignored);
        assert!(btn.ignored_reasons.contains(&"ariaHiddenSubtree"));
    }

    #[test]
    fn presentation_promotes_children() {
        let b = el("button");
        add(&b, &txt("Inner"));
        let div = el("div");
        set(&div, "role", "presentation");
        add(&div, &b);
        let (doc_root, _) = doc("T", &[div]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let btn = find(&nodes, "button", Some("Inner")).expect("promoted button");
        // Its parent is the body generic, not the presentation div.
        let parent = &nodes[btn.parent.unwrap()];
        assert_eq!(parent.role.as_deref(), Some("generic"));
    }

    #[test]
    fn combobox_value_and_option_selected() {
        let opt1 = el("option");
        add(&opt1, &txt("A"));
        let opt2 = el("option");
        set(&opt2, "selected", "");
        add(&opt2, &txt("B"));
        let select = el("select");
        add(&select, &opt1);
        add(&select, &opt2);
        let (doc_root, _) = doc("T", &[select]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let combo = find(&nodes, "combobox", None).expect("combobox");
        assert!(matches!(combo.value, Some(AxValue::Str(ref s)) if s == "B"));
        let o1 = find(&nodes, "option", Some("A")).expect("option A");
        let o2 = find(&nodes, "option", Some("B")).expect("option B");
        assert_eq!(prop(o1, "selected"), Some(&AxValue::Bool(false)));
        assert_eq!(prop(o2, "selected"), Some(&AxValue::Bool(true)));
        // With no `selected` attribute, the first option wins.
        let opt3 = el("option");
        add(&opt3, &txt("X"));
        let opt4 = el("option");
        add(&opt4, &txt("Y"));
        let select2 = el("select");
        add(&select2, &opt3);
        add(&select2, &opt4);
        let (doc_root2, _) = doc("T", &[select2]);
        let nodes2 = build(&doc_root2, &mut TestCtx::new());
        let x = find(&nodes2, "option", Some("X")).expect("option X");
        assert_eq!(prop(x, "selected"), Some(&AxValue::Bool(true)));
    }

    #[test]
    fn slider_valuenow_and_range_default() {
        let s = el("input");
        set(&s, "type", "range");
        set(&s, "aria-valuenow", "42");
        let r = el("input");
        set(&r, "type", "range");
        let (doc_root, _) = doc("T", &[s, r]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let sliders: Vec<&AxNode> = nodes
            .iter()
            .filter(|n| !n.dropped && n.role.as_deref() == Some("slider"))
            .collect();
        assert_eq!(sliders.len(), 2);
        assert!(matches!(sliders[0].value, Some(AxValue::Num(v)) if v == 42.0));
        // No value attribute → HTML midpoint default 50.
        assert!(matches!(sliders[1].value, Some(AxValue::Num(v)) if v == 50.0));
    }

    #[test]
    fn expanded_and_pressed_and_level() {
        let m = el("div");
        set(&m, "role", "button");
        set(&m, "aria-expanded", "true");
        set(&m, "aria-pressed", "mixed");
        add(&m, &txt("Menu"));
        let h2 = el("h2");
        add(&h2, &txt("Sub"));
        let (doc_root, _) = doc("T", &[m, h2]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let btn = find(&nodes, "button", Some("Menu")).expect("menu button");
        assert_eq!(prop(btn, "expanded"), Some(&AxValue::Bool(true)));
        assert_eq!(prop(btn, "pressed"), Some(&AxValue::Tristate("mixed")));
        let h = find(&nodes, "heading", Some("Sub")).expect("h2");
        assert_eq!(prop(h, "level"), Some(&AxValue::Int(2)));
    }

    #[test]
    fn static_text_and_generic_prune() {
        let p = el("p");
        add(&p, &txt("Hello"));
        let empty = el("div");
        let (doc_root, _) = doc("T", &[p, empty]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let text = find(&nodes, "StaticText", Some("Hello")).expect("static text");
        let parent = &nodes[text.parent.unwrap()];
        assert_eq!(parent.role.as_deref(), Some("generic"));
        // The empty div is uninteresting: dropped.
        assert_eq!(nodes.iter().filter(|n| !n.dropped).count(), 4); // root, body, p, text
    }

    #[test]
    fn list_and_listitem_not_name_from_content() {
        let li = el("li");
        add(&li, &txt("One"));
        let ul = el("ul");
        add(&ul, &li);
        let (doc_root, _) = doc("T", &[ul]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "list", None).expect("list");
        // listitem is NOT name-from-content (WAI-ARIA 1.2
        // §5.2.8.5): its name is empty; the text is a
        // StaticText child instead.
        let item = find(&nodes, "listitem", None).expect("listitem");
        assert!(item.name.is_empty());
        find(&nodes, "StaticText", Some("One")).expect("item text");
    }

    #[test]
    fn table_caption_names_table() {
        let cap = el("caption");
        add(&cap, &txt("Data"));
        let table = el("table");
        add(&table, &cap);
        let (doc_root, _) = doc("T", &[table]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let t = find(&nodes, "table", Some("Data")).expect("table");
        // Caption used as the name → not also the description.
        assert!(t.description.is_none());
    }

    #[test]
    fn textarea_required_placeholder_multiline() {
        let ta = el("textarea");
        set(&ta, "required", "");
        set(&ta, "placeholder", "Notes");
        let (doc_root, _) = doc("T", &[ta]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let tb = find(&nodes, "textbox", Some("Notes")).expect("textarea");
        assert_eq!(prop(tb, "required"), Some(&AxValue::Bool(true)));
        assert_eq!(prop(tb, "multiline"), Some(&AxValue::Bool(true)));
    }

    #[test]
    fn focusable_tabindex_survives_prune_and_focused() {
        let div = el("div");
        set(&div, "tabindex", "0");
        let b = el("button");
        add(&b, &txt("Go"));
        let (doc_root, _) = doc("T", &[div, b.clone()]);
        let mut ctx = TestCtx::new();
        ctx.focused = Some(b.clone());
        let nodes = build(&doc_root, &mut ctx);
        let d = nodes
            .iter()
            .find(|n| {
                !n.dropped
                    && n.role.as_deref() == Some("generic")
                    && prop(n, "focusable") == Some(&AxValue::Bool(true))
            })
            .expect("focusable generic kept");
        assert!(!d.ignored);
        let btn = find(&nodes, "button", Some("Go")).expect("button");
        assert_eq!(prop(btn, "focused"), Some(&AxValue::Bool(true)));
    }

    #[test]
    fn generic_with_aria_label_has_no_name() {
        let div = el("div");
        set(&div, "aria-label", "X");
        let (doc_root, _) = doc("T", &[div]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        // `generic` prohibits naming (WAI-ARIA 1.2 §5.2.8.6)
        // and the empty div is uninteresting → dropped; the
        // body then has no children and is dropped too, so
        // only the `RootWebArea` survives (as in Chrome for
        // an empty page).
        assert_eq!(nodes.iter().filter(|n| !n.dropped).count(), 1); // root only
    }

    #[test]
    fn labelledby_and_cycle() {
        let span = el("span");
        set(&span, "id", "lbl");
        add(&span, &txt("Named"));
        let btn = el("button");
        set(&btn, "aria-labelledby", "lbl");
        add(&btn, &txt("Ignored"));
        let (doc_root, _) = doc("T", &[span, btn]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "button", Some("Named")).expect("labelledby button");
        // Cycle: a labels b, b labels a — terminates, empty name.
        let a = el("button");
        set(&a, "id", "a");
        set(&a, "aria-labelledby", "b");
        let b2 = el("button");
        set(&b2, "id", "b");
        set(&b2, "aria-labelledby", "a");
        let (doc_root2, _) = doc("T", &[a, b2]);
        let nodes2 = build(&doc_root2, &mut TestCtx::new());
        let btns: Vec<&AxNode> = nodes2
            .iter()
            .filter(|n| !n.dropped && n.role.as_deref() == Some("button"))
            .collect();
        assert_eq!(btns.len(), 2);
        assert!(btns.iter().all(|b| b.name.is_empty()));
    }

    #[test]
    fn description_precedence() {
        let desc = el("span");
        set(&desc, "id", "d");
        add(&desc, &txt("More info"));
        let btn = el("button");
        set(&btn, "aria-describedby", "d");
        set(&btn, "title", "Tip");
        add(&btn, &txt("Save"));
        let (doc_root, _) = doc("T", &[desc, btn]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let b = find(&nodes, "button", Some("Save")).expect("button");
        // Name from content; title is NOT the description
        // because aria-describedby wins.
        assert_eq!(b.description.as_deref(), Some("More info"));
        // Without describedby, the title becomes the
        // description (name came from content, not title).
        let btn2 = el("button");
        set(&btn2, "title", "Tip");
        add(&btn2, &txt("Save"));
        let (doc_root2, _) = doc("T", &[btn2]);
        let nodes2 = build(&doc_root2, &mut TestCtx::new());
        let b2 = find(&nodes2, "button", Some("Save")).expect("button 2");
        assert_eq!(b2.description.as_deref(), Some("Tip"));
    }

    #[test]
    fn form_section_roles_need_name() {
        let f1 = el("form");
        set(&f1, "aria-label", "Search");
        let f2 = el("form");
        let s1 = el("section");
        set(&s1, "aria-label", "News");
        let s2 = el("section");
        let (doc_root, _) = doc("T", &[f1, f2, s1, s2]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "form", Some("Search")).expect("named form");
        find(&nodes, "region", Some("News")).expect("named section");
        // The unnamed form/section are generics with no
        // children → dropped (only root + body survive besides
        // the named ones).
        assert_eq!(
            nodes.iter().filter(|n| !n.dropped).count(),
            4 // root, body, form, region
        );
    }

    #[test]
    fn footer_header_context() {
        let article = el("article");
        let foot_in = el("footer");
        add(&article, &foot_in);
        let foot_out = el("footer");
        let head_in = el("header");
        add(&article, &head_in);
        let head_out = el("header");
        let (doc_root, _) = doc("T", &[article, foot_out, head_out]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "contentinfo", None).expect("top-level footer");
        find(&nodes, "banner", None).expect("top-level header");
        // The in-article footer/header are generics with no
        // children → dropped.
        assert_eq!(
            nodes.iter().filter(|n| !n.dropped).count(),
            5 // root, body, article, footer, header
        );
    }

    #[test]
    fn th_scope_rules() {
        let th_col = el("th");
        set(&th_col, "scope", "col");
        let th_row = el("th");
        set(&th_row, "scope", "row");
        let tr1 = el("tr");
        add(&tr1, &th_col);
        let tr2 = el("tr");
        add(&tr2, &th_row);
        let table = el("table");
        add(&table, &tr1);
        add(&table, &tr2);
        let (doc_root, _) = doc("T", &[table]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        let cols: Vec<&AxNode> = nodes
            .iter()
            .filter(|n| !n.dropped && n.role.as_deref() == Some("columnheader"))
            .collect();
        let rows: Vec<&AxNode> = nodes
            .iter()
            .filter(|n| !n.dropped && n.role.as_deref() == Some("rowheader"))
            .collect();
        assert_eq!(cols.len(), 1);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn fieldset_legend_names_group() {
        let legend = el("legend");
        add(&legend, &txt("Group"));
        let fs = el("fieldset");
        add(&fs, &legend);
        let (doc_root, _) = doc("T", &[fs]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "group", Some("Group")).expect("fieldset group");
    }

    #[test]
    fn input_button_defaults() {
        let submit = el("input");
        set(&submit, "type", "submit");
        let reset = el("input");
        set(&reset, "type", "reset");
        set(&reset, "value", "Clear");
        let (doc_root, _) = doc("T", &[submit, reset]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "button", Some("Submit")).expect("submit default");
        find(&nodes, "button", Some("Clear")).expect("reset value");
    }

    #[test]
    fn select_multiple_is_listbox() {
        let s = el("select");
        set(&s, "multiple", "");
        let (doc_root, _) = doc("T", &[s]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        find(&nodes, "listbox", None).expect("listbox");
    }

    #[test]
    fn subtree_and_depth_selection() {
        let b = el("button");
        add(&b, &txt("Deep"));
        let div = el("div");
        add(&div, &b);
        let (doc_root, _) = doc("T", &[div]);
        let nodes = build(&doc_root, &mut TestCtx::new());
        // Depth 0 keeps only the root.
        let mut d0 = nodes.clone();
        mark_beyond_depth(&mut d0, 0);
        assert_eq!(d0.iter().filter(|n| !n.dropped).count(), 1);
        // The button's subtree is itself + its StaticText.
        let btn = find(&nodes, "button", Some("Deep")).expect("button");
        let btn_idx = nodes.iter().position(|n| std::ptr::eq(n, btn)).unwrap();
        let mut sub = HashSet::new();
        collect_subtree(&nodes, btn_idx, &mut sub);
        assert_eq!(sub.len(), 2);
    }

    #[test]
    fn ax_value_json_shapes() {
        assert_eq!(
            AxValue::Tristate("mixed").to_json(),
            json!({"type": "tristate", "value": "mixed"})
        );
        assert_eq!(
            AxValue::Role("button".to_string()).to_json(),
            json!({"type": "role", "value": "button"})
        );
        assert_eq!(
            AxValue::Int(3).to_json(),
            json!({"type": "integer", "value": 3})
        );
    }

    // M164: the BiDi `accessibility` locator's role/name
    // resolver — same computation as the tree builder, no
    // tree built. The locator matches ALL elements, so the
    // resolver must NOT prune: a plain div is `generic` with
    // an empty name, and a `display:none` element still has
    // its role and its own name (the spec has no visibility
    // filter — hiddenness only suppresses a node's
    // contribution to OTHER names, never its own).
    #[test]
    fn role_and_name_reuses_the_tree_computation() {
        let header = el("header");
        set(&header, "aria-label", "Site header");
        let banner = el("div");
        set(&banner, "role", "banner");
        set(&banner, "aria-label", "bar");
        let save_labelled = el("button");
        set(&save_labelled, "aria-label", "Save it");
        add(&save_labelled, &txt("Save"));
        let save_content = el("button");
        add(&save_content, &txt("Save it"));
        let plain = el("div");
        add(&plain, &txt("x"));
        let hidden = el("div");
        set(&hidden, "role", "banner");
        set(&hidden, "aria-label", "hidden banner");
        let (doc_root, _) = doc(
            "T",
            &[header, banner, save_labelled, save_content, plain, hidden.clone()],
        );
        // document -> html -> body -> the six fixture nodes.
        let html = el_children(&doc_root)[0].clone();
        let body = el_children(&html)[1].clone();
        let kids = el_children(&body);
        assert_eq!(kids.len(), 6);
        // The `display:none` style only reaches the name
        // computation through the context — install it.
        let check = |node: &NodeRef, want: (&str, &str)| {
            let mut ctx = TestCtx::new().with_style(&hidden, "none", "visible");
            let mut r = AxRoleName::new(&doc_root, &mut ctx);
            assert_eq!(
                r.role_and_name(node),
                (want.0.to_string(), want.1.to_string()),
                "role/name for tag {:?}",
                el_tag(node)
            );
        };
        // Implicit role through the scoping rule: a top-level
        // header is a banner.
        check(&kids[0], ("banner", "Site header"));
        check(&kids[1], ("banner", "bar"));
        check(&kids[2], ("button", "Save it"));
        check(&kids[3], ("button", "Save it"));
        // Plain div: generic role, and `generic` is
        // name-prohibited, so its name is "" even though it
        // has text content.
        check(&kids[4], ("generic", ""));
        // Hidden banner: role AND name still computed.
        check(&kids[5], ("banner", "hidden banner"));
        // Non-elements have neither.
        let text = kids[4].borrow().children[0].clone();
        let mut ctx = TestCtx::new();
        let mut r = AxRoleName::new(&doc_root, &mut ctx);
        assert_eq!(r.role_and_name(&text), (String::new(), String::new()));
    }
}
