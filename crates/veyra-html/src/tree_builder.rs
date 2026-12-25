//! HTML tree builder: turns `Token`s into a `veyra_dom::Document`.
//!
//! WHATWG tree construction, simplified but spec-shaped: insertion modes
//! (`before html` → `in body` → table modes → select), the adoption agency
//! algorithm, foster parenting, active formatting elements with Noah's
//! Ark, and foreign content (SVG/MathML) with integration points.
//!
//! Deliberate simplifications (see `docs/ARCHITECTURE.md` §6 and
//! `docs/PARSER_EVALUATION.md`):
//! no template insertion modes, no `document.write`,
//! UTF-8 input only, scripting disabled (`<noscript>` content is parsed
//! as ordinary DOM). Raw-text/RCDATA tokenizer switches are driven by
//! the tree builder (A200-H36), so foreign `<svg><script>`/`<title>`
//! content stays markup and HTML self-closing raw-text stays raw.

use std::rc::Rc;

use veyra_dom::{
    append_child, attach_declarative_shadow_roots, insert_before, is_void_element, parent_node,
    Document, Namespace, Node, NodeKind, NodeRef,
};

use crate::tokenizer::{Token, Tokenizer};

/// Result of parsing: the document plus non-fatal diagnostics.
pub struct ParseOutput {
    pub document: Document,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    BeforeHtml,
    BeforeHead,
    InHead,
    AfterHead,
    InBody,
    InTable,
    InTableBody,
    InRow,
    InCell,
    InCaption,
    InSelect,
    /// "In column group" (M182, WHATWG §13.2.6.4.12): `<col>`
    /// children land inside their `<colgroup>`; anything else
    /// pops the colgroup and reprocesses in table. Closes the
    /// M157 `<col>` placement finding.
    InColumnGroup,
    /// "In frameset" (M182, §13.2.6.4.18): only frameset/frame/
    /// noframes/whitespace/comments survive.
    InFrameset,
    /// "After frameset" (M182, §13.2.6.4.19).
    AfterFrameset,
    AfterBody,
    /// "In template" mode (spec §13.2.6.4.16, simplified): template
    /// contents are parsed as direct children of the `<template>`
    /// element (the real algorithm keeps them in a separate content
    /// fragment and tracks a stack of template insertion modes).
    /// Table-related tags delegate to the table modes; everything else
    /// goes to the in-body rules. Return mode in `template_return`.
    InTemplate,
    /// Generic "text" mode (spec §13.2.6.4.8): while a `title`, `style`,
    /// `script`, `textarea`, `xmp`, `iframe`, `noembed` or `noframes`
    /// element is open, character tokens go straight into it. The mode
    /// to return to is kept in `TreeBuilder::text_return`.
    Text,
}

/// Scope variants for "has element in scope" checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Default,
    ListItem,
    Button,
    Table,
    Select,
}

#[derive(Debug, Clone)]
enum FormattingEntry {
    Marker,
    Element(NodeRef),
}

/// Formatting elements (WHATWG §13.2.6): `a, b, big, code, em, font, i,
/// nobr, s, small, strike, strong, tt, u`.
fn is_formatting_element(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "b" | "big" | "code" | "em" | "font" | "i" | "nobr" | "s" | "small"
            | "strike" | "strong" | "tt" | "u"
    )
}

/// Start tags that break out of foreign content (WHATWG §13.2.6.5).
fn is_breakout_tag(tag: &str, attrs: &[(String, String)]) -> bool {
    if matches!(
        tag,
        "b" | "big" | "blockquote" | "body" | "br" | "center" | "code" | "dd" | "div"
            | "dl" | "dt" | "em" | "embed" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            | "head" | "hr" | "i" | "img" | "li" | "listing" | "menu" | "meta" | "nobr"
            | "ol" | "p" | "pre" | "ruby" | "s" | "small" | "span" | "strong" | "strike"
            | "sub" | "sup" | "table" | "tt" | "u" | "ul" | "var"
    ) {
        return true;
    }
    tag == "font"
        && attrs
            .iter()
            .any(|(n, _)| matches!(n.as_str(), "color" | "face" | "size"))
}

/// Block-level start tags that close an open `<p>` first (WHATWG "in
/// body": address, article, aside, blockquote, center, details, dialog,
/// dir, div, dl, fieldset, figcaption, figure, footer, header, hgroup,
/// main, menu, nav, ol, p, section, summary, ul).
fn is_block_close_p_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog"
            | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer"
            | "header" | "hgroup" | "main" | "menu" | "nav" | "ol" | "section" | "summary"
            | "ul"
    )
}

/// Tags that stay inside a table instead of being foster-parented.
fn is_table_structure_tag(tag: &str) -> bool {
    matches!(
        tag,
        "caption"
            | "col"
            | "colgroup"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "table"
            | "style"
            | "script"
            | "template"
    )
}

/// The "special category" (WHATWG §13.2.6): elements that stop the
/// adoption agency algorithm's inner loop and block scope checks.
fn is_special(node: &Node) -> bool {
    let tag = match node.tag_name_lower() {
        Some(t) => t,
        None => return false,
    };
    match node.namespace() {
        Some(Namespace::MathMl) => matches!(
            tag.as_str(),
            "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"
        ),
        Some(Namespace::Svg) => {
            matches!(tag.as_str(), "foreignobject" | "desc" | "title")
        }
        _ => matches!(
            tag.as_str(),
            "address" | "applet" | "area" | "article" | "aside" | "base" | "basefont"
                | "bgsound" | "blockquote" | "body" | "br" | "button" | "caption"
                | "center" | "col" | "colgroup" | "dd" | "details" | "dir" | "div" | "dl"
                | "dt" | "embed" | "fieldset" | "figcaption" | "figure" | "footer"
                | "form" | "frame" | "frameset" | "h1" | "h2" | "h3" | "h4" | "h5"
                | "h6" | "head" | "header" | "hgroup" | "hr" | "html" | "iframe" | "img"
                | "input" | "li" | "link" | "listing" | "main" | "marquee" | "menu"
                | "meta" | "nav" | "noembed" | "noframes" | "noscript" | "object" | "ol"
                | "p" | "param" | "plaintext" | "pre" | "rb" | "rp" | "rt" | "rtc"
                | "script" | "section" | "select" | "source" | "style" | "summary"
                | "table" | "tbody" | "td" | "template" | "textarea" | "tfoot"
                | "th" | "thead" | "title" | "tr" | "track" | "ul" | "wbr" | "xmp"
        ),
    }
}

/// Whether `node` blocks a scope check (WHATWG §13.2.4.2 /
/// html5lib `scopingElements` + scope variants). Blockers are
/// namespace-qualified: a MathML `<td>` does not block the default
/// scope, and only an HTML `<td>` counts for table scope.
/// Allocation-free: tag comparisons use `tag_eq_ignore_case`.
fn scope_blocks_node(scope: Scope, node: &Node) -> bool {
    let ns = node.namespace();
    match scope {
        Scope::Table => {
            ns == Some(Namespace::Html)
                && (node.tag_eq_ignore_case("html")
                    || node.tag_eq_ignore_case("table")
                    || node.tag_eq_ignore_case("template"))
        }
        Scope::Select => false, // select scope is handled separately
        Scope::Default | Scope::ListItem | Scope::Button => {
            let base = match ns {
                Some(Namespace::Html) => {
                    node.tag_eq_ignore_case("applet")
                        || node.tag_eq_ignore_case("caption")
                        || node.tag_eq_ignore_case("html")
                        || node.tag_eq_ignore_case("marquee")
                        || node.tag_eq_ignore_case("object")
                        || node.tag_eq_ignore_case("table")
                        || node.tag_eq_ignore_case("td")
                        || node.tag_eq_ignore_case("th")
                }
                Some(Namespace::MathMl) => {
                    node.tag_eq_ignore_case("mi")
                        || node.tag_eq_ignore_case("mo")
                        || node.tag_eq_ignore_case("mn")
                        || node.tag_eq_ignore_case("ms")
                        || node.tag_eq_ignore_case("mtext")
                        || node.tag_eq_ignore_case("annotation-xml")
                }
                Some(Namespace::Svg) => {
                    node.tag_eq_ignore_case("foreignobject")
                        || node.tag_eq_ignore_case("desc")
                        || node.tag_eq_ignore_case("title")
                }
                // `Other` / `None` never arise from parsing; neither
                // is ever a scope base element.
                Some(Namespace::Other(_)) => false,
                Some(Namespace::None) => false,
                None => false,
            };
            if base {
                return true;
            }
            match scope {
                Scope::ListItem => {
                    ns == Some(Namespace::Html)
                        && (node.tag_eq_ignore_case("ol") || node.tag_eq_ignore_case("ul"))
                }
                Scope::Button => {
                    ns == Some(Namespace::Html) && node.tag_eq_ignore_case("button")
                }
                _ => false,
            }
        }
    }
}

/// SVG tag-name adjustments (WHATWG §13.2.6.5 table).
fn adjust_svg_tag_name(name: &str) -> &str {
    match name {
        "altglyph" => "altGlyph",
        "altglyphdef" => "altGlyphDef",
        "altglyphitem" => "altGlyphItem",
        "animatecolor" => "animateColor",
        "animatemotion" => "animateMotion",
        "animatetransform" => "animateTransform",
        "clippath" => "clipPath",
        "feblend" => "feBlend",
        "fecolormatrix" => "feColorMatrix",
        "fecomponenttransfer" => "feComponentTransfer",
        "fecomposite" => "feComposite",
        "feconvolvematrix" => "feConvolveMatrix",
        "fediffuselighting" => "feDiffuseLighting",
        "fedisplacementmap" => "feDisplacementMap",
        "fedistantlight" => "feDistantLight",
        "fedropshadow" => "feDropShadow",
        "feflood" => "feFlood",
        "fefunca" => "feFuncA",
        "fefuncb" => "feFuncB",
        "fefuncg" => "feFuncG",
        "fefuncr" => "feFuncR",
        "fegaussianblur" => "feGaussianBlur",
        "feimage" => "feImage",
        "femerge" => "feMerge",
        "femergenode" => "feMergeNode",
        "femorphology" => "feMorphology",
        "feoffset" => "feOffset",
        "fepointlight" => "fePointLight",
        "fespecularlighting" => "feSpecularLighting",
        "fespotlight" => "feSpotLight",
        "fetile" => "feTile",
        "feturbulence" => "feTurbulence",
        "foreignobject" => "foreignObject",
        "glyphref" => "glyphRef",
        "lineargradient" => "linearGradient",
        "radialgradient" => "radialGradient",
        "textpath" => "textPath",
        _ => name,
    }
}

/// SVG attribute-name adjustments (WHATWG §13.2.6.5 table).
fn adjust_svg_attr_name(name: &str) -> &str {
    match name {
        "attributename" => "attributeName",
        "attributetype" => "attributeType",
        "basefrequency" => "baseFrequency",
        "baseprofile" => "baseProfile",
        "calcmode" => "calcMode",
        "clippathunits" => "clipPathUnits",
        "contentscripttype" => "contentScriptType",
        "contentstyletype" => "contentStyleType",
        "diffuseconstant" => "diffuseConstant",
        "edgemode" => "edgeMode",
        "externalresourcesrequired" => "externalResourcesRequired",
        "filterres" => "filterRes",
        "filterunits" => "filterUnits",
        "glyphref" => "glyphRef",
        "gradienttransform" => "gradientTransform",
        "gradientunits" => "gradientUnits",
        "kernelmatrix" => "kernelMatrix",
        "kernelunitlength" => "kernelUnitLength",
        "keypoints" => "keyPoints",
        "keysplines" => "keySplines",
        "keytimes" => "keyTimes",
        "lengthadjust" => "lengthAdjust",
        "limitingconeangle" => "limitingConeAngle",
        "markerheight" => "markerHeight",
        "markerunits" => "markerUnits",
        "markerwidth" => "markerWidth",
        "maskcontentunits" => "maskContentUnits",
        "maskunits" => "maskUnits",
        "numoctaves" => "numOctaves",
        "pathlength" => "pathLength",
        "patterncontentunits" => "patternContentUnits",
        "patterntransform" => "patternTransform",
        "patternunits" => "patternUnits",
        "pointsatx" => "pointsAtX",
        "pointsaty" => "pointsAtY",
        "pointsatz" => "pointsAtZ",
        "preservealpha" => "preserveAlpha",
        "preserveaspectratio" => "preserveAspectRatio",
        "primitiveunits" => "primitiveUnits",
        "refx" => "refX",
        "refy" => "refY",
        "repeatcount" => "repeatCount",
        "repeatdur" => "repeatDur",
        "requiredextensions" => "requiredExtensions",
        "requiredfeatures" => "requiredFeatures",
        "specularconstant" => "specularConstant",
        "specularexponent" => "specularExponent",
        "spreadmethod" => "spreadMethod",
        "startoffset" => "startOffset",
        "stddeviation" => "stdDeviation",
        "stitchtiles" => "stitchTiles",
        "surfacescale" => "surfaceScale",
        "systemlanguage" => "systemLanguage",
        "tablevalues" => "tableValues",
        "targetx" => "targetX",
        "targety" => "targetY",
        "textlength" => "textLength",
        "viewbox" => "viewBox",
        "viewtarget" => "viewTarget",
        "xchannelselector" => "xChannelSelector",
        "ychannelselector" => "yChannelSelector",
        "zoomandpan" => "zoomAndPan",
        _ => name,
    }
}

