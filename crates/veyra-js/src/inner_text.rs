//! `Element.innerText` getter algorithm (M48) — pure, no Boa, no
//! `Context`, so it is unit-testable with a stub style closure.
//!
//! The walk is STYLE-based, not layout-based (an honest
//! approximation, documented in the plan): it cannot see
//! line-breaking, floats, or `text-transform` (unmodeled in
//! Veyra anyway). `display: contents` is treated as inline (no
//! box of its own — children still walked); `visibility` is read
//! from the computed style, not from geometry;
//! `text-transform: uppercase` is NOT applied (property
//! unmodeled).
//!
//! Rules (HTML Standard "rendered text fragment", approximated;
//! every rule is a NAMED case in the tests below):
//!
//! 1. Root not rendered → `""` (display `none` or visibility
//!    `hidden` / `collapse` on the target element itself).
//! 2. Walk the subtree in document order; skip a subtree
//!    entirely when an element's computed `display` is `none` or
//!    its `visibility` is `hidden` / `collapse` (covers
//!    `script` / `style` / `head` via the UA sheet).
//! 3. Text nodes: whitespace-handled per the effective
//!    `white-space` of the nearest ancestor element — `pre` /
//!    `pre-wrap` verbatim, `pre-line` collapses spaces/tabs but
//!    keeps `\n`, anything else collapses every whitespace run
//!    to a single space.
//! 4. Block boundaries → `\n`: a block-level element
//!    (`block`, `list-item`, `table`, `table-row`, `table-cell`,
//!    `table-caption`, `flex`, `grid` — `inline-block` is INLINE
//!    for this purpose) emits `\n` when starting and when
//!    finishing, if the output is non-empty and does not already
//!    end with `\n`.
//! 5. `<br>` → `\n`, always (even consecutively).
//! 6. `<img alt="…">` → the `alt` value as inline text.
//! 7. `<textarea>` → its `textContent` (default value);
//!    `<input>` / `<select>` → nothing (Chrome returns the
//!    selected option's text for `<select>`; Veyra does not
//!    model form-control rendering — recorded gap).
//! 8. Finish: strip ONE leading and ONE trailing `\n`; do NOT
//!    collapse interior `\n\n`.
//!
//! Deviation, recorded (not hidden): a trailing space inside a
//! block is kept before the block-boundary `\n` (rule 3
//! collapses runs to one space but never trims), where Chrome
//! drops the space at the line break. Fixtures avoid trailing
//! spaces inside blocks.

use std::rc::Rc;

use veyra_css::CssValue;
use veyra_dom::{parent_node, text_content, NodeKind, NodeRef};
use veyra_style::{ComputedStyle, PropertyId};