/// Adjust attribute names for a foreign element: SVG table, MathML
/// `definitionURL`. `xlink:*` / `xml:*` / `xmlns*` pass through
/// unchanged (their namespace is not tracked; the dump prints the
/// prefixed name as-is).
fn adjust_foreign_attrs(attrs: &[(String, String)], ns: Namespace) -> Vec<(String, String)> {
    attrs
        .iter()
        .map(|(n, v)| {
            let adjusted = match ns {
                Namespace::Svg => adjust_svg_attr_name(n),
                Namespace::MathMl if n == "definitionurl" => "definitionURL",
                _ => n.as_str(),
            };
            (adjusted.to_string(), v.clone())
        })
        .collect()
}

/// HTML integration point: SVG `foreignObject`/`desc`/`title`, or MathML
/// `annotation-xml` with an HTML encoding.
fn is_html_integration_point(node: &NodeRef) -> bool {
    let b = node.borrow();
    let Some(ns) = b.namespace() else {
        return false;
    };
    match ns {
        Namespace::Svg => {
            b.tag_eq_ignore_case("foreignobject")
                || b.tag_eq_ignore_case("desc")
                || b.tag_eq_ignore_case("title")
        }
        Namespace::MathMl => {
            b.tag_eq_ignore_case("annotation-xml")
                && matches!(
                    b.get_attribute("encoding")
                        .map(|e| e.to_ascii_lowercase())
                        .as_deref(),
                    Some("text/html") | Some("application/xhtml+xml")
                )
        }
        Namespace::Html => false,
        // `Other` / `None` never arise from parsing; neither is ever
        // an HTML integration point.
        Namespace::Other(_) => false,
        Namespace::None => false,
    }
}

/// MathML text integration point: `mi`, `mo`, `mn`, `ms`, `mtext`.
fn is_mathml_text_integration_point(node: &NodeRef) -> bool {
    let b = node.borrow();
    b.namespace() == Some(Namespace::MathMl)
        && (b.tag_eq_ignore_case("mi")
            || b.tag_eq_ignore_case("mo")
            || b.tag_eq_ignore_case("mn")
            || b.tag_eq_ignore_case("ms")
            || b.tag_eq_ignore_case("mtext"))
}

struct TreeBuilder {
    doc: Document,
    stack: Vec<NodeRef>,
    mode: Mode,
    diagnostics: Vec<String>,
    saw_doctype: bool,
    /// Set after `<pre>` / `<listing>`: drop one leading newline.
    skip_newline_once: bool,
    /// List of active formatting elements (+ markers).
    formatting: Vec<FormattingEntry>,
    /// Fragment parsing: the context element (insertion fallback when
    /// the stack empties, and the element whose children are returned).
    fragment_context: Option<NodeRef>,
    /// Mode to return to when a "text" element (`title`, `style`,
    /// `script`, `textarea`, ...) is closed.
    text_return: Mode,
    /// Mode to return to when a `<template>` element is closed.
    template_return: Mode,
    /// Fragment parsing: the synthetic `html` element at the bottom of
    /// the stack. Insertions targeting it are redirected into the
    /// fragment context element (spec §13.4 insertion target
    /// redirection), so content after a breakout or a stray end tag
    /// that pops the context still lands in the fragment.
    fragment_root: Option<NodeRef>,
    /// Raw-text/RCDATA/plaintext tag the tokenizer must switch to
    /// before the next token (set by `enter_text_mode`/`<plaintext>`,
    /// drained by the parse driver). A200-H36.
    pending_raw_text: Option<String>,
    /// The frameset-ok flag (M182, §13.2.6.4.7): true until body
    /// content that forbids a later `<frameset>` replacing the
    /// body. Simplified clearing set: non-whitespace text and
    /// start tags other than html/body/head/script/template and
    /// hidden inputs.
    frameset_ok: bool,
}

impl TreeBuilder {
    fn new() -> Self {
        let doc = Document::new();
        TreeBuilder {
            doc,
            stack: Vec::new(),
            mode: Mode::BeforeHtml,
            diagnostics: Vec::new(),
            saw_doctype: false,
            skip_newline_once: false,
            formatting: Vec::new(),
            fragment_context: None,
            text_return: Mode::InBody,
            template_return: Mode::InBody,
            fragment_root: None,
            frameset_ok: true,
            pending_raw_text: None,
        }
    }

    /// The node new content is inserted into, applying fragment
    /// insertion-target redirection (§13.4): content targeting the
    /// synthetic fragment `html` root goes into the context element.
    fn insertion_parent(&self) -> NodeRef {
        let parent = self.current_node();
        if let (Some(root), Some(ctx)) = (&self.fragment_root, &self.fragment_context) {
            if Rc::ptr_eq(root, &parent) {
                return ctx.clone();
            }
        }
        parent
    }

    fn current_node(&self) -> NodeRef {
        self.stack
            .last()
            .cloned()
            .or_else(|| self.fragment_context.clone())
            .unwrap_or_else(|| self.doc.root.clone())
    }

    fn diag(&mut self, message: impl Into<String>) {
        self.diagnostics.push(message.into());
    }

    fn stack_contains(&self, node: &NodeRef) -> bool {
        self.stack.iter().any(|n| Rc::ptr_eq(n, node))
    }

    fn stack_index(&self, node: &NodeRef) -> Option<usize> {
        self.stack.iter().position(|n| Rc::ptr_eq(n, node))
    }

    fn remove_from_stack(&mut self, node: &NodeRef) -> bool {
        if let Some(i) = self.stack_index(node) {
            self.stack.remove(i);
            true
        } else {
            false
        }
    }

    fn pop_until(&mut self, tags: &[&str]) -> bool {
        let position = self
            .stack
            .iter()
            .rposition(|node| tags.iter().any(|t| node.borrow().tag_eq_ignore_case(t)));
        match position {
            Some(index) => {
                self.stack.truncate(index);
                true
            }
            None => false,
        }
    }

    fn has_open(&self, tag: &str) -> bool {
        self.stack
            .iter()
            .any(|n| n.borrow().tag_eq_ignore_case(tag))
    }

    fn has_in_scope(&self, tags: &[&str], scope: Scope) -> bool {
        self.last_in_scope(tags, scope).is_some()
    }

    fn last_in_scope(&self, tags: &[&str], scope: Scope) -> Option<NodeRef> {
        // Scope checks compare (namespace, tag) pairs, not tag names
        // alone (html5lib `elementInScope` / WHATWG §13.2.4.2): a
        // MathML `<td>` is not an HTML `<td>` in table scope, and a
        // MathML `<mi>` blocks the default scope. All targets here are
        // HTML elements, so a match requires the HTML namespace.
        for node in self.stack.iter().rev() {
            // The fragment context element is not on the stack in the
            // modern spec (§13.4); it sits here only to provide the
            // foreign namespace/integration-point context. Scope checks
            // must not see it: treat it as a blocker, as if the scan
            // had reached the `html` root below it.
            if self
                .fragment_context
                .as_ref()
                .map(|c| Rc::ptr_eq(c, node))
                .unwrap_or(false)
            {
                return None;
            }
            let b = node.borrow();
            let ns = b.namespace();
            let is_match = ns == Some(Namespace::Html)
                && tags.iter().any(|t| b.tag_eq_ignore_case(t));
            if is_match {
                return Some(node.clone());
            }
            let blocks = match scope {
                Scope::Select => {
                    !(ns == Some(Namespace::Html)
                        && (b.tag_eq_ignore_case("optgroup")
                            || b.tag_eq_ignore_case("option")))
                }
                _ => scope_blocks_node(scope, &b),
            };
            if blocks {
                return None;
            }
        }
        None
    }

    fn clear_stack_to_context(&mut self, tags: &[&str]) {
        while let Some(top) = self.stack.last() {
            if tags.iter().any(|t| top.borrow().tag_eq_ignore_case(t)) {
                break;
            }
            self.stack.pop();
        }
    }

    /// Pop elements while the current node is in the implied-end-tag
    /// set (`dd`, `dt`, `li`, `optgroup`, `option`, `p`, `rb`, `rp`,
    /// `rt`, `rtc`), except for the tags in `except`.
    fn generate_implied_end_tags(&mut self, except: &[&str]) {
        const IMPLIED: &[&str] = &[
            "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc",
        ];
        while let Some(top) = self.stack.last() {
            let is_implied = {
                let b = top.borrow();
                IMPLIED.iter().any(|t| {
                    b.tag_eq_ignore_case(t) && !except.iter().any(|e| b.tag_eq_ignore_case(e))
                })
            };
            if is_implied {
                self.stack.pop();
            } else {
                break;
            }
        }
    }

    // -- active formatting elements -----------------------------------

    fn active_formatting_has(&self, node: &NodeRef) -> bool {
        self.formatting.iter().any(|e| match e {
            FormattingEntry::Element(el) => Rc::ptr_eq(el, node),
            FormattingEntry::Marker => false,
        })
    }

    fn active_formatting_index(&self, node: &NodeRef) -> Option<usize> {
        self.formatting.iter().position(|e| match e {
            FormattingEntry::Element(el) => Rc::ptr_eq(el, node),
            FormattingEntry::Marker => false,
        })
    }

    /// Last element with `tag` in the active formatting list, searching
    /// back from the end and stopping at a marker.
    fn last_active_formatting_with_tag(&self, tag: &str) -> Option<NodeRef> {
        for entry in self.formatting.iter().rev() {
            match entry {
                FormattingEntry::Marker => return None,
                FormattingEntry::Element(el) => {
                    if el.borrow().tag_eq_ignore_case(tag) {
                        return Some(el.clone());
                    }
                }
            }
        }
        None
    }

    fn remove_from_active_formatting(&mut self, node: &NodeRef) {
        if let Some(i) = self.active_formatting_index(node) {
            self.formatting.remove(i);
        }
    }

    fn replace_in_active_formatting(&mut self, old: &NodeRef, new: NodeRef) {
        if let Some(i) = self.active_formatting_index(old) {
            self.formatting[i] = FormattingEntry::Element(new);
        }
    }

    fn insert_formatting_element(&mut self, el: NodeRef) {
        let (tag, attrs, ns) = {
            let b = el.borrow();
            let data = match &b.kind {
                NodeKind::Element(d) => d,
                _ => return,
            };
            (
                data.tag.clone(),
                data.attributes.clone(),
                data.namespace.clone(),
            )
        };
        let mut identical = 0;
        let mut earliest: Option<usize> = None;
        for (i, entry) in self.formatting.iter().enumerate().rev() {
            match entry {
                FormattingEntry::Marker => break,
                FormattingEntry::Element(other) => {
                    let same = {
                        let b = other.borrow();
                        match &b.kind {
                            NodeKind::Element(d) => {
                                d.tag == tag && d.attributes == attrs && d.namespace == ns
                            }
                            _ => false,
                        }
                    };
                    if same {
                        identical += 1;
                        earliest = Some(i);
                    }
                }
            }
        }
        if identical >= 3 {
            if let Some(i) = earliest {
                self.formatting.remove(i);
            }
        }
        self.formatting.push(FormattingEntry::Element(el));
    }

    fn push_formatting_marker(&mut self) {
        self.formatting.push(FormattingEntry::Marker);
    }

    fn clear_formatting_to_marker(&mut self) {
        while let Some(entry) = self.formatting.pop() {
            if matches!(entry, FormattingEntry::Marker) {
                break;
            }
        }
    }

    fn reconstruct_formatting(&mut self) {
        let len = self.formatting.len();
        if len == 0 {
            return;
        }
        match &self.formatting[len - 1] {
            FormattingEntry::Marker => return,
            FormattingEntry::Element(el) if self.stack_contains(el) => return,
            _ => {}
        }
        let mut idx = len - 1;
        loop {
            match &self.formatting[idx] {
                FormattingEntry::Marker => {
                    idx += 1;
                    break;
                }
                FormattingEntry::Element(el) if self.stack_contains(el) => {
                    idx += 1;
                    break;
                }
                _ => {
                    if idx == 0 {
                        break;
                    }
                    idx -= 1;
                }
            }
        }
        while idx < self.formatting.len() {
            if let FormattingEntry::Element(el) = self.formatting[idx].clone() {
                let clone = Node::clone_shallow(&el);
                self.insert_node(clone.clone());
                if Self::is_inserted(&clone) {
                    self.stack.push(clone.clone());
                    self.formatting[idx] = FormattingEntry::Element(clone);
                }
            }
            idx += 1;
        }
    }

    // -- insertion -----------------------------------------------------

    fn in_table_context(&self) -> bool {
        self.stack
            .last()
            .map(|n| {
                let b = n.borrow();
                b.tag_eq_ignore_case("table")
                    || b.tag_eq_ignore_case("tbody")
                    || b.tag_eq_ignore_case("thead")
                    || b.tag_eq_ignore_case("tfoot")
                    || b.tag_eq_ignore_case("tr")
            })
            .unwrap_or(false)
    }

    fn foster_parent_target(&self) -> Option<(NodeRef, Option<NodeRef>)> {
        let table_idx = self
            .stack
            .iter()
            .rposition(|n| n.borrow().tag_eq_ignore_case("table"))?;
        let table = self.stack[table_idx].clone();
        if let Some(parent) = parent_node(&table) {
            Some((parent, Some(table)))
        } else if table_idx > 0 {
            Some((self.stack[table_idx - 1].clone(), None))
        } else {
            Some((self.doc.root.clone(), None))
        }
    }

    fn should_foster(&self, child: &NodeRef) -> bool {
        if !self.in_table_context() {
            return false;
        }
        match &child.borrow().kind {
            NodeKind::Element(data) => !is_table_structure_tag(&data.tag),
            NodeKind::Text(t) => !t.trim().is_empty(),
            _ => false,
        }
    }

    fn insert_node(&mut self, child: NodeRef) {
        if self.should_foster(&child) {
            if let Some((parent, before)) = self.foster_parent_target() {
                match insert_before(&parent, child, before.as_ref()) {
                    Ok(()) => return,
                    Err(err) => {
                        self.diag(format!("foster insert failed: {err}"));
                        return;
                    }
                }
            }
        }
        let parent = self.insertion_parent();
        if let Err(err) = append_child(&parent, child) {
            self.diag(format!("insert failed: {err}"));
        }
    }

    fn insert_text(&mut self, data: &str) {
        if data.is_empty() {
            return;
        }
        let mut data = data.to_string();
        if self.skip_newline_once {
            self.skip_newline_once = false;
            if let Some(stripped) = data.strip_prefix('\n') {
                data = stripped.to_string();
            } else if let Some(stripped) = data.strip_prefix("\r\n") {
                data = stripped.to_string();
            }
            if data.is_empty() {
                return;
            }
        }
        if !data.trim().is_empty() && self.in_table_context() {
            if let Some((parent, before)) = self.foster_parent_target() {
                if let Some(table) = &before {
                    let idx = parent
                        .borrow()
                        .children
                        .iter()
                        .position(|c| Rc::ptr_eq(c, table));
                    if let Some(idx) = idx {
                        if idx > 0 {
                            let prev = parent.borrow().children[idx - 1].clone();
                            if prev.borrow().is_text() {
                                if let NodeKind::Text(existing) =
                                    &mut prev.borrow_mut().kind
                                {
                                    existing.push_str(&data);
                                    return;
                                }
                            }
                        }
                    }
                }
                let text = Node::text(&data);
                if let Err(err) = insert_before(&parent, text, before.as_ref()) {
                    self.diag(format!("foster text insert failed: {err}"));
                }
                return;
            }
        }
        let parent = self.insertion_parent();
        let last_is_text = parent
            .borrow()
            .children
            .last()
            .map(|c| c.borrow().is_text())
            .unwrap_or(false);
        if last_is_text {
            let last = parent.borrow().children.last().unwrap().clone();
            if let NodeKind::Text(existing) = &mut last.borrow_mut().kind {
                existing.push_str(&data);
            }
            return;
        }
        self.insert_node(Node::text(&data));
    }

    fn insert_comment(&mut self, data: &str) {
        self.insert_node(Node::comment(data));
    }

    fn insert_element_ns(
        &mut self,
        name: &str,
        attrs: &[(String, String)],
        ns: Namespace,
    ) -> NodeRef {
        // `Namespace` is not `Copy` (M86: `Other(String)`); decide
        // once, then move it into the element constructor.
        let is_html = ns == Namespace::Html;
        let el = if is_html {
            Node::element(name)
        } else {
            Node::element_ns(name, ns)
        };
        for (name, value) in attrs {
            if is_html {
                el.borrow_mut().set_attribute(name, value);
            } else {
                el.borrow_mut().set_attribute_raw(name, value);
            }
        }
        self.insert_node(el.clone());
        el
    }

    fn insert_element(&mut self, name: &str, attrs: &[(String, String)]) -> NodeRef {
        self.insert_element_ns(name, attrs, Namespace::Html)
    }

    fn push_element(&mut self, name: &str, attrs: &[(String, String)]) {
        let el = self.insert_element(name, attrs);
        if !is_void_element(name) && Self::is_inserted(&el) {
            self.stack.push(el);
        }
    }

    /// True when `node` was actually inserted into the tree.
    /// Insertions can fail (depth cap); a failed insert must not leave
    /// the element on the stack of open elements, or the stack would
    /// grow without bound on adversarial input (100k nested divs).
    fn is_inserted(node: &NodeRef) -> bool {
        parent_node(node).is_some()
    }

    fn merge_attributes(&mut self, target: &NodeRef, attrs: &[(String, String)]) {
        for (name, value) in attrs {
            if target.borrow().get_attribute(name).is_none() {
                target.borrow_mut().set_attribute(name, value);
            }
        }
    }

    fn html_element(&self) -> Option<NodeRef> {
        self.doc.document_element()
    }

    fn implied_html(&mut self) {
        let html = Node::element("html");
        if let Err(err) = append_child(&self.doc.root, html.clone()) {
            self.diag(format!("implied <html> failed: {err}"));
        } else {
            self.stack.push(html);
        }
        self.mode = Mode::BeforeHead;
    }

    fn implied_head(&mut self) {
        let head = self.insert_element("head", &[]);
        self.stack.push(head);
        self.mode = Mode::InHead;
    }

    fn implied_body(&mut self) {
        let body = self.insert_element("body", &[]);
        self.stack.push(body);
        self.mode = Mode::InBody;
    }

    /// Reset the insertion mode from the stack of open elements
    /// (WHATWG §13.2.6.4 "reset the insertion mode appropriately").
    /// Used after `</template>` and `</select>`: the mode must follow
    /// whatever element is now on top (e.g. `</template>` in the head
    /// returns to "in head", so the body is still created).
    fn reset_insertion_mode(&mut self) {
        let len = self.stack.len();
        for (i, node) in self.stack.iter().enumerate().rev() {
            let tag = node.borrow().tag_name_lower();
            // Fragment case: the first node (the html root) stands in
            // for the context element.
            let tag = if i == 0 && len > 0 {
                match &self.fragment_context {
                    Some(ctx) => ctx.borrow().tag_name_lower(),
                    None => tag,
                }
            } else {
                tag
            };
            let next = match tag.as_deref() {
                Some("td") | Some("th") => Mode::InCell,
                Some("tr") => Mode::InRow,
                Some("tbody") | Some("thead") | Some("tfoot") => Mode::InTableBody,
                Some("caption") => Mode::InCaption,
                Some("colgroup") => Mode::InColumnGroup,
                Some("table") => Mode::InTable,
                Some("template") => Mode::InTemplate,
                Some("select") => Mode::InSelect,
                Some("head") => Mode::InHead,
                Some("body") => Mode::InBody,
                Some("frameset") => Mode::InFrameset,
                Some("html") => Mode::BeforeHead,
                _ => continue,
            };
            if next == Mode::InTemplate {
                self.template_return = Mode::InBody;
            }
            self.mode = next;
            return;
        }
        self.mode = Mode::InBody;
    }

    fn close_p_if_open(&mut self) {
        if self.has_in_scope(&["p"], Scope::Button) {
            self.pop_until(&["p"]);
        }
    }

    // -- adoption agency algorithm --------------------------------------
    //
    // WHATWG §13.2.6.4, as implemented by html5lib 1.1 (the reference for
    // the vendored WPT tree-construction corpus). Key points that differ
    // from a naive port:
    // - The furthest block is the first *special* element scanning the
    //   stack from the formatting element TOWARD THE TOP (higher index),
    //   never an ancestor.
    // - The common ancestor is the element immediately ABOVE the
    //   formatting element toward the root (index fe_idx - 1).
    // - The inner loop walks DOWNWARD from the furthest block toward the
    //   formatting element, at most 3 iterations.
    // - The bookmark is an index into the active formatting list.

    fn adoption_agency(&mut self, tag: &str) {
        for _outer in 0..8 {
            let Some(fe) = self.last_in_scope(&[tag], Scope::Default) else {
                // No formatting element in scope: generic end-tag handling.
                if self.has_in_scope(&[tag], Scope::Default) {
                    self.pop_until(&[tag]);
                }
                return;
            };
            if !self.active_formatting_has(&fe) {
                // The in-scope element is not a formatting element
                // (e.g. a stray <p> found by scope): nothing to adopt.
                return;
            }
            if !self.stack_contains(&fe) {
                self.remove_from_active_formatting(&fe);
                return;
            }
            if !self.has_in_scope(&[tag], Scope::Default) {
                return;
            }
            let fe_idx = match self.stack_index(&fe) {
                Some(i) => i,
                None => return,
            };
            // Furthest block: first special element at or after fe.
            let fb_idx = (fe_idx..self.stack.len())
                .find(|&i| is_special(&self.stack[i].borrow()));
            let Some(fb_idx) = fb_idx else {
                // No furthest block: pop everything from the top down
                // to and including the formatting element.
                while let Some(el) = self.stack.pop() {
                    if Rc::ptr_eq(&el, &fe) {
                        break;
                    }
                }
                self.remove_from_active_formatting(&fe);
                return;
            };
            let furthest_block = self.stack[fb_idx].clone();
            let common_ancestor = self.stack[fe_idx - 1].clone();
            let mut bookmark = self
                .active_formatting_index(&fe)
                .unwrap_or(self.formatting.len());
            let mut last_node = furthest_block.clone();
            let mut node_idx = fb_idx;
            let mut inner_counter = 0;
            while inner_counter < 3 {
                inner_counter += 1;
                if node_idx == 0 {
                    break;
                }
                node_idx -= 1;
                let node = self.stack[node_idx].clone();
                if !self.active_formatting_has(&node) {
                    self.stack.remove(node_idx);
                    continue;
                }
                if Rc::ptr_eq(&node, &fe) {
                    break;
                }
                if Rc::ptr_eq(&last_node, &furthest_block) {
                    bookmark = self
                        .active_formatting_index(&node)
                        .map(|i| i + 1)
                        .unwrap_or(bookmark);
                }
                let clone = Node::clone_shallow(&node);
                self.replace_in_active_formatting(&node, clone.clone());
                self.stack[node_idx] = clone.clone();
                let node = clone;
                if let Err(err) = append_child(&node, last_node.clone()) {
                    self.diag(format!("AAA move failed: {err}"));
                }
                last_node = node;
            }
            // Step 10: move lastNode under the common ancestor (foster
            // parent it when the ancestor is a table context element).
            let ancestor_is_table = {
                let b = common_ancestor.borrow();
                b.tag_eq_ignore_case("table")
                    || b.tag_eq_ignore_case("tbody")
                    || b.tag_eq_ignore_case("tfoot")
                    || b.tag_eq_ignore_case("thead")
                    || b.tag_eq_ignore_case("tr")
            };
            if ancestor_is_table {
                if let Some((parent, before)) = self.foster_parent_target() {
                    if insert_before(&parent, last_node.clone(), before.as_ref()).is_err() {
                        let _ = append_child(&common_ancestor, last_node.clone());
                    }
                } else {
                    let _ = append_child(&common_ancestor, last_node.clone());
                }
            } else if let Err(err) = append_child(&common_ancestor, last_node.clone()) {
                self.diag(format!("AAA move to ancestor failed: {err}"));
            }
            // Steps 11-13: clone fe, move fb's children into the clone,
            // append the clone to fb.
            let fe_clone = Node::clone_shallow(&fe);
            let fb_children = furthest_block.borrow().children.clone();
            for child in fb_children {
                if let Err(err) = append_child(&fe_clone, child) {
                    self.diag(format!("AAA child move failed: {err}"));
                }
            }
            if let Err(err) = append_child(&furthest_block, fe_clone.clone()) {
                self.diag(format!("AAA clone append failed: {err}"));
            }
            // Steps 14-15: replace fe with the clone in the list (at the
            // bookmark) and in the stack (right after the furthest block).
            self.remove_from_active_formatting(&fe);
            let at = bookmark.min(self.formatting.len());
            self.formatting.insert(at, FormattingEntry::Element(fe_clone.clone()));
            self.remove_from_stack(&fe);
            if Self::is_inserted(&fe_clone) {
                if let Some(fb_pos) = self.stack_index(&furthest_block) {
                    self.stack.insert(fb_pos + 1, fe_clone);
                }
            }
        }
    }

    // -- foreign content ----------------------------------------------

    fn use_foreign_rules(&self, token: &Token) -> bool {
        let Some(cur) = self.stack.last() else {
            return false;
        };
        let ns = cur.borrow().namespace();
        if !matches!(ns, Some(Namespace::Svg) | Some(Namespace::MathMl)) {
            return false;
        }
        match token {
            Token::StartTag { name, .. } => {
                if is_html_integration_point(cur) {
                    return false;
                }
                if is_mathml_text_integration_point(cur)
                    && !matches!(name.as_str(), "mglyph" | "malignmark")
                {
                    return false;
                }
                if ns == Some(Namespace::MathMl)
                    && cur.borrow().tag_eq_ignore_case("annotation-xml")
                    && name == "svg"
                {
                    return false;
                }
                true
            }
            Token::Character(_) => {
                if is_html_integration_point(cur) {
                    return false;
                }
                if is_mathml_text_integration_point(cur) {
                    return false;
                }
                true
            }
            _ => true,
        }
    }

    fn pop_until_html_context(&mut self) {
        while let Some(top) = self.stack.last().cloned() {
            let is_foreign = matches!(
                top.borrow().namespace(),
                Some(Namespace::Svg) | Some(Namespace::MathMl)
            );
            if !is_foreign {
                break;
            }
            if is_html_integration_point(&top) || is_mathml_text_integration_point(&top) {
                break;
            }
            self.stack.pop();
        }
    }