/// One computed property as the string `getPropertyValue` /
/// a camelCase accessor returns. `style` is `None` for a node
/// with no entry in the engine's style map (detached — the map
/// only covers elements of the active document): modeled
/// properties then fall back to their initial values (the
/// cascade has no entry to read; Chrome would apply UA rules
/// on top, Veyra does not compute them on demand —
/// documented), unmodeled properties (`cursor`, custom,
/// unknown) to `""`.
/// A computed property as its CSS string (M48 helper, moved
/// here from `bindings.rs` in M53 so the `inner_text`
/// algorithm is Boa-free and usable from the engine:
/// `bindings` is js-gated, this module is not). `None` style
/// falls back to initial values, never to a guessed hidden state.
pub(crate) fn computed_prop_string(style: Option<&ComputedStyle>, kebab: &str) -> String {
    // M252: custom properties resolve from the computed
    // custom map (inherited); absent = "" (guaranteed
    // invalid at computed-value time serializes empty).
    if kebab.starts_with("--") {
        return style
            .and_then(|s| s.custom(kebab))
            .map(|v| v.to_css())
            .unwrap_or_default();
    }
    // M252: margin/padding shorthand serialization from
    // the four longhands (CSS shorthand collapsing).
    if kebab == "margin" || kebab == "padding" {
        let side = |suffix: &str| {
            computed_prop_string(style, &format!("{kebab}-{suffix}"))
        };
        let (t, r, b, l) = (side("top"), side("right"), side("bottom"), side("left"));
        return if t == r && r == b && b == l {
            t
        } else if t == b && r == l {
            format!("{t} {r}")
        } else if r == l {
            format!("{t} {r} {b}")
        } else {
            format!("{t} {r} {b} {l}")
        };
    }
    // M265: animation/transition shorthand serialization
    // from the longhand lists (coordinated by index).
    if kebab == "animation" || kebab == "transition" {
        let longhands: &[&str] = if kebab == "animation" {
            &[
                "animation-name",
                "animation-duration",
                "animation-timing-function",
                "animation-delay",
                "animation-iteration-count",
                "animation-direction",
                "animation-fill-mode",
                "animation-play-state",
            ]
        } else {
            &[
                "transition-property",
                "transition-duration",
                "transition-timing-function",
                "transition-delay",
            ]
        };
        let lists: Vec<Vec<String>> = longhands
            .iter()
            .map(|lh| {
                computed_prop_string(style, lh)
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .collect()
            })
            .collect();
        let count = lists.first().map(|l| l.len()).unwrap_or(1).max(1);
        let items: Vec<String> = (0..count)
            .map(|i| {
                lists
                    .iter()
                    .map(|l| l[i % l.len()].clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        return items.join(", ");
    }
    match kebab {
        // Per-side border widths are not modeled as their own
        // properties — derive them from the `border-width`
        // shorthand value (see `border_side_width`).
        "border-left-width" => border_side_width(style, true),
        "border-top-width" => border_side_width(style, false),
        // M184: right mirrors left, bottom mirrors top in the
        // shorthand expansion used here (2/3-value forms).
        "border-right-width" => border_side_width(style, true),
        "border-bottom-width" => border_side_width(style, false),
        _ => {
            // M265: animation/transition longhands store raw
            // comma-list text as a Keyword; identifier escaping
            // would corrupt times (`2s` -> `\\2s`).
            let raw_list = kebab.starts_with("animation-")
                || kebab.starts_with("transition-");
            let render = |value: &CssValue| match value {
                CssValue::Keyword(k) if raw_list => k.clone(),
                other => other.to_css(),
            };
            match style.and_then(|s| s.get_str(kebab)) {
                Some(value) => render(value),
                None => match PropertyId::from_name(kebab) {
                    PropertyId::Unknown(_) | PropertyId::Custom(_) => String::new(),
                    id => render(&id.initial_value()),
                },
            }
        }
    }
}

/// `border-left-width` (`left == true`) / `border-top-width`
/// from the stored `border-width` value: a single value applies
/// to all sides; a 2/3/4-value list follows the CSS shorthand
/// rules (left = values[1] for 2- and 3-value, values[3] for
/// 4-value; top is always values[0]). `thin` / `medium` /
/// `thick` serialize as lengths in computed style, per CSS.
fn border_side_width(style: Option<&ComputedStyle>, left: bool) -> String {
    let Some(value) = style.and_then(|s| s.get(PropertyId::BorderWidth)) else {
        return PropertyId::BorderWidth.initial_value().to_css();
    };
    let picked = match value {
        CssValue::List(items) => match items.len() {
            0 => None,
            1 => Some(items[0].clone()),
            2 | 3 => Some(if left { items[1].clone() } else { items[0].clone() }),
            _ => Some(if left { items[3].clone() } else { items[0].clone() }),
        },
        other => Some(other.clone()),
    };
    match picked {
        Some(CssValue::Keyword(k)) if k == "thin" => "1px".to_string(),
        Some(CssValue::Keyword(k)) if k == "medium" => "3px".to_string(),
        Some(CssValue::Keyword(k)) if k == "thick" => "5px".to_string(),
        Some(v) => v.to_css(),
        None => PropertyId::BorderWidth.initial_value().to_css(),
    }
}

/// Displays that break lines around them (rule 4). `inline-block`
/// is deliberately absent: it is INLINE for this purpose.
const BLOCK_DISPLAYS: [&str; 8] = [
    "block",
    "list-item",
    "table",
    "table-row",
    "table-cell",
    "table-caption",
    "flex",
    "grid",
];

/// Whether `style` hides the element and its subtree (rule 2):
/// `display: none`, or `visibility: hidden` / `collapse`. A
/// missing style (detached node) falls back to initials via
/// `computed_prop_string`, so it is never hidden.
fn is_hidden(style: Option<&ComputedStyle>) -> bool {
    if computed_prop_string(style, "display") == "none" {
        return true;
    }
    let visibility = computed_prop_string(style, "visibility");
    visibility == "hidden" || visibility == "collapse"
}

/// The rendered text of `node` (M48). `style` maps a node to its
/// computed style (the bindings pass a closure over the
/// `StyleHook`); `None` means "no entry" and falls back to
/// initial values, never to a guessed hidden state.
pub fn inner_text(
    node: &NodeRef,
    style: &dyn Fn(&NodeRef) -> Option<Rc<ComputedStyle>>,
) -> String {
    // Rule 1: the target element itself is not rendered.
    if node.borrow().is_element() && is_hidden(style(node).as_deref()) {
        return String::new();
    }
    let mut walker = Walker {
        style,
        out: String::new(),
    };
    // The effective `white-space` for the walk's top level: the
    // root element's own value, the parent element's value for a
    // text-node root, `normal` otherwise (Document / comment).
    let initial_ws = match &node.borrow().kind {
        NodeKind::Element(_) => {
            computed_prop_string(style(node).as_deref(), "white-space")
        }
        NodeKind::Text(_) => parent_node(node)
            .filter(|p| p.borrow().is_element())
            .map(|p| computed_prop_string(style(&p).as_deref(), "white-space"))
            .unwrap_or_else(|| "normal".to_string()),
        _ => "normal".to_string(),
    };
    walker.walk(node, &initial_ws);
    // Rule 8: strip ONE leading and ONE trailing `\n`.
    let mut out = walker.out;
    if out.starts_with('\n') {
        out.remove(0);
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

struct Walker<'a> {
    style: &'a dyn Fn(&NodeRef) -> Option<Rc<ComputedStyle>>,
    out: String,
}

impl Walker<'_> {
    /// Append `\n` unless the output is empty or already ends
    /// with one (rule 4).
    fn ensure_newline(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    /// Append `text` with whitespace handling for `white-space`
    /// mode `ws` (rule 3).
    fn append_text(&mut self, text: &str, ws: &str) {
        match ws {
            "pre" | "pre-wrap" => self.out.push_str(text),
            "pre-line" => {
                // Collapse runs of spaces/tabs to one space;
                // keep `\n`; drop `\r` (the parser already
                // normalizes `\r\n` / `\r` to `\n`).
                let mut prev_space = false;
                for ch in text.chars() {
                    match ch {
                        ' ' | '\t' => {
                            if !prev_space {
                                self.out.push(' ');
                                prev_space = true;
                            }
                        }
                        '\r' => {}
                        _ => {
                            self.out.push(ch);
                            prev_space = false;
                        }
                    }
                }
            }
            _ => {
                // `normal` / `nowrap` / anything else: collapse
                // every run of whitespace to a single space.
                let mut prev_space = false;
                for ch in text.chars() {
                    if ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' {
                        if !prev_space {
                            self.out.push(' ');
                            prev_space = true;
                        }
                    } else {
                        self.out.push(ch);
                        prev_space = false;
                    }
                }
            }
        }
    }

    fn walk(&mut self, node: &NodeRef, ws: &str) {
        let borrowed = node.borrow();
        match &borrowed.kind {
            // M243: CDATA is character data (XML documents);
            // a processing instruction renders nothing.
            NodeKind::Text(data) | NodeKind::CdataSection(data) => {
                let data = data.clone();
                drop(borrowed);
                self.append_text(&data, ws);
            }
            NodeKind::ProcessingInstruction { .. } => {}
            NodeKind::Element(data) => {
                let tag = data.tag.to_ascii_lowercase();
                let children = borrowed.children.clone();
                drop(borrowed);
                // Rule 2: hidden subtree contributes nothing.
                let style = (self.style)(node);
                if is_hidden(style.as_deref()) {
                    return;
                }
                match tag.as_str() {
                    // Rule 5: `<br>` is always a newline.
                    "br" => {
                        self.out.push('\n');
                        return;
                    }
                    // Rule 6: the `alt` value is the rendered text.
                    "img" => {
                        if let Some(alt) = node.borrow().get_attribute("alt") {
                            let alt = alt.to_string();
                            self.append_text(&alt, ws);
                        }
                        return;
                    }
                    // Rule 7: a textarea renders its default value,
                    // verbatim (pre-like); an input / select renders
                    // nothing.
                    "textarea" => {
                        self.out.push_str(&text_content(node));
                        return;
                    }
                    "input" | "select" => {
                        return;
                    }
                    _ => {}
                }
                let display = computed_prop_string(style.as_deref(), "display");
                let is_block = BLOCK_DISPLAYS.contains(&display.as_str());
                // `white-space` is inherited, so the element's own
                // computed value IS the effective one for its
                // children.
                let child_ws = computed_prop_string(style.as_deref(), "white-space");
                if is_block {
                    self.ensure_newline();
                }
                for child in &children {
                    self.walk(child, &child_ws);
                }
                if is_block {
                    self.ensure_newline();
                }
            }
            NodeKind::Document
            | NodeKind::DocumentFragment
            | NodeKind::ShadowRoot { .. } => {
                let children = borrowed.children.clone();
                drop(borrowed);
                for child in &children {
                    self.walk(child, ws);
                }
            }
            NodeKind::Comment(_) | NodeKind::DocumentType { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_css::CssValue;
    use veyra_dom::{append_child, Node};
    use veyra_style::PropertyId;

    /// A style with exactly the given display / visibility /
    /// white-space (missing entries read as their initials).
    fn style_with(display: &str, visibility: &str, white_space: &str) -> Rc<ComputedStyle> {
        let mut style = ComputedStyle::default();
        style.values.insert(
            PropertyId::Display,
            Rc::new(CssValue::Keyword(display.to_string())),
        );
        style.values.insert(
            PropertyId::Visibility,
            Rc::new(CssValue::Keyword(visibility.to_string())),
        );
        style.values.insert(
            PropertyId::WhiteSpace,
            Rc::new(CssValue::Keyword(white_space.to_string())),
        );
        Rc::new(style)
    }

    fn visible_block() -> Rc<ComputedStyle> {
        style_with("block", "visible", "normal")
    }

    /// Stub style closure: returns the canned style for the
    /// listed nodes, `None` (→ initials) for everything else.
    fn stub<'a>(pairs: &'a [(NodeRef, Rc<ComputedStyle>)]) -> impl Fn(&NodeRef) -> Option<Rc<ComputedStyle>> + 'a {
        move |node: &NodeRef| {
            pairs
                .iter()
                .find(|(n, _)| Rc::ptr_eq(n, node))
                .map(|(_, s)| Rc::clone(s))
        }
    }

    fn text(data: &str) -> NodeRef {
        Node::text(data)
    }

    fn el(tag: &str, children: &[NodeRef]) -> NodeRef {
        let node = Node::element(tag);
        for child in children {
            append_child(&node, child.clone()).unwrap();
        }
        node
    }

    #[test]
    fn plain_text() {
        let root = el("div", &[text("hello world")]);
        assert_eq!(inner_text(&root, &stub(&[])), "hello world");
    }

    #[test]
    fn empty_element() {
        let root = Node::element("div");
        assert_eq!(inner_text(&root, &stub(&[])), "");
    }

    #[test]
    fn paragraphs_break() {
        let p1 = el("p", &[text("a")]);
        let p2 = el("p", &[text("b")]);
        let root = el("div", &[p1.clone(), p2.clone()]);
        let styles = vec![
            (p1, visible_block()),
            (p2, visible_block()),
        ];
        assert_eq!(inner_text(&root, &stub(&styles)), "a\nb");
    }

    #[test]
    fn nested_blocks() {
        let inner = el("div", &[text("two")]);
        let outer = el("div", &[text("one"), inner.clone()]);
        let root = el("div", &[outer.clone(), el("span", &[text("three")])]);
        let styles = vec![
            (inner, visible_block()),
            (outer, visible_block()),
        ];
        assert_eq!(inner_text(&root, &stub(&styles)), "one\ntwo\nthree");
    }

    #[test]
    fn inline_elements_do_not_break() {
        let root = el("div", &[
            text("Hello "),
            el("b", &[text("bold")]),
            text(" and "),
            el("span", &[text("span")]),
            text(" world"),
        ]);
        assert_eq!(
            inner_text(&root, &stub(&[])),
            "Hello bold and span world"
        );
    }

    #[test]
    fn inline_block_does_not_break() {
        let mid = el("span", &[text("mid")]);
        let root = el("div", &[text("a"), mid.clone(), text("b")]);
        let styles = vec![(mid, style_with("inline-block", "visible", "normal"))];
        assert_eq!(inner_text(&root, &stub(&styles)), "amidb");
    }

    #[test]
    fn br_breaks_including_double() {
        let root = el("div", &[
            text("a"),
            Node::element("br"),
            text("b"),
            Node::element("br"),
            Node::element("br"),
            text("c"),
        ]);
        assert_eq!(inner_text(&root, &stub(&[])), "a\nb\n\nc");
    }

    #[test]
    fn display_none_subtree_excluded() {
        let hidden = el("span", &[text("secret")]);
        let root = el("div", &[text("show"), hidden.clone()]);
        let styles = vec![(
            hidden,
            style_with("none", "visible", "normal"),
        )];
        assert_eq!(inner_text(&root, &stub(&styles)), "show");
    }

    #[test]
    fn display_none_root_is_empty() {
        let root = el("div", &[text("secret")]);
        let styles = vec![(root.clone(), style_with("none", "visible", "normal"))];
        assert_eq!(inner_text(&root, &stub(&styles)), "");
    }

    #[test]
    fn visibility_hidden_subtree_and_root() {
        let hidden = el("span", &[text("secret")]);
        let root = el("div", &[text("show"), hidden.clone()]);
        let styles = vec![(
            hidden.clone(),
            style_with("inline", "hidden", "normal"),
        )];
        assert_eq!(inner_text(&root, &stub(&styles)), "show");
        let styles = vec![(
            root.clone(),
            style_with("block", "collapse", "normal"),
        )];
        assert_eq!(inner_text(&root, &stub(&styles)), "");
    }

    #[test]
    fn script_and_style_excluded_via_display_none() {
        // The real engine excludes these through the UA sheet
        // (`head,title,style,script,meta,link { display: none }`);
        // the stub plays the sheet's part here.
        let script = el("script", &[text("var x = 1;")]);
        let style_el = el("style", &[text("p { color: red; }")]);
        let root = el("div", &[text("show"), script.clone(), style_el.clone()]);
        let styles = vec![
            (script, style_with("none", "visible", "normal")),
            (style_el, style_with("none", "visible", "normal")),
        ];
        assert_eq!(inner_text(&root, &stub(&styles)), "show");
    }

    #[test]
    fn white_space_pre_is_verbatim() {
        let pre = el("pre", &[text("  a\n  b  ")]);
        let root = el("div", &[pre.clone()]);
        let styles = vec![(pre, style_with("block", "visible", "pre"))];
        assert_eq!(inner_text(&root, &stub(&styles)), "  a\n  b  ");
    }

    #[test]
    fn white_space_pre_wrap_is_verbatim() {
        let pre = el("div", &[text("  a\n  b  ")]);
        let root = el("div", &[pre.clone()]);
        let styles = vec![(pre, style_with("block", "visible", "pre-wrap"))];
        assert_eq!(inner_text(&root, &stub(&styles)), "  a\n  b  ");
    }

    #[test]
    fn white_space_pre_line_collapses_spaces_keeps_newlines() {
        let el_pre = el("div", &[text("a   b\nc   d")]);
        let root = el("div", &[el_pre.clone()]);
        let styles = vec![(el_pre, style_with("block", "visible", "pre-line"))];
        assert_eq!(inner_text(&root, &stub(&styles)), "a b\nc d");
    }

    #[test]
    fn white_space_normal_collapses_everything() {
        let root = el("div", &[text("a   b\n  c")]);
        assert_eq!(inner_text(&root, &stub(&[])), "a b c");
    }

    #[test]
    fn img_alt_is_inline_text() {
        let img = Node::element("img");
        img.borrow_mut().set_attribute("alt", "hello");
        let root = el("div", &[text("see "), img, text(" now")]);
        assert_eq!(inner_text(&root, &stub(&[])), "see hello now");
    }

    #[test]
    fn img_without_alt_contributes_nothing() {
        let img = Node::element("img");
        let root = el("div", &[text("see "), img, text(" now")]);
        assert_eq!(inner_text(&root, &stub(&[])), "see  now");
    }

    #[test]
    fn textarea_renders_default_value() {
        let ta = el("textarea", &[text("line1\nline2")]);
        let root = el("div", &[ta]);
        assert_eq!(inner_text(&root, &stub(&[])), "line1\nline2");
    }

    #[test]
    fn input_and_select_contribute_nothing() {
        let input = Node::element("input");
        input.borrow_mut().set_attribute("value", "typed");
        let select = el("select", &[el("option", &[text("Chosen")])]);
        let root = el("div", &[text("a"), input, text("b"), select, text("c")]);
        assert_eq!(inner_text(&root, &stub(&[])), "abc");
    }

    #[test]
    fn display_contents_is_inline() {
        let contents = el("div", &[text("x"), text("y")]);
        let root = el("div", &[text("a"), contents.clone(), text("b")]);
        let styles = vec![(
            contents,
            style_with("contents", "visible", "normal"),
        )];
        assert_eq!(inner_text(&root, &stub(&styles)), "axyb");
    }

    #[test]
    fn document_root_walks_children() {
        let doc = Node::document();
        let html = el("html", &[el("body", &[text("hi")])]);
        append_child(&doc, html).unwrap();
        assert_eq!(inner_text(&doc, &stub(&[])), "hi");
    }
}