    fn process_foreign(&mut self, token: Token) {
        match token {
            Token::Character(data) => self.insert_text(&data),
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype in foreign content ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => {
                if is_breakout_tag(&name, &attributes) {
                    self.pop_until_html_context();
                    self.process_in_mode(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                    return;
                }
                let cur_ns = self
                    .current_node()
                    .borrow()
                    .namespace()
                    .unwrap_or(Namespace::Html);
                let ns = match name.as_str() {
                    "svg" => Namespace::Svg,
                    "math" => Namespace::MathMl,
                    _ => cur_ns,
                };
                let tag = if ns == Namespace::Svg {
                    adjust_svg_tag_name(&name).to_string()
                } else {
                    name.clone()
                };
                let attrs = adjust_foreign_attrs(&attributes, ns.clone());
                let el = self.insert_element_ns(&tag, &attrs, ns);
                if !self_closing
                    && !is_void_element(&tag.to_ascii_lowercase())
                    && Self::is_inserted(&el)
                {
                    self.stack.push(el);
                }
            }
            Token::EndTag { name } => {
                if name == "br" || name == "p" {
                    self.pop_until_html_context();
                    self.process_in_mode(Token::EndTag { name });
                    return;
                }
                let mut idx = self.stack.len();
                while idx > 0 {
                    idx -= 1;
                    let node = self.stack[idx].clone();
                    if node.borrow().tag_eq_ignore_case(&name) {
                        self.stack.truncate(idx);
                        return;
                    }
                    if node.borrow().namespace() == Some(Namespace::Html) {
                        self.process_in_mode(Token::EndTag { name });
                        return;
                    }
                }
                self.diag(format!("stray end tag </{name}> in foreign content ignored"));
            }
            Token::Eof => {
                self.stack.clear();
                self.mode = Mode::AfterBody;
            }
            Token::Cdata { .. } => {
                unreachable!()
            }
        }
    }

    fn process(&mut self, token: Token) {
        if let Token::Cdata { data, terminated } = token {
            let cur = self.current_node();
            let is_foreign = matches!(
                cur.borrow().namespace(),
                Some(Namespace::Svg) | Some(Namespace::MathMl)
            );
            if is_foreign && !is_html_integration_point(&cur) {
                self.insert_text(&data);
            } else if terminated {
                self.insert_comment(&format!("[CDATA[{data}]]"));
            } else {
                self.insert_comment(&format!("[CDATA[{data}"));
            }
            return;
        }
        if self.use_foreign_rules(&token) {
            self.process_foreign(token);
            return;
        }
        self.process_in_mode(token)
    }

    /// Dispatch a token to the current insertion mode directly, WITHOUT
    /// the foreign-content check. Used when the foreign-content rules
    /// defer a token to the insertion mode: re-entering `process` here
    /// would loop forever, because the current node is still foreign
    /// (e.g. `</table>` inside `<math>` defers to the table modes,
    /// which must consume the token, not hand it back to foreign).
    fn process_in_mode(&mut self, token: Token) {
        match self.mode {
            Mode::BeforeHtml => self.before_html(token),
            Mode::BeforeHead => self.before_head(token),
            Mode::InHead => self.in_head(token),
            Mode::AfterHead => self.after_head(token),
            Mode::InBody => self.in_body(token),
            Mode::InTable => self.in_table(token),
            Mode::InTableBody => self.in_table_body(token),
            Mode::InRow => self.in_row(token),
            Mode::InCell => self.in_cell(token),
            Mode::InCaption => self.in_caption(token),
            Mode::InSelect => self.in_select(token),
            Mode::InColumnGroup => self.in_column_group(token),
            Mode::InFrameset => self.in_frameset(token),
            Mode::AfterFrameset => self.after_frameset(token),
            Mode::AfterBody => self.after_body(token),
            Mode::Text => self.in_text(token),
            Mode::InTemplate => self.in_template(token),
        }
    }

    /// Enter "in template" mode after pushing a `<template>` element.
    fn enter_template_mode(&mut self, return_mode: Mode) {
        self.template_return = return_mode;
        self.mode = Mode::InTemplate;
    }

    fn in_template(&mut self, token: Token) {
        match token {
            Token::Character(data) => self.insert_text(&data),
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype in template ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "caption" | "colgroup" | "tbody" | "tfoot" | "thead" | "table" => {
                    self.mode = Mode::InTable;
                    self.in_table(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                "tr" => {
                    self.mode = Mode::InTableBody;
                    self.in_table_body(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                "td" | "th" => {
                    self.mode = Mode::InRow;
                    self.in_row(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                "select" => {
                    self.mode = Mode::InSelect;
                    self.in_select(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                _ => {
                    self.in_body(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
            },
            Token::EndTag { name } => {
                if name == "template" {
                    if self.has_open("template") {
                        self.pop_until(&["template"]);
                        self.reset_insertion_mode();
                    }
                } else {
                    // Close only elements opened *inside* the template;
                    // end tags for elements opened outside it (e.g.
                    // `</div>` for a div opened before the
                    // `<template>`) are ignored (§13.2.6.4.16).
                    let template_idx = self
                        .stack
                        .iter()
                        .rposition(|n| n.borrow().tag_eq_ignore_case("template"));
                    let inside = match template_idx {
                        Some(ti) => self
                            .stack
                            .iter()
                            .skip(ti + 1)
                            .any(|n| n.borrow().tag_eq_ignore_case(&name)),
                        None => false,
                    };
                    if inside {
                        self.in_body(Token::EndTag { name });
                    } else {
                        self.diag(format!("end tag </{name}> in template ignored"));
                    }
                }
            }
            Token::Eof => {
                if self.has_open("template") {
                    self.pop_until(&["template"]);
                }
                self.mode = self.template_return;
                self.process(Token::Eof);
            }
            Token::Cdata { .. } => unreachable!(),
        }
    }

    /// Enter the generic "text" insertion mode for a raw-text/RCDATA
    /// element that was just pushed; `return_mode` is restored when
    /// its end tag arrives.
    fn enter_text_mode(&mut self, return_mode: Mode) {
        self.text_return = return_mode;
        self.mode = Mode::Text;
        // A200-H36: the just-pushed HTML element drives the tokenizer
        // switch, self-closing flag notwithstanding.
        self.pending_raw_text = self
            .stack
            .last()
            .and_then(|n| n.borrow().tag_name_lower())
            .filter(|t| {
                crate::tokenizer::is_raw_text_element(t)
                    || crate::tokenizer::is_rcdata_element(t)
            });
    }

    /// Drive the tokenizer token-by-token, applying pending raw-text
    /// switches between tokens. `process_eof` is false for fragments
    /// (existing behavior: EOF only ends the fragment).
    fn run(&mut self, tokenizer: &mut Tokenizer, process_eof: bool) {
        loop {
            let token = tokenizer.next_token();
            let done = matches!(token, Token::Eof);
            if !done || process_eof {
                self.process(token);
            }
            if let Some(tag) = self.pending_raw_text.take() {
                tokenizer.consume_raw_text_for(&tag);
            }
            if done {
                break;
            }
        }
    }

    fn in_text(&mut self, token: Token) {
        match token {
            Token::Character(data) => self.insert_text(&data),
            Token::Comment(data) => self.insert_comment(&data),
            Token::EndTag { name } => {
                let current_is_named = self
                    .stack
                    .last()
                    .map(|n| n.borrow().tag_eq_ignore_case(&name))
                    .unwrap_or(false);
                if current_is_named {
                    self.stack.pop();
                    self.mode = self.text_return;
                } else {
                    self.diag(format!("stray end tag </{name}> in text mode ignored"));
                }
            }
            Token::Eof => {
                self.stack.pop();
                self.mode = self.text_return;
                self.process(Token::Eof);
            }
            Token::Doctype { .. } => self.diag("doctype in text mode ignored"),
            Token::StartTag { name, .. } => {
                self.diag(format!("<{name}> inside raw-text element ignored"))
            }
            Token::Cdata { .. } => unreachable!(),
        }
    }

    fn before_html(&mut self, token: Token) {
        match token {
            Token::Doctype {
                name,
                public_id,
                system_id,
                force_quirks,
            } => {
                let dt = Node::doctype(&name, &public_id, &system_id);
                if force_quirks {
                    self.doc.quirks_mode = true;
                }
                if let Err(err) = append_child(&self.doc.root, dt) {
                    self.diag(format!("doctype insert failed: {err}"));
                }
                self.saw_doctype = true;
                // Stay in BeforeHtml: the html element is created when
                // the next token arrives (html5lib InitialPhase does
                // exactly this — jumping straight to BeforeHead would
                // leave <head>/<body> as children of the document).
                self.mode = Mode::BeforeHtml;
            }
            Token::Comment(data) => {
                self.insert_comment(&data);
            }
            Token::Character(data) => {
                if data.chars().all(|c| c.is_whitespace()) {
                    // Whitespace before <html> is ignored (§13.2.6.4.1).
                } else {
                    self.implied_html();
                    self.process(Token::Character(data));
                }
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if name == "html" => {
                let html = self.insert_element("html", &attributes);
                self.stack.push(html);
                self.mode = Mode::BeforeHead;
                let _ = self_closing;
            }
            Token::EndTag { name }
                if matches!(name.as_str(), "head" | "body" | "html" | "br") =>
            {
                self.implied_html();
                self.process(Token::EndTag { name });
            }
            Token::EndTag { name } => {
                self.diag(format!("stray end tag </{name}> before html ignored"));
            }
            Token::Eof => {
                self.implied_html();
                self.process(Token::Eof);
            }
            other => {
                self.implied_html();
                self.process(other);
            }
        }
    }

    fn before_head(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                if data.chars().all(|c| c.is_whitespace()) {
                    self.insert_text(&data);
                } else {
                    self.implied_head();
                    self.process(Token::Character(data));
                }
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if name == "head" => {
                let head = self.insert_element("head", &attributes);
                self.stack.push(head);
                self.mode = Mode::InHead;
                let _ = self_closing;
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if name == "html" => {
                // Merge attributes into the <html> element (in-body rule).
                self.in_body(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                });
            }
            Token::EndTag { name } if name == "head" => {
                self.implied_head();
                self.process(Token::EndTag { name });
            }
            Token::EndTag { name }
                if matches!(name.as_str(), "body" | "html" | "br") =>
            {
                self.implied_head();
                self.process(Token::EndTag { name });
            }
            Token::EndTag { name } => {
                self.diag(format!("stray end tag </{name}> before head ignored"));
            }
            Token::Eof => {
                self.implied_head();
                self.process(Token::Eof);
            }
            other => {
                self.implied_head();
                self.process(other);
            }
        }
    }

    fn in_head(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                if data.chars().all(|c| c.is_whitespace()) {
                    self.insert_text(&data);
                } else {
                    self.pop_head();
                    self.process(Token::Character(data));
                }
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "title" | "style" | "script" | "noframes" => {
                    self.push_element(&name, &attributes);
                    self.enter_text_mode(Mode::InHead);
                    let _ = self_closing;
                }
                "noscript" => {
                    // Scripting disabled: <noscript> content is ordinary DOM.
                    self.push_element(&name, &attributes);
                    let _ = self_closing;
                }
                "base" | "basefont" | "bgsound" | "link" | "meta" => {
                    self.insert_element(&name, &attributes);
                }
                "head" => self.diag("<head> in head ignored"),
                "html" => {
                    self.in_body(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                "template" => {
                    self.push_element(&name, &attributes);
                    self.enter_template_mode(Mode::InHead);
                    let _ = self_closing;
                }
                _ => {
                    self.pop_head();
                    self.process(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
            },
            Token::EndTag { name } => match name.as_str() {
                "head" => self.pop_head(),
                "title" | "style" | "script" | "noscript" | "noframes" => {
                    self.pop_until(&[name.as_str()]);
                }
                "template" => {
                    self.pop_until(&["template"]);
                }
                "body" | "html" | "br" => {
                    self.pop_head();
                    self.process(Token::EndTag { name });
                }
                _ => {
                    self.diag(format!("stray end tag </{name}> in head ignored"));
                }
            },
            Token::Eof => {
                self.pop_head();
                self.process(Token::Eof);
            }
            Token::Doctype { .. } => self.diag("doctype in head ignored"),
            Token::Cdata { .. } => unreachable!(),
        }
    }

    fn pop_head(&mut self) {
        self.pop_until(&["head"]);
        self.mode = Mode::AfterHead;
    }

    fn after_head(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                if data.chars().all(|c| c.is_whitespace()) {
                    self.insert_text(&data);
                } else {
                    self.implied_body();
                    self.process(Token::Character(data));
                }
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if name == "body" => {
                let body = self.insert_element("body", &attributes);
                self.stack.push(body);
                self.mode = Mode::InBody;
                let _ = self_closing;
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if name == "frameset" => {
                // M182: frameset document — the frameset replaces
                // the (never created) body.
                self.push_element("frameset", &attributes);
                self.mode = Mode::InFrameset;
                let _ = self_closing;
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if name == "head" => {
                self.diag("<head> after head ignored");
                let _ = attributes;
                let _ = self_closing;
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if name == "html" => {
                self.in_body(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                });
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } if matches!(
                name.as_str(),
                "base" | "basefont" | "bgsound" | "link" | "meta" | "script" | "style"
                    | "template" | "title"
            ) =>
            {
                // Head elements after </head>: push <head> back on the
                // stack, process in head, then remove it again.
                let head_opt = {
                    let root = self.doc.root.borrow();
                    root.children
                        .iter()
                        .flat_map(|c| c.borrow().children.clone())
                        .find(|n| n.borrow().tag_eq_ignore_case("head"))
                };
                if let Some(head) = head_opt {
                    self.stack.push(head.clone());
                    let saved = self.mode;
                    self.mode = Mode::InHead;
                    self.in_head(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                    // in_head may have switched modes (text/template);
                    // only restore the saved mode when it did not.
                    if self.mode == Mode::InHead {
                        self.mode = saved;
                    }
                    self.remove_from_stack(&head);
                }
            }
            Token::Eof => {
                self.implied_body();
                self.process(Token::Eof);
            }
            other => {
                self.implied_body();
                self.process(other);
            }
        }
    }

    fn in_body(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                if !data.trim().is_empty() {
                    self.frameset_ok = false;
                }
                self.reconstruct_formatting();
                self.insert_text(&data);
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype in body ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => {
                let _ = self_closing;
                // M182 frameset-ok: most body content forbids a
                // later <frameset> from replacing the body.
                let keeps_frameset_ok = matches!(
                    name.as_str(),
                    "html" | "body" | "head" | "frameset" | "script" | "template"
                ) || (name == "input"
                    && attributes.iter().any(|(n, v)| {
                        n.eq_ignore_ascii_case("type")
                            && v.eq_ignore_ascii_case("hidden")
                    }));
                if !keeps_frameset_ok {
                    self.frameset_ok = false;
                }
                match name.as_str() {
                    "html" => {
                        if let Some(html) = self.html_element() {
                            self.merge_attributes(&html, &attributes);
                        }
                    }
                    "body" => {
                        if let Some(body) = self
                            .stack
                            .iter()
                            .find(|n| n.borrow().tag_eq_ignore_case("body"))
                            .cloned()
                        {
                            self.merge_attributes(&body, &attributes);
                        }
                    }
                    "head" => self.diag("head in body ignored"),
                    "frameset" => {
                        // M182 (§13.2.6.4.7): if frameset-ok, the
                        // frameset replaces the body element.
                        if !self.frameset_ok {
                            self.diag("frameset in body ignored (frameset-ok off)");
                        } else if let Some(body) = self
                            .stack
                            .iter()
                            .find(|n| n.borrow().tag_eq_ignore_case("body"))
                            .cloned()
                        {
                            if let Some(parent) = parent_node(&body) {
                                parent
                                    .borrow_mut()
                                    .children
                                    .retain(|c| !Rc::ptr_eq(c, &body));
                            }
                            self.stack.retain(|n| !Rc::ptr_eq(n, &body));
                            self.push_element("frameset", &attributes);
                            self.mode = Mode::InFrameset;
                        } else {
                            self.diag("frameset in body without body ignored");
                        }
                    }
                    "svg" | "math" => {
                        self.reconstruct_formatting();
                        let ns = if name == "svg" {
                            Namespace::Svg
                        } else {
                            Namespace::MathMl
                        };
                        let attrs = adjust_foreign_attrs(&attributes, ns.clone());
                        let tag = if ns == Namespace::Svg {
                            adjust_svg_tag_name(&name).to_string()
                        } else {
                            name.clone()
                        };
                        let el = self.insert_element_ns(&tag, &attrs, ns);
                        if !self_closing
                            && !is_void_element(&tag.to_ascii_lowercase())
                            && Self::is_inserted(&el)
                        {
                            self.stack.push(el);
                        }
                    }
                    "p" => {
                        self.close_p_if_open();
                        self.push_element("p", &attributes);
                    }
                    "li" => {
                        if self.has_in_scope(&["li"], Scope::ListItem) {
                            self.pop_until(&["li"]);
                        }
                        self.close_p_if_open();
                        self.push_element("li", &attributes);
                    }
                    "dt" | "dd" => {
                        if self.has_in_scope(&["dt", "dd"], Scope::ListItem) {
                            self.pop_until(&["dt", "dd"]);
                        }
                        self.close_p_if_open();
                        self.push_element(&name, &attributes);
                    }
                    "rb" | "rtc" => {
                        // Current spec: a ruby element in scope triggers
                        // implied end tags (which pop an open rb/rtc).
                        if self.has_in_scope(&["ruby"], Scope::Default) {
                            self.generate_implied_end_tags(&[]);
                        }
                        self.push_element(&name, &attributes);
                    }
                    "rt" | "rp" => {
                        if self.has_in_scope(&["ruby"], Scope::Default) {
                            self.generate_implied_end_tags(&["rtc"]);
                        }
                        self.push_element(&name, &attributes);
                    }
                    "option" => {
                        if self.has_in_scope(&["select"], Scope::Select) {
                            self.generate_implied_end_tags(&["optgroup"]);
                        } else if self
                            .stack
                            .last()
                            .map(|n| n.borrow().tag_eq_ignore_case("option"))
                            .unwrap_or(false)
                        {
                            self.stack.pop();
                        }
                        self.reconstruct_formatting();
                        self.push_element("option", &attributes);
                    }
                    "optgroup" => {
                        if self
                            .stack
                            .last()
                            .map(|n| n.borrow().tag_eq_ignore_case("option"))
                            .unwrap_or(false)
                        {
                            self.stack.pop();
                        }
                        if self
                            .stack
                            .last()
                            .map(|n| n.borrow().tag_eq_ignore_case("optgroup"))
                            .unwrap_or(false)
                        {
                            self.stack.pop();
                        }
                        self.reconstruct_formatting();
                        self.push_element("optgroup", &attributes);
                    }
                    "caption" | "col" | "colgroup" | "frame" | "tbody" | "td" | "tfoot"
                    | "th" | "thead" | "tr" => {
                        self.diag(format!("table structure <{name}> in body ignored"));
                    }
                    "table" => {
                        self.close_p_if_open();
                        self.push_element("table", &attributes);
                        self.push_formatting_marker();
                        self.mode = Mode::InTable;
                    }
                    "template" => {
                        self.push_element("template", &attributes);
                        self.enter_template_mode(Mode::InBody);
                    }
                    "select" => {
                        if self.has_in_scope(&["select"], Scope::Select) {
                            self.pop_until(&["select"]);
                        } else {
                            self.reconstruct_formatting();
                            self.push_element("select", &attributes);
                            self.mode = Mode::InSelect;
                        }
                    }
                    "a" => {
                        if let Some(existing) = self.last_active_formatting_with_tag("a") {
                            self.adoption_agency("a");
                            self.remove_from_active_formatting(&existing);
                            self.remove_from_stack(&existing);
                        }
                        self.reconstruct_formatting();
                        let el = self.insert_element("a", &attributes);
                        if Self::is_inserted(&el) {
                            self.stack.push(el.clone());
                            self.insert_formatting_element(el);
                        }
                    }
                    "nobr" => {
                        if self.has_in_scope(&["nobr"], Scope::Default) {
                            self.adoption_agency("nobr");
                            self.reconstruct_formatting();
                        }
                        self.reconstruct_formatting();
                        let el = self.insert_element("nobr", &attributes);
                        if Self::is_inserted(&el) {
                            self.stack.push(el.clone());
                            self.insert_formatting_element(el);
                        }
                    }
                    "button" => {
                        if self.has_in_scope(&["button"], Scope::Button) {
                            self.pop_until(&["button"]);
                        }
                        self.reconstruct_formatting();
                        self.push_element("button", &attributes);
                    }
                    "form" => {
                        if self.has_open("form") {
                            self.diag("nested <form> ignored");
                        } else {
                            self.push_element("form", &attributes);
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        self.close_p_if_open();
                        if self
                            .stack
                            .last()
                            .map(|n| {
                                let b = n.borrow();
                                b.tag_eq_ignore_case("h1")
                                    || b.tag_eq_ignore_case("h2")
                                    || b.tag_eq_ignore_case("h3")
                                    || b.tag_eq_ignore_case("h4")
                                    || b.tag_eq_ignore_case("h5")
                                    || b.tag_eq_ignore_case("h6")
                            })
                            .unwrap_or(false)
                        {
                            self.stack.pop();
                        }
                        self.push_element(&name, &attributes);
                    }
                    "pre" | "listing" => {
                        self.close_p_if_open();
                        self.push_element(&name, &attributes);
                        self.skip_newline_once = true;
                    }
                    "plaintext" => {
                        self.close_p_if_open();
                        self.push_element("plaintext", &attributes);
                        self.pending_raw_text = Some("plaintext".to_string());
                    }
                    "xmp" => {
                        self.close_p_if_open();
                        self.push_element("xmp", &attributes);
                        self.enter_text_mode(Mode::InBody);
                    }
                    "iframe" | "noembed" | "noframes" => {
                        self.push_element(&name, &attributes);
                        self.enter_text_mode(Mode::InBody);
                    }
                    "textarea" | "script" | "style" | "title" => {
                        self.push_element(&name, &attributes);
                        self.enter_text_mode(Mode::InBody);
                    }
                    _ if is_void_element(&name) => {
                        self.reconstruct_formatting();
                        self.insert_element(&name, &attributes);
                    }
                    _ if is_block_close_p_tag(&name) => {
                        self.close_p_if_open();
                        self.push_element(&name, &attributes);
                    }
                    _ if is_formatting_element(&name) => {
                        self.reconstruct_formatting();
                        let el = self.insert_element(&name, &attributes);
                        if Self::is_inserted(&el) {
                            self.stack.push(el.clone());
                            self.insert_formatting_element(el);
                        }
                    }
                    _ => {
                        self.reconstruct_formatting();
                        self.push_element(&name, &attributes);
                    }
                }
            }
            Token::EndTag { name } => match name.as_str() {
                "body" | "html" => {
                    self.pop_until(&["body"]);
                    self.mode = Mode::AfterBody;
                }
                "p" => {
                    if self.has_in_scope(&["p"], Scope::Button) {
                        self.pop_until(&["p"]);
                    } else {
                        self.insert_element("p", &[]);
                    }
                }
                "br" => {
                    self.insert_element("br", &[]);
                }
                _ if is_formatting_element(&name) => {
                    self.adoption_agency(&name);
                }
                "li" => {
                    if self.has_in_scope(&["li"], Scope::ListItem) {
                        self.pop_until(&["li"]);
                    }
                }
                "dd" | "dt" => {
                    if self.has_in_scope(&["dd", "dt"], Scope::ListItem) {
                        self.pop_until(&["dd", "dt"]);
                    }
                }
                "rb" | "rt" | "rtc" | "rp" => {
                    if self.has_in_scope(&[name.as_str()], Scope::Default) {
                        self.generate_implied_end_tags(&[]);
                        self.pop_until(&[name.as_str()]);
                    }
                }
                "address" | "article" | "aside" | "blockquote" | "button" | "center"
                | "details" | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption"
                | "figure" | "footer" | "header" | "hgroup" | "listing" | "main" | "menu"
                | "nav" | "ol" | "pre" | "section" | "select" | "summary" | "ul" => {
                    if self.has_in_scope(&[name.as_str()], Scope::Default) {
                        self.pop_until(&[name.as_str()]);
                    } else {
                        self.diag(format!("stray end tag </{name}> ignored"));
                    }
                }
                "form" => {
                    if self.has_open("form") {
                        self.pop_until(&["form"]);
                    }
                }
                "template" => {
                    if self.has_in_scope(&["template"], Scope::Default) {
                        self.pop_until(&["template"]);
                        self.reset_insertion_mode();
                    }
                }
                _ => {
                    // Any other end tag: pop until it only when it is
                    // in scope (WHATWG "any other end tag" rule).
                    if self.has_in_scope(&[name.as_str()], Scope::Default) {
                        self.pop_until(&[name.as_str()]);
                    } else {
                        self.diag(format!("stray end tag </{name}> ignored"));
                    }
                }
            },
            Token::Eof => {
                self.stack.clear();
                self.mode = Mode::AfterBody;
            }
            Token::Cdata { .. } => unreachable!(),
        }
    }

    fn in_table(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                // "In table text": non-whitespace characters are
                // foster-parented, and the active formatting elements
                // are reconstructed first (so a foster-parented `<a>`
                // is cloned for the text, per the corpus).
                if !data.trim().is_empty() {
                    self.reconstruct_formatting();
                }
                self.insert_text(&data);
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype in table ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "caption" => {
                    self.clear_stack_to_context(&["html", "table", "template"]);
                    self.push_element("caption", &attributes);
                    self.push_formatting_marker();
                    self.mode = Mode::InCaption;
                }
                "colgroup" => {
                    self.clear_stack_to_context(&["html", "table", "template"]);
                    self.push_element("colgroup", &attributes);
                    self.mode = Mode::InColumnGroup;
                }
                "col" => {
                    // M182: implied colgroup, then reprocess in
                    // column group so the col lands inside it
                    // (M157 finding).
                    self.clear_stack_to_context(&["html", "table", "template"]);
                    self.push_element("colgroup", &[]);
                    self.mode = Mode::InColumnGroup;
                    self.process(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                "tbody" | "thead" | "tfoot" => {
                    self.clear_stack_to_context(&["html", "table", "template"]);
                    self.push_element(&name, &attributes);
                    self.mode = Mode::InTableBody;
                }
                "td" | "th" | "tr" => {
                    self.clear_stack_to_context(&["html", "table", "template"]);
                    let tbody = self.insert_element("tbody", &[]);
                    if Self::is_inserted(&tbody) {
                        self.stack.push(tbody);
                    }
                    self.mode = Mode::InTableBody;
                    self.process(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                "table" => {
                    if self.has_in_scope(&["table"], Scope::Table) {
                        self.pop_until(&["table"]);
                        self.clear_formatting_to_marker();
                        // WHATWG "in table" `table` start tag: pop, then
                        // reset the insertion mode appropriately, then
                        // reprocess. A hard InBody here would strand a
                        // following row when the popped table was nested
                        // in a cell (M156).
                        self.reset_insertion_mode();
                        self.process(Token::StartTag {
                            name,
                            attributes,
                            self_closing,
                        });
                    } else {
                        self.diag("nested <table> without table in scope ignored");
                    }
                }
                "style" | "script" => {
                    self.push_element(&name, &attributes);
                    self.enter_text_mode(Mode::InTable);
                }
                "template" => {
                    self.push_element(&name, &attributes);
                    self.enter_template_mode(Mode::InTable);
                }
                "input" => {
                    let is_hidden = attributes.iter().any(|(n, v)| {
                        n.eq_ignore_ascii_case("type") && v.eq_ignore_ascii_case("hidden")
                    });
                    if is_hidden {
                        self.insert_element("input", &attributes);
                    } else {
                        self.in_body(Token::StartTag {
                            name,
                            attributes,
                            self_closing,
                        });
                    }
                }
                "form" => self.diag("<form> in table ignored"),
                _ => {
                    self.in_body(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
            },
            Token::EndTag { name } => match name.as_str() {
                "table" => {
                    if self.has_in_scope(&["table"], Scope::Table) {
                        self.pop_until(&["table"]);
                        self.clear_formatting_to_marker();
                        // WHATWG "in table" `</table>`: pop, then reset
                        // the insertion mode appropriately (the token is
                        // consumed — no reprocess). A hard InBody here
                        // dropped the row after a nested-table cell
                        // (M156): the reset lands in InCell when the
                        // popped table was nested in a cell.
                        self.reset_insertion_mode();
                    }
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "tfoot"
                | "thead" | "tr" | "td" | "th" => {}
                _ => {
                    self.in_body(Token::EndTag { name });
                }
            },
            Token::Eof => self.in_body(Token::Eof),
            Token::Cdata { .. } => unreachable!(),
        }
    }

    fn in_table_body(&mut self, token: Token) {
        match token {
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "tr" => {
                    self.clear_stack_to_context(&["html", "tbody", "thead", "tfoot", "template"]);
                    self.push_element("tr", &attributes);
                    self.mode = Mode::InRow;
                }
                "td" | "th" => {
                    self.clear_stack_to_context(&["html", "tbody", "thead", "tfoot", "template"]);
                    let tr = self.insert_element("tr", &[]);
                    if Self::is_inserted(&tr) {
                        self.stack.push(tr);
                    }
                    self.mode = Mode::InRow;
                    self.process(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                "caption" | "col" | "colgroup" | "tbody" | "thead" | "tfoot" => {
                    self.clear_stack_to_context(&["html", "tbody", "thead", "tfoot", "template"]);
                    self.mode = Mode::InTable;
                    self.process(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
                _ => self.in_table(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                }),
            },
            Token::EndTag { name } => match name.as_str() {
                "tbody" | "thead" | "tfoot" => {
                    if self.has_in_scope(&[name.as_str()], Scope::Table) {
                        self.clear_stack_to_context(&[
                            "html", "tbody", "thead", "tfoot", "template",
                        ]);
                        self.mode = Mode::InTable;
                    }
                }
                // `</table>` is NOT ignored here: it falls through to
                // `in_table`, which closes the table. Only `tr`/`td`/`th`
                // end tags are ignored in table-body mode.
                "tr" | "td" | "th" => {}
                _ => self.in_table(Token::EndTag { name }),
            },
            Token::Eof => self.in_table(Token::Eof),
            other => self.in_table(other),
        }
    }

    fn in_row(&mut self, token: Token) {
        match token {
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "td" | "th" => {
                    self.clear_stack_to_context(&["html", "tr", "template"]);
                    self.push_element(&name, &attributes);
                    self.push_formatting_marker();
                    self.mode = Mode::InCell;
                }
                "caption" | "col" | "colgroup" | "tbody" | "thead" | "tfoot" | "tr" => {
                    if self.has_in_scope(&["tr"], Scope::Table) {
                        self.pop_until(&["tr"]);
                        self.mode = Mode::InTableBody;
                        self.process(Token::StartTag {
                            name,
                            attributes,
                            self_closing,
                        });
                    }
                }
                _ => self.in_table(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                }),
            },
            Token::EndTag { name } => match name.as_str() {
                "tr" => {
                    if self.has_in_scope(&["tr"], Scope::Table) {
                        self.pop_until(&["tr"]);
                        self.mode = Mode::InTableBody;
                    }
                }
                "tbody" | "thead" | "tfoot" => {
                    if self.has_in_scope(&[name.as_str()], Scope::Table)
                        && self.has_in_scope(&["tr"], Scope::Table)
                    {
                        self.pop_until(&["tr"]);
                        self.mode = Mode::InTableBody;
                        self.process(Token::EndTag { name });
                    }
                }
                "table" => {
                    if self.has_in_scope(&["tr"], Scope::Table) {
                        self.pop_until(&["tr"]);
                        self.mode = Mode::InTableBody;
                        self.process(Token::EndTag { name });
                    }
                }
                "td" | "th" => {}
                _ => self.in_table(Token::EndTag { name }),
            },
            Token::Eof => self.in_table(Token::Eof),
            other => self.in_table(other),
        }
    }

    fn close_cell(&mut self) {
        if self.has_in_scope(&["td", "th"], Scope::Table) {
            self.pop_until(&["td", "th"]);
            self.clear_formatting_to_marker();
            self.mode = Mode::InRow;
        }
    }

    fn in_cell(&mut self, token: Token) {
        match token {
            Token::EndTag { name } if name == "td" || name == "th" => {
                if self.has_in_scope(&[name.as_str()], Scope::Table) {
                    self.pop_until(&[name.as_str()]);
                    self.clear_formatting_to_marker();
                    self.mode = Mode::InRow;
                }
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => {
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th"
                        | "thead" | "tr"
                ) {
                    if self.has_in_scope(&["td", "th"], Scope::Table) {
                        self.close_cell();
                        self.process(Token::StartTag {
                            name,
                            attributes,
                            self_closing,
                        });
                        return;
                    }
                }
                self.in_body(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                });
            }
            Token::EndTag { name } => match name.as_str() {
                "table" | "tbody" | "thead" | "tfoot" | "tr" => {
                    if self.has_in_scope(&["td", "th"], Scope::Table) {
                        self.close_cell();
                        self.process(Token::EndTag { name });
                    } else {
                        // No cell open (e.g. it was popped by a stray
                        // </template>): hand the token to the row mode
                        // directly instead of reprocessing in place,
                        // which would loop forever.
                        self.in_row(Token::EndTag { name });
                    }
                }
                "body" | "caption" | "col" | "colgroup" | "html" => {}
                _ => self.in_body(Token::EndTag { name }),
            },
            Token::Eof => self.in_body(Token::Eof),
            other => self.in_body(other),
        }
    }

    fn in_caption(&mut self, token: Token) {
        match token {
            Token::EndTag { name } if name == "caption" => {
                if self.has_in_scope(&["caption"], Scope::Table) {
                    self.pop_until(&["caption"]);
                    self.clear_formatting_to_marker();
                    self.mode = Mode::InTable;
                }
            }
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => {
                if is_table_structure_tag(&name) {
                    if self.has_in_scope(&["caption"], Scope::Table) {
                        self.pop_until(&["caption"]);
                        self.clear_formatting_to_marker();
                        self.mode = Mode::InTable;
                        self.process(Token::StartTag {
                            name,
                            attributes,
                            self_closing,
                        });
                        return;
                    }
                }
                self.in_body(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                });
            }
            Token::EndTag { name } => match name.as_str() {
                "table" | "tbody" | "thead" | "tfoot" | "tr" => {
                    if self.has_in_scope(&["caption"], Scope::Table) {
                        self.pop_until(&["caption"]);
                        self.clear_formatting_to_marker();
                        self.mode = Mode::InTable;
                        self.process(Token::EndTag { name });
                    }
                }
                "body" | "col" | "colgroup" | "html" | "td" | "th" => {}
                _ => self.in_body(Token::EndTag { name }),
            },
            Token::Eof => self.in_body(Token::Eof),
            other => self.in_body(other),
        }
    }

    fn in_select(&mut self, token: Token) {
        match token {
            Token::Character(data) => self.insert_text(&data),
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype in select ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "option" => {
                    if self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("option"))
                        .unwrap_or(false)
                    {
                        self.stack.pop();
                    }
                    self.push_element("option", &attributes);
                    let _ = self_closing;
                }
                "optgroup" => {
                    if self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("option"))
                        .unwrap_or(false)
                    {
                        self.stack.pop();
                    }
                    if self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("optgroup"))
                        .unwrap_or(false)
                    {
                        self.stack.pop();
                    }
                    self.push_element("optgroup", &attributes);
                }
                "select" => {
                    if self.has_in_scope(&["select"], Scope::Select) {
                        self.pop_until(&["select"]);
                        self.reset_insertion_mode();
                    }
                }
                "input" | "keygen" | "textarea" => {
                    if self.has_in_scope(&["select"], Scope::Select) {
                        self.pop_until(&["select"]);
                        self.reset_insertion_mode();
                        self.process(Token::StartTag {
                            name,
                            attributes,
                            self_closing,
                        });
                    }
                }
                // A200-H37: script content is raw text and its end
                // tag must pop it (via Text mode) instead of leaving
                // it open to swallow following <option>s.
                "script" => {
                    self.push_element(&name, &attributes);
                    self.enter_text_mode(Mode::InSelect);
                }
                "template" => {
                    self.push_element(&name, &attributes);
                    self.enter_template_mode(Mode::InSelect);
                }
                _ => {}
            },
            Token::EndTag { name } => match name.as_str() {
                "optgroup" => {
                    if self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("option"))
                        .unwrap_or(false)
                    {
                        let parent_is_optgroup = self.stack.len() >= 2
                            && self.stack[self.stack.len() - 2]
                                .borrow()
                                .tag_eq_ignore_case("optgroup");
                        if parent_is_optgroup {
                            self.stack.pop();
                        }
                    }
                    if self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("optgroup"))
                        .unwrap_or(false)
                    {
                        self.stack.pop();
                    }
                }
                "option" => {
                    if self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("option"))
                        .unwrap_or(false)
                    {
                        self.stack.pop();
                    }
                }
                "select" => {
                    if self.has_in_scope(&["select"], Scope::Select) {
                        self.pop_until(&["select"]);
                        self.reset_insertion_mode();
                    }
                }
                "template" => {
                    if self.has_open("template") {
                        self.pop_until(&["template"]);
                    }
                }
                _ => {}
            },
            Token::Eof => self.in_body(Token::Eof),
            Token::Cdata { .. } => unreachable!(),
        }
    }

    /// "In column group" (M182, §13.2.6.4.12).
    fn in_column_group(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                // Whitespace stays in the colgroup; the first
                // non-whitespace pops it and reprocesses in
                // table (foster parenting then applies).
                let ws_len = data
                    .char_indices()
                    .find(|(_, c)| !c.is_whitespace())
                    .map(|(i, _)| i)
                    .unwrap_or(data.len());
                if ws_len > 0 {
                    self.insert_text(&data[..ws_len]);
                }
                if ws_len < data.len() {
                    self.pop_colgroup();
                    self.process(Token::Character(data[ws_len..].to_string()));
                }
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype in column group ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "html" => self.in_body(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                }),
                "col" => {
                    self.insert_element("col", &attributes);
                }
                "template" => {
                    self.push_element("template", &attributes);
                    self.enter_template_mode(Mode::InColumnGroup);
                }
                _ => {
                    self.pop_colgroup();
                    self.process(Token::StartTag {
                        name,
                        attributes,
                        self_closing,
                    });
                }
            },
            Token::EndTag { name } => match name.as_str() {
                "colgroup" => {
                    if self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("colgroup"))
                        .unwrap_or(false)
                    {
                        self.stack.pop();
                        self.mode = Mode::InTable;
                    }
                }
                "col" => {}
                "template" => {
                    if self.has_open("template") {
                        self.pop_until(&["template"]);
                        self.reset_insertion_mode();
                    }
                }
                _ => {
                    self.pop_colgroup();
                    self.process(Token::EndTag { name });
                }
            },
            Token::Eof => self.in_body(Token::Eof),
            Token::Cdata { .. } => unreachable!(),
        }
    }

    fn pop_colgroup(&mut self) {
        if self
            .stack
            .last()
            .map(|n| n.borrow().tag_eq_ignore_case("colgroup"))
            .unwrap_or(false)
        {
            self.stack.pop();
        }
        self.mode = Mode::InTable;
    }

    /// "In frameset" (M182, §13.2.6.4.18).
    fn in_frameset(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                // Only whitespace characters survive.
                let ws: String = data.chars().filter(|c| c.is_whitespace()).collect();
                if !ws.is_empty() {
                    self.insert_text(&ws);
                }
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype in frameset ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "html" => self.in_body(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                }),
                "frameset" => self.push_element("frameset", &attributes),
                "frame" => {
                    self.insert_element("frame", &attributes);
                }
                "noframes" => {
                    self.push_element("noframes", &attributes);
                    self.enter_text_mode(Mode::InFrameset);
                }
                _ => self.diag(format!("<{name}> in frameset ignored")),
            },
            Token::EndTag { name } => {
                if name == "frameset" {
                    let current_is_html = self
                        .stack
                        .last()
                        .map(|n| n.borrow().tag_eq_ignore_case("html"))
                        .unwrap_or(true);
                    if !current_is_html {
                        self.stack.pop();
                        let now_frameset = self
                            .stack
                            .last()
                            .map(|n| n.borrow().tag_eq_ignore_case("frameset"))
                            .unwrap_or(false);
                        if !now_frameset {
                            self.mode = Mode::AfterFrameset;
                        }
                    }
                } else {
                    self.diag(format!("stray end tag </{name}> in frameset ignored"));
                }
            }
            Token::Eof => {
                self.stack.clear();
                self.mode = Mode::AfterFrameset;
            }
            Token::Cdata { .. } => unreachable!(),
        }
    }

    /// "After frameset" (M182, §13.2.6.4.19).
    fn after_frameset(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                let ws: String = data.chars().filter(|c| c.is_whitespace()).collect();
                if !ws.is_empty() {
                    self.insert_text(&ws);
                }
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::Doctype { .. } => self.diag("doctype after frameset ignored"),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => match name.as_str() {
                "html" => self.in_body(Token::StartTag {
                    name,
                    attributes,
                    self_closing,
                }),
                "noframes" => {
                    self.push_element("noframes", &attributes);
                    self.enter_text_mode(Mode::AfterFrameset);
                }
                _ => self.diag(format!("<{name}> after frameset ignored")),
            },
            Token::EndTag { name } => {
                self.diag(format!("stray end tag </{name}> after frameset ignored"))
            }
            Token::Eof => {}
            Token::Cdata { .. } => unreachable!(),
        }
    }

    fn after_body(&mut self, token: Token) {
        match token {
            Token::Character(data) => {
                if data.chars().all(|c| c.is_whitespace()) {
                    self.insert_text(&data);
                } else {
                    self.mode = Mode::InBody;
                    self.process(Token::Character(data));
                }
            }
            Token::Comment(data) => self.insert_comment(&data),
            Token::StartTag { name, attributes, .. } if name == "html" => {
                if let Some(html) = self.html_element() {
                    self.merge_attributes(&html, &attributes);
                }
            }
            Token::Eof => {}
            Token::Doctype { .. } => self.diag("doctype after body ignored"),
            Token::Cdata { .. } => unreachable!(),
            other => {
                self.mode = Mode::InBody;
                self.process(other);
            }
        }
    }
}

/// Parse a full HTML document.
pub fn parse_document(input: &str) -> ParseOutput {
    let mut builder = TreeBuilder::new();
    builder.run(&mut Tokenizer::new(input), true);
    // No doctype at all → quirks mode (spec §13.2.5.4.1 / §12.1.2).
    if !builder.saw_doctype {
        builder.doc.quirks_mode = true;
    }
    // M243: stamp quirks on the root node too, so the JS
    // `compatMode` accessor (which only sees the node) is
    // honest for the main and DOMParser documents alike.
    builder.doc.root.borrow_mut().quirks_mode = builder.doc.quirks_mode;
    // Declarative shadow DOM (M180): post-parse transform.
    attach_declarative_shadow_roots(&builder.doc.root);
    ParseOutput {
        document: builder.doc,
        diagnostics: builder.diagnostics,
    }
}

/// Parse a context string from a WPT `.dat` `#document-fragment` line:
/// either a plain tag (`td`, `div`) or a namespace + tag (`svg path`,
/// `math ms`). SVG tag names are adjusted (e.g. `foreignObject`).
fn parse_context_spec(context: &str) -> (Namespace, String) {
    let parts: Vec<&str> = context.split_whitespace().collect();
    match parts.as_slice() {
        ["svg", tag] => (Namespace::Svg, adjust_svg_tag_name(tag).to_string()),
        ["math", tag] => (Namespace::MathMl, tag.to_string()),
        [tag] => (Namespace::Html, tag.to_string()),
        _ => (Namespace::Html, context.to_string()),
    }
}

/// Parse an HTML fragment in the given context; returns the context
/// element's children (the fragment result).
pub fn parse_fragment(input: &str, context: &str) -> Vec<NodeRef> {
    let mut builder = TreeBuilder::new();
    let (ns, tag) = parse_context_spec(context);
    let context_el = if ns == Namespace::Html {
        Node::element(&tag)
    } else {
        Node::element_ns(&tag, ns.clone())
    };
    if append_child(&builder.doc.root, context_el.clone()).is_err() {
        return Vec::new();
    }
    builder.fragment_context = Some(context_el.clone());
    // Spec §13.4: the stack starts with an `html` element under the
    // context element, so operations that clear the stack past the
    // context (e.g. table modes) land in the html element instead of
    // inside the fragment — the fragment result is only the context
    // element's children.
    let html_el = Node::element("html");
    if append_child(&builder.doc.root, html_el.clone()).is_err() {
        return Vec::new();
    }
    builder.fragment_root = Some(html_el.clone());
    builder.stack.push(html_el);
    builder.stack.push(context_el.clone());
    // Reset the insertion mode appropriately (§13.4 fragment algorithm).
    builder.mode = match tag.as_str() {
        "td" | "th" => Mode::InCell,
        "tr" => Mode::InRow,
        "tbody" | "thead" | "tfoot" => Mode::InTableBody,
        "caption" => Mode::InCaption,
        "colgroup" => Mode::InColumnGroup,
        "table" => Mode::InTable,
        "frameset" => Mode::InFrameset,
        "select" => Mode::InSelect,
        "head" => Mode::InHead,
        "html" => Mode::BeforeHead,
        _ => Mode::InBody,
    };
    let mut tokenizer = Tokenizer::new(input);
    // A200-H36 / §13.4: fragment context sets the initial tokenizer
    // state — title/textarea RCDATA, script/style/xmp/iframe/
    // noembed/noframes raw text, plaintext plaintext — so e.g.
    // `script.innerHTML = "a<b>"` and `title.innerHTML = "a<b>&amp;"`
    // are character data, not markup. Foreign contexts (svg title)
    // stay markup. (`noscript` stays markup: scripting disabled.)
    if ns == Namespace::Html {
        let lower = tag.to_ascii_lowercase();
        if lower == "plaintext"
            || crate::tokenizer::is_raw_text_element(&lower)
            || crate::tokenizer::is_rcdata_element(&lower)
        {
            tokenizer.consume_raw_text_for(&lower);
        }
    }
    builder.run(&mut tokenizer, false);
    // Declarative shadow DOM (M180) for hosts INSIDE the
    // fragment; a top-level template's host is the real
    // innerHTML target, handled by the setter after append.
    let children = context_el.borrow().children.clone();
    for child in &children {
        attach_declarative_shadow_roots(child);
    }
    children
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::{outer_html, text_content};

    fn parse(input: &str) -> ParseOutput {
        parse_document(input)
    }

    #[test]
    fn implied_structure_and_title() {
        let out = parse("<!DOCTYPE html><title>T</title><p>hi");
        assert!(!out.document.quirks_mode);
        assert_eq!(out.document.title(), "T");
        assert!(outer_html(&out.document.root).contains("<p>hi</p>"));
    }

    #[test]
    fn no_doctype_means_quirks() {
        assert!(parse("<p>x").document.quirks_mode);
        assert!(!parse("<!DOCTYPE html><p>x").document.quirks_mode);
    }

    #[test]
    fn malformed_recovers() {
        let out = parse("<div><p>one<p>two<b>bold<i>both</b>italic</i></div></span>stray");
        let html = outer_html(&out.document.root);
        assert!(html.contains("one"));
        assert!(html.contains("two"));
        assert!(html.contains("bold"));
        assert!(!out.diagnostics.is_empty());
    }

    #[test]
    fn void_and_raw_text() {
        let out = parse("<p>a<br>b</p><script>if (a < b) {}</script>");
        let html = outer_html(&out.document.root);
        assert!(html.contains("<br>"));
        // The serializer does not escape `<` inside raw-text elements.
        assert!(html.contains("<script>if (a < b) {}</script>"));
    }

    #[test]
    fn table_cells_autoclose() {
        let out = parse("<table><tr><td>A<td>B<tr><td>C</table>");
        let html = outer_html(&out.document.root);
        assert!(html.contains("<td>A</td>"));
        assert!(html.contains("<td>B</td>"));
        assert!(html.contains("<td>C</td>"));
    }

    #[test]
    fn foster_parenting_moves_text_before_table() {
        let out = parse("<table><p>foo</table>");
        let html = outer_html(&out.document.root);
        let p = html.find("<p>foo</p>").expect("fostered <p> present");
        let table = html.find("<table>").expect("table present");
        assert!(p < table, "fostered content must precede the table: {html}");
    }

    /// Direct element children of `node` with the given tag.
    fn element_children(node: &NodeRef, tag: &str) -> Vec<NodeRef> {
        node.borrow()
            .children
            .iter()
            .filter(|c| c.borrow().tag_name() == Some(tag))
            .cloned()
            .collect()
    }

    /// Rows of a table (via its single implied/explicit tbody).
    fn table_rows(table: &NodeRef) -> Vec<NodeRef> {
        let tbodies = element_children(table, "tbody");
        assert_eq!(tbodies.len(), 1, "expected one tbody");
        element_children(&tbodies[0], "tr")
    }

    /// M156: a nested table inside a mid-table cell must not eat the
    /// following row. The inner `</table>` resets the insertion mode
    /// to "in cell" (not "in body"), so the outer `</td>`/`</tr>`
    /// and the next `<tr>` land in the outer table. (Note: the
    /// fixture has THREE outer rows — o1, the inner-table row, and
    /// "second". The plan's §3.1 "length = 2, rows[1] = second"
    /// miscounts: the inner-table row stays in the tree, popped
    /// from the stack but never detached; see eval §4.2.)
    #[test]
    fn nested_table_mid_row_keeps_following_row() {
        let out = parse("<table id=\"t\"><tr><td>o1</td></tr><tr><td><table id=\"inner\"><tr><td>inner</td></tr></table></td></tr><tr><td>second</td></tr></table>");
        let tables = out.document.get_elements_by_tag_name("table");
        assert_eq!(tables.len(), 2, "outer + inner table");
        let rows = table_rows(&tables[0]);
        assert_eq!(rows.len(), 3, "outer rows: {}", outer_html(&out.document.root));
        let cells = element_children(&rows[2], "td");
        assert_eq!(cells.len(), 1);
        assert_eq!(text_content(&cells[0]), "second");
        assert_eq!(table_rows(&tables[1]).len(), 1, "inner rows");
        assert_eq!(text_content(&tables[1]), "inner");
        // No foster-parented "second" before the table.
        let html = outer_html(&out.document.root);
        let body = html.find("<body>").expect("body present");
        let table = html.find("<table").expect("table present");
        assert!(
            !html[body..table].contains("second"),
            "text foster-parented before the table: {html}"
        );
    }

    /// M156: the M154 fixture shape — nested table in the LAST outer
    /// row — keeps parsing (regression pin for the M154 workaround).
    #[test]
    fn nested_table_last_row_still_parses() {
        let out = parse("<table id=\"t\"><tr><td>o1</td></tr><tr><td><table id=\"inner\"><tr><td>inner</td></tr></table></td></tr></table>");
        let tables = out.document.get_elements_by_tag_name("table");
        assert_eq!(tables.len(), 2, "outer + inner table");
        assert_eq!(table_rows(&tables[0]).len(), 2, "outer rows");
        assert_eq!(table_rows(&tables[1]).len(), 1, "inner rows");
        assert_eq!(text_content(&tables[1]), "inner");
    }

    /// M156: nested table in the FIRST outer row.
    #[test]
    fn nested_table_first_row_keeps_following_row() {
        let out = parse("<table id=\"t\"><tr><td><table id=\"inner\"><tr><td>inner</td></tr></table></td></tr><tr><td>second</td></tr></table>");
        let tables = out.document.get_elements_by_tag_name("table");
        assert_eq!(tables.len(), 2, "outer + inner table");
        let rows = table_rows(&tables[0]);
        assert_eq!(rows.len(), 2, "outer rows: {}", outer_html(&out.document.root));
        let cells = element_children(&rows[1], "td");
        assert_eq!(cells.len(), 1);
        assert_eq!(text_content(&cells[0]), "second");
    }

    /// M156: a top-level `</table>` resets to "in body", so the
    /// following `<p>` is a body child after the table.
    #[test]
    fn top_level_table_close_returns_to_body() {
        let out = parse("<table><tr><td>x</td></tr></table><p>after</p>");
        let html = outer_html(&out.document.root);
        let table_end = html.find("</table>").expect("table close");
        let p = html.find("<p>after</p>").expect("p after table");
        assert!(table_end < p, "<p> must follow the table: {html}");
        assert_eq!(out.document.get_elements_by_tag_name("tr").len(), 1);
    }

    /// M156: a stray `<table>` start tag in table context closes the
    /// current table (WHATWG "in table" start-tag rule) and its row
    /// parses as a new top-level table's row.
    #[test]
    fn nested_table_start_tag_closes_current_table() {
        let out = parse("<table><tr><td>a</td></tr><table><tr><td>b</td></tr></table>");
        let tables = out.document.get_elements_by_tag_name("table");
        assert_eq!(tables.len(), 2, "two top-level tables: {}", outer_html(&out.document.root));
        assert_eq!(table_rows(&tables[0]).len(), 1, "first table rows");
        assert_eq!(text_content(&tables[0]), "a");
        assert_eq!(table_rows(&tables[1]).len(), 1, "second table rows");
        assert_eq!(text_content(&tables[1]), "b");
    }

    /// M156: fragment with a `table` context — a stray `<table>`
    /// start tag closes the context table (WHATWG "in table"
    /// start-tag rule: pop, reset, reprocess). The reset lands back
    /// in "in table" (the fragment substitution: the context element
    /// stands in for the popped table), so the reprocessed token is
    /// ignored — no nested table is created — and the row lands in
    /// the context table itself. (Note: this pins the fragment
    /// rule, not the reset — scope checks never see the context
    /// element, so the arm's guard is false here either way; the
    /// reset itself is pinned by
    /// `nested_table_start_tag_resets_to_in_table` below.)
    #[test]
    fn fragment_table_context_stray_table_start_tag() {
        let nodes = parse_fragment("<table><tr><td>b</td></tr></table>", "table");
        assert_eq!(nodes.len(), 1, "one tbody child, no nested table");
        assert_eq!(nodes[0].borrow().tag_name(), Some("tbody"));
        let rows = element_children(&nodes[0], "tr");
        assert_eq!(rows.len(), 1);
        let cells = element_children(&rows[0], "td");
        assert_eq!(cells.len(), 1);
        assert_eq!(text_content(&cells[0]), "b");
    }

    /// M156: the start-tag arm's reset, pinned. A text-mode element
    /// (`<title>`) inside a table leaves the mode in "in body" with
    /// the table still on the stack, so the next `<table>` is pushed
    /// directly under it; a further `<table>` start tag then pops
    /// the inner table and the reset lands in "in table" — the
    /// reprocessed token pops the OUTER table too, and the third
    /// table becomes a top-level sibling. With the old hard `InBody`
    /// the third table stays nested inside the outer table.
    #[test]
    fn nested_table_start_tag_resets_to_in_table() {
        let out = parse("<table id=\"outer\"><title>x</title><table id=\"mid\"><table id=\"third\"><tr><td>b</td></tr></table>");
        let tables = out.document.get_elements_by_tag_name("table");
        assert_eq!(tables.len(), 3, "outer + mid + third: {}", outer_html(&out.document.root));
        let bodies = out.document.get_elements_by_tag_name("body");
        assert_eq!(bodies.len(), 1);
        let body_tables = element_children(&bodies[0], "table");
        assert_eq!(body_tables.len(), 2, "outer + third at body level: {}", outer_html(&out.document.root));
        assert_eq!(body_tables[0].borrow().get_attribute("id").as_deref(), Some("outer"));
        assert_eq!(body_tables[1].borrow().get_attribute("id").as_deref(), Some("third"));
        // `mid` stays nested inside `outer` (popped, never detached).
        let outer_tables = element_children(&body_tables[0], "table");
        assert_eq!(outer_tables.len(), 1);
        assert_eq!(outer_tables[0].borrow().get_attribute("id").as_deref(), Some("mid"));
        assert_eq!(table_rows(&body_tables[1]).len(), 1, "third table rows");
        assert_eq!(text_content(&body_tables[1]), "b");
    }

    #[test]
    fn nested_form_ignored() {
        let out = parse("<form><form><input></form></form>");
        assert_eq!(out.document.get_elements_by_tag_name("form").len(), 1);
    }

    #[test]
    fn adoption_agency_a_crosses_p() {
        // `<a><p></a></p>`: the <a> is cloned so the <p> ends up inside
        // the second <a>; there must be exactly two <a> elements.
        let out = parse("<a><p></a></p>");
        assert_eq!(out.document.get_elements_by_tag_name("a").len(), 2);
        let html = outer_html(&out.document.root);
        assert!(html.contains("<p><a></a></p>") || html.contains("<a><p>"),
            "unexpected tree: {html}");
    }

    #[test]
    fn adoption_agency_b_i_nesting() {
        let out = parse("<b>1<i>2</b>3</i>4");
        let html = outer_html(&out.document.root);
        // "3" must be inside an <i> (cloned by AAA), "4" outside.
        assert!(html.contains("<i>2</i>") || html.contains("<i>3</i>"),
            "AAA did not clone <i>: {html}");
        assert!(text_content(&out.document.root).contains("1234"));
    }

    #[test]
    fn svg_basic_and_breakout() {
        let out = parse("<svg><circle r=\"1\"></circle><div>hi</div></svg>");
        let divs = out.document.get_elements_by_tag_name("div");
        assert_eq!(divs.len(), 1);
        // The breakout <div> is HTML-namespaced, not a child of <svg>.
        assert_eq!(divs[0].borrow().namespace(), Some(Namespace::Html));
        let svgs = out.document.get_elements_by_tag_name("svg");
        assert_eq!(svgs.len(), 1);
        assert_eq!(
            svgs[0].borrow().namespace(),
            Some(Namespace::Svg),
            "svg element must carry the SVG namespace"
        );
    }

    #[test]
    fn svg_foreign_object_integration_point() {
        let out = parse("<svg><foreignObject><div>hi</div></foreignObject></svg>");
        let divs = out.document.get_elements_by_tag_name("div");
        assert_eq!(divs.len(), 1);
        assert_eq!(divs[0].borrow().namespace(), Some(Namespace::Html));
    }

    #[test]
    fn cdata_in_foreign_is_text_else_bogus_comment() {
        let foreign = parse("<svg><![CDATA[foo]]></svg>");
        assert!(text_content(&foreign.document.root).contains("foo"));
        let bogus = parse("<svg><foreignObject><div><![CDATA[foo]]></div></foreignObject></svg>");
        let html = outer_html(&bogus.document.root);
        assert!(html.contains("<!--[CDATA[foo]]-->"), "bogus CDATA comment: {html}");
    }

    #[test]
    fn plaintext_swallow_rest() {
        let out = parse("<p>one</p><plaintext><b>two");
        let text = text_content(&out.document.root);
        assert!(text.contains("<b>two"), "plaintext content: {text}");
    }

    #[test]
    fn self_closing_raw_text_and_rcdata_stay_raw() {
        // A200-H36: self-closing flag ignored on HTML raw-text/RCDATA.
        let out = parse("<script/>if (a<b) { x(); }</script><p>after</p>");
        let html = outer_html(&out.document.root);
        assert!(html.contains("<script>if (a<b) { x(); }</script>"), "{html}");
        assert!(html.contains("<p>after</p>"), "{html}");
        let out = parse("<title/>a<b>&amp;c</title><p>x</p>");
        assert_eq!(out.document.title(), "a<b>&c");
        let out = parse("<div><style/>a > b {}</style><span>s</span></div>");
        let html = outer_html(&out.document.root);
        assert!(html.contains("<style>a > b {}</style>"), "{html}");
        assert!(html.contains("<span>s</span>"), "{html}");
        let out = parse("<textarea/>a<b>&amp;</textarea><p>y</p>");
        let html = outer_html(&out.document.root);
        assert!(html.contains("a&lt;b&gt;&amp;"), "{html}");
        assert!(html.contains("<p>y</p>"), "{html}");
    }

    #[test]
    fn fragment_raw_text_and_rcdata_context() {
        // A200-H36: script/title/... innerHTML is character data.
        let nodes = parse_fragment("if (a<b) { x('&amp;'); }", "script");
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].borrow().is_text());
        assert_eq!(text_content(&nodes[0]), "if (a<b) { x('&amp;'); }");
        let nodes = parse_fragment("a<b>&amp;c", "title");
        assert_eq!(nodes.len(), 1);
        assert_eq!(text_content(&nodes[0]), "a<b>&c");
        let nodes = parse_fragment("a<em>b</em>&amp;", "textarea");
        assert_eq!(nodes.len(), 1);
        assert_eq!(text_content(&nodes[0]), "a<em>b</em>&");
        let nodes = parse_fragment("a > b &#x43;", "style");
        assert_eq!(text_content(&nodes[0]), "a > b &#x43;");
        let nodes = parse_fragment("</plaintext><b>x", "plaintext");
        assert_eq!(text_content(&nodes[0]), "</plaintext><b>x");
        // Foreign context stays markup.
        let nodes = parse_fragment("<div>x</div>", "svg title");
        assert_eq!(nodes[0].borrow().tag_name(), Some("div"));
    }

    #[test]
    fn select_script_does_not_swallow_option() {
        // A200-H37.
        let out = parse(
            "<select><script>var a=1;</script><option>one</option>             <option>two</option></select>",
        );
        let options = out.document.get_elements_by_tag_name("option");
        assert_eq!(options.len(), 2);
        for opt in &options {
            let parent = parent_node(opt).expect("option parent");
            assert!(parent.borrow().tag_eq_ignore_case("select"),
                "option parent must be select, got {:?}", parent.borrow().tag_name());
        }
        let scripts = out.document.get_elements_by_tag_name("script");
        assert_eq!(scripts.len(), 1);
        assert_eq!(text_content(&scripts[0]), "var a=1;");
        assert_eq!(text_content(&options[0]), "one");
        // Self-closing script in select too.
        let out = parse("<select><script/>x</script><option>o</option></select>");
        let options = out.document.get_elements_by_tag_name("option");
        assert_eq!(options.len(), 1);
        assert!(parent_node(&options[0]).unwrap().borrow().tag_eq_ignore_case("select"));
    }

    #[test]
    fn foreign_script_title_stay_markup() {
        // Guard for the H36 driver change: no raw-text switch in SVG.
        let out = parse("<svg><script/><circle></circle></svg><p>after</p>");
        assert_eq!(out.document.get_elements_by_tag_name("circle").len(), 1);
        assert!(outer_html(&out.document.root).contains("<p>after</p>"));
        let out = parse("<svg><title><desc>d</desc></title></svg>");
        assert_eq!(out.document.get_elements_by_tag_name("desc").len(), 1);
    }

    #[test]
    fn fragment_returns_children() {
        let nodes = parse_fragment("<li>one</li><li>two</li>", "ul");
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[1].borrow().tag_name(), Some("li"));
    }

    #[test]
    fn fragment_table_cell_context() {
        let nodes = parse_fragment("cell", "td");
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].borrow().is_text());
    }

    #[test]
    fn fragment_svg_context() {
        let nodes = parse_fragment("<circle></circle>", "svg svg");
        assert_eq!(nodes.len(), 1);
        assert_eq!(
            nodes[0].borrow().namespace(),
            Some(Namespace::Svg),
            "fragment child of svg must be SVG-namespaced"
        );
    }

    #[test]
    fn frameset_document_replaces_body() {
        // M182: InFrameset mode — frameset/frame/noframes only,
        // no body element, nested framesets nest.
        let out = parse(
            "<!doctype html><html><head><title>F</title></head>\
             <frameset cols=\"30%,70%\"><frame name=\"a\" src=\"/a.html\">\
             <frameset rows=\"50%,50%\"><frame name=\"b\" src=\"/b.html\">\
             <frame name=\"c\"></frameset>\
             <noframes>no frames</noframes></frameset></html>",
        );
        assert!(out.document.body().is_none(), "frameset doc has no body");
        let framesets = out.document.get_elements_by_tag_name("frameset");
        assert_eq!(framesets.len(), 2);
        assert_eq!(
            framesets[0].borrow().get_attribute("cols"),
            Some("30%,70%")
        );
        let frames = out.document.get_elements_by_tag_name("frame");
        assert_eq!(frames.len(), 3);
        // Nested frameset's frames are its children, not the outer's.
        let outer_kids: Vec<String> = framesets[0]
            .borrow()
            .children
            .iter()
            .filter_map(|c| c.borrow().tag_name().map(|s| s.to_string()))
            .collect();
        assert_eq!(outer_kids, vec!["frame", "frameset", "noframes"]);
        let html = outer_html(&out.document.root);
        assert!(!html.contains("<body"), "{html}");
    }

    #[test]
    fn frameset_in_body_replaces_empty_body_only() {
        // Empty body + frameset-ok: replaces.
        let out = parse("<body><frameset><frame src=\"/a\"></frameset>");
        assert!(out.document.body().is_none());
        assert_eq!(out.document.get_elements_by_tag_name("frame").len(), 1);
        // Body content first: frameset ignored, body stays.
        let out = parse("<body>text<frameset><frame src=\"/a\"></frameset>");
        assert!(out.document.body().is_some());
        assert_eq!(out.document.get_elements_by_tag_name("frameset").len(), 0);
        assert_eq!(out.document.get_elements_by_tag_name("frame").len(), 0);
    }

    #[test]
    fn col_lands_inside_colgroup() {
        // M157 finding, fixed M182 via InColumnGroup.
        let out = parse(
            "<table><colgroup><col span=\"2\"><col></colgroup>\
             <tr><td>x</td></tr></table>",
        );
        let table = &out.document.get_elements_by_tag_name("table")[0];
        let kids: Vec<String> = table
            .borrow()
            .children
            .iter()
            .filter_map(|c| c.borrow().tag_name().map(|s| s.to_string()))
            .collect();
        assert_eq!(kids, vec!["colgroup", "tbody"], "{kids:?}");
        let colgroup = &out.document.get_elements_by_tag_name("colgroup")[0];
        assert_eq!(element_children(colgroup, "col").len(), 2);
        // Bare <col> gets an implied colgroup.
        let out = parse("<table><col><tr><td>x</td></tr></table>");
        let colgroup = &out.document.get_elements_by_tag_name("colgroup")[0];
        assert_eq!(element_children(colgroup, "col").len(), 1);
    }

    #[test]
    fn whitespace_table_children_are_spec() {
        // M157 finding 2, adjudicated M182: WHATWG in-table-text
        // keeps whitespace-only character tokens inside the
        // table (html5lib corpus, e.g. tests15.dat keeps " "
        // as a table child); only non-whitespace foster-parents.
        let out = parse("<table>\n<caption>c</caption>\n<tr><td>x</td></tr></table>");
        let table = &out.document.get_elements_by_tag_name("table")[0];
        let first = table.borrow().children[0].clone();
        assert!(first.borrow().is_text(), "whitespace stays firstChild");
        // Non-whitespace still foster-parents before the table.
        let out = parse("<table>foo<tr><td>x</td></tr></table>");
        let body = out.document.body().unwrap();
        let first = body.borrow().children[0].clone();
        assert!(first.borrow().is_text());
        assert_eq!(text_content(&first), "foo");
    }

    #[test]
    fn adversarial_inputs_complete() {
        // 100k nested <div>: tokenizer + builder must finish; the tree
        // is capped at MAX_TREE_DEPTH and the rest is diagnosed.
        let deep = "<div>".repeat(100_000);
        let out = parse(&deep);
        assert!(!out.diagnostics.is_empty());

        // 1 MB attribute value.
        let big_attr = format!("<div title=\"{}\">x</div>", "a".repeat(1_000_000));
        let out = parse(&big_attr);
        assert_eq!(out.document.text_content().trim(), "x");

        // 100k bare `&` characters: entity decoding must not hang.
        let amps = "&".repeat(100_000);
        let out = parse(&format!("<p>{amps}</p>"));
        assert!(out.document.text_content().contains('&'));

        // 10k unclosed tags of every kind.
        let unclosed = "<div><p><b><i><table><tr><td><svg><math>".repeat(10_000);
        let out = parse(&unclosed);
        let _ = outer_html(&out.document.root);
    }
}
