//! Selector matching against the DOM (right-to-left, element
//! siblings only for structural pseudo-classes, per Selectors 4:
//! `:nth-child` counts element siblings).
use std::collections::HashMap;
use std::rc::Rc;
use veyra_css::{
    AttrOp, ComplexSelector, CompoundSelector, CssError, PseudoClass, PseudoElement,
    SelectorList, TypeSelector,
};
use veyra_dom::{parent_node, previous_sibling, NodeKind, NodeRef};

/// Per-pass cache for structural pseudo-classes (M11).
///
/// `:nth-child` etc. need a node's index among its element
/// siblings. Recomputing that index per evaluation is O(siblings)
/// — and on the style-compute bench fixture (200 siblings × 200
/// identical `:nth-child` rules) it was the whole hotspot even
/// after the allocation-free rewrite (59 ms). The cache is built
/// once per parent per pass and then answers O(1).
///
/// SAFETY: the cache is only valid while the DOM does not change.
/// It is created fresh for each `compute_map` pass and each
/// single-shot `matches_selector_*` call, and the DOM is never
/// mutated during either — never store a `MatchContext` across a
/// mutation. The same holds for selectors: the M206 memo keys on
/// the identity (base pointer) of a selector's `parts` allocation,
/// so a selector matched against a context must stay alive and
/// unmutated for as long as that context is reused — compiled
/// sheets live for the whole pass, and one-off clones
/// (`matches_pseudo_element`) get a fresh context. Dropping a
/// selector and matching a different one that reuses the freed
/// allocation against the same context could alias memo entries.
#[derive(Default)]
pub struct MatchContext {
    siblings: HashMap<usize, Rc<SiblingData>>,
    // M78 probe: same one-pass-per-parent idea for `:nth-of-type`
    // (the old `type_position` re-walked the parent's children on
    // every call — O(siblings) per element, O(n²) over a wide
    // parent — which the sharing-key probe measured directly).
    types: HashMap<usize, Rc<TypeData>>,
    // M206 H23: memoized `matches_parts` results, keyed by
    // (parts base pointer, prefix length, node pointer). The
    // descendant / general-sibling arms recurse on `&parts[..i]`
    // for every ancestor / preceding sibling; without this, a
    // leftmost compound that never matches (`section div div
    // div div` over nested divs with no section) re-derives the
    // same (prefix, node) states combinatorially — O(n^(k+1))
    // for k branching combinators. With it each state is
    // computed once per context; semantics are unchanged (the
    // result is a pure function of the key while the DOM and the
    // selector are unmutated, per the SAFETY note above). FxHash:
    // keys are internal pointers, same rationale as `fxhash.rs`.
    memo: crate::fxhash::FxHashMap<(usize, usize, usize), bool>,
    // M264: memoized `:has()` results, keyed by (pseudo-class
    // allocation pointer, scoping node pointer). Same lifetime
    // contract as `memo` above.
    has_memo: crate::fxhash::FxHashMap<(usize, usize), bool>,
}

struct SiblingData {
    /// Element siblings in document order.
    order: Vec<NodeRef>,
    /// Node pointer → 1-based index in `order`.
    index: HashMap<usize, usize>,
}

struct TypeData {
    /// Node pointer → (1-based index among same-tag element
    /// siblings, total same-tag element siblings).
    index: HashMap<usize, (usize, usize)>,
}

impl MatchContext {
    pub fn new() -> Self {
        Self::default()
    }

    fn sibling_data(&mut self, parent: &NodeRef) -> Rc<SiblingData> {
        let key = Rc::as_ptr(parent) as usize;
        if let Some(d) = self.siblings.get(&key) {
            return d.clone();
        }
        let order: Vec<NodeRef> = parent
            .borrow()
            .children
            .iter()
            .filter(|c| c.borrow().is_element())
            .cloned()
            .collect();
        let index = order
            .iter()
            .enumerate()
            .map(|(i, n)| (Rc::as_ptr(n) as usize, i + 1))
            .collect();
        let data = Rc::new(SiblingData { order, index });
        self.siblings.insert(key, data.clone());
        data
    }

    /// Per-parent same-tag positions, built once per parent per
    /// pass from the (already cached) sibling order: one pass for
    /// totals, one for indices. Same M11 reason as `sibling_data`.
    fn type_data(&mut self, parent: &NodeRef) -> Rc<TypeData> {
        let key = Rc::as_ptr(parent) as usize;
        if let Some(d) = self.types.get(&key) {
            return d.clone();
        }
        let order = self.sibling_data(parent).order.clone();
        let mut totals: HashMap<String, usize> = HashMap::new();
        for n in &order {
            *totals
                .entry(n.borrow().tag_name().unwrap_or("").to_string())
                .or_insert(0) += 1;
        }
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut index: HashMap<usize, (usize, usize)> = HashMap::new();
        for n in &order {
            let tag = n.borrow().tag_name().unwrap_or("").to_string();
            let i = {
                let e = seen.entry(tag.clone()).or_insert(0);
                *e += 1;
                *e
            };
            index.insert(Rc::as_ptr(n) as usize, (i, totals[&tag]));
        }
        let data = Rc::new(TypeData { index });
        self.types.insert(key, data.clone());
        data
    }
}

fn is_element(node: &NodeRef) -> bool {
    node.borrow().is_element()
}

/// (1-based index of `node` among its element siblings, total
/// element siblings), O(1) after the first evaluation for a parent
/// (cached in `ctx`). M11: the old version cloned the whole
/// children `Vec` (twice, via `element_siblings`) per call, which
/// made `:nth-child` evaluation the style-compute hotspot
/// (40,000 evaluations × ~200 `Rc` clones on the bench fixture);
/// the allocation-free one-pass version still cost 59 ms, the
/// cache takes the slice to ~2 ms.
pub(crate) fn sibling_position(node: &NodeRef, ctx: &mut MatchContext) -> Option<(usize, usize)> {
    let parent = parent_node(node)?;
    let data = ctx.sibling_data(&parent);
    let idx = *data.index.get(&(Rc::as_ptr(node) as usize))?;
    Some((idx, data.order.len()))
}

/// (1-based index among same-tag element siblings, total same-tag),
/// O(1) after the first evaluation for a parent (cached in `ctx`,
/// same as `sibling_position`).
pub(crate) fn type_position(node: &NodeRef, ctx: &mut MatchContext) -> Option<(usize, usize)> {
    let parent = parent_node(node)?;
    let data = ctx.type_data(&parent);
    data.index.get(&(Rc::as_ptr(node) as usize)).copied()
}

fn nth_matches(index: usize, a: i32, b: i32) -> bool {
    let idx = index as i32;
    if a == 0 {
        return idx == b;
    }
    let diff = idx - b;
    if diff % a != 0 {
        return false;
    }
    diff / a >= 0
}

fn attr_op_matches(actual: &str, want: &str, op: &AttrOp) -> bool {
    match op {
        AttrOp::Equals => actual == want,
        AttrOp::Includes => actual.split_ascii_whitespace().any(|w| w == want),
        // `actual` starts with `want` followed by `-` (no format!
        // allocation — the old `format!("{want}-")` allocated per test).
        AttrOp::DashMatch => {
            actual == want
                || (actual.len() > want.len()
                    && actual.starts_with(want)
                    && actual.as_bytes()[want.len()] == b'-')
        }
        AttrOp::Prefix => !want.is_empty() && actual.starts_with(want),
        AttrOp::Suffix => !want.is_empty() && actual.ends_with(want),
        AttrOp::Substring => !want.is_empty() && actual.contains(want),
    }
}

fn attr_matches(node: &NodeRef, name: &str, op: &Option<AttrOp>, value: &Option<String>, ci: bool) -> bool {
    let borrowed = node.borrow();
    let Some(actual) = borrowed.get_attribute(name) else {
        return false;
    };
    let Some(op) = op else {
        return true; // presence only
    };
    let want = value.as_deref().unwrap_or("");
    // M45: the common (non-`i`) path compares &str directly —
    // the old code `to_string()`ed BOTH sides per attribute test.
    // Only the case-insensitive path allocates (lowercasing).
    if ci {
        let actual_l = actual.to_ascii_lowercase();
        let want_l = want.to_ascii_lowercase();
        attr_op_matches(&actual_l, &want_l, op)
    } else {
        attr_op_matches(actual, want, op)
    }
}

fn matches_compound(node: &NodeRef, comp: &CompoundSelector, ctx: &mut MatchContext) -> bool {
    if !is_element(node) {
        return false;
    }
    let borrowed = node.borrow();
    match &comp.type_selector {
        Some(TypeSelector::Universal) => {}
        Some(TypeSelector::Tag(tag)) => {
            let Some(t) = borrowed.tag_name() else { return false };
            if !t.eq_ignore_ascii_case(tag) {
                return false;
            }
        }
        None => {}
    }
    if let Some(id) = &comp.id {
        if borrowed.get_attribute("id") != Some(id.as_str()) {
            return false;
        }
    }
    if !comp.classes.is_empty() {
        // M45: no `Vec` collect of the element's classes — test
        // each selector class with a fresh split scan instead.
        let classes = borrowed.get_attribute("class").unwrap_or("");
        if !comp
            .classes
            .iter()
            .all(|c| classes.split_ascii_whitespace().any(|w| w == c.as_str()))
        {
            return false;
        }
    }
    for attr in &comp.attrs {
        if !attr_matches(node, &attr.name, &attr.op, &attr.value, attr.case_insensitive) {
            return false;
        }
    }
    drop(borrowed);
    for pc in &comp.pseudo_classes {
        if !matches_pseudo(node, pc, ctx) {
            return false;
        }
    }
    true
}

fn matches_pseudo(node: &NodeRef, pc: &PseudoClass, ctx: &mut MatchContext) -> bool {
    match pc {
        PseudoClass::Root => {
            // Element whose parent is the Document node.
            match parent_node(node) {
                Some(p) => matches!(p.borrow().kind, NodeKind::Document),
                None => false,
            }
        }
        PseudoClass::Empty => {
            // No children except comments (any text, even whitespace, counts).
            node.borrow().children.iter().all(|c| matches!(c.borrow().kind, NodeKind::Comment(_)))
        }
        PseudoClass::FirstChild => sibling_position(node, ctx).map(|(i, _)| i == 1).unwrap_or(false),
        PseudoClass::LastChild => sibling_position(node, ctx).map(|(i, t)| i == t).unwrap_or(false),
        PseudoClass::OnlyChild => sibling_position(node, ctx).map(|(_, t)| t == 1).unwrap_or(false),
        PseudoClass::FirstOfType => type_position(node, ctx).map(|(i, _)| i == 1).unwrap_or(false),
        PseudoClass::LastOfType => type_position(node, ctx).map(|(i, t)| i == t).unwrap_or(false),
        PseudoClass::NthChild(a, b) => {
            sibling_position(node, ctx).map(|(i, _)| nth_matches(i, *a, *b)).unwrap_or(false)
        }
        PseudoClass::NthLastChild(a, b) => {
            sibling_position(node, ctx).map(|(i, t)| nth_matches(t - i + 1, *a, *b)).unwrap_or(false)
        }
        PseudoClass::NthOfType(a, b) => {
            type_position(node, ctx).map(|(i, _)| nth_matches(i, *a, *b)).unwrap_or(false)
        }
        PseudoClass::Modal => {
            let b = node.borrow();
            b.dialog_modal && b.get_attribute("open").is_some()
        }
        PseudoClass::Defined => veyra_dom::reactions::is_defined(node),
        PseudoClass::PopoverOpen => {
            let b = node.borrow();
            b.popover_open && b.get_attribute("popover").is_some()
        }
        PseudoClass::Fullscreen => node.borrow().fullscreen,
        PseudoClass::Valid => veyra_dom::validity::matches_valid(node),
        PseudoClass::Invalid => veyra_dom::validity::matches_invalid(node),
        PseudoClass::UserValid => veyra_dom::validity::matches_user_valid(node),
        PseudoClass::UserInvalid => veyra_dom::validity::matches_user_invalid(node),
        PseudoClass::Required => veyra_dom::validity::matches_required(node),
        PseudoClass::Optional => veyra_dom::validity::matches_optional(node),
        PseudoClass::ReadOnly => veyra_dom::validity::matches_read_only(node),
        PseudoClass::ReadWrite => veyra_dom::validity::matches_read_write(node),
        PseudoClass::PlaceholderShown => {
            veyra_dom::validity::matches_placeholder_shown(node)
        }
        PseudoClass::Default => veyra_dom::validity::matches_default(node),
        PseudoClass::Indeterminate => veyra_dom::validity::matches_indeterminate(node),
        PseudoClass::NthLastOfType(a, b) => {
            type_position(node, ctx).map(|(i, t)| nth_matches(t - i + 1, *a, *b)).unwrap_or(false)
        }
        PseudoClass::OnlyOfType => {
            type_position(node, ctx).map(|(_, t)| t == 1).unwrap_or(false)
        }
        // M264 interaction state: flags maintained on the node
        // (and ancestors for within/hover/active) by the
        // focus/mouse paths — see veyra-dom Node fields.
        PseudoClass::Hover => node.borrow().hover,
        PseudoClass::Active => node.borrow().active,
        PseudoClass::Focus => node.borrow().focused,
        PseudoClass::FocusVisible => {
            let b = node.borrow();
            b.focused && b.focus_visible
        }
        PseudoClass::FocusWithin => node.borrow().focus_within,
        PseudoClass::Checked => veyra_dom::validity::matches_checked(node),
        PseudoClass::Disabled => veyra_dom::validity::matches_disabled(node),
        PseudoClass::Enabled => veyra_dom::validity::matches_enabled(node),
        PseudoClass::Link | PseudoClass::AnyLink => {
            let b = node.borrow();
            matches!(b.tag_name_lower().as_deref(), Some("a" | "area" | "link"))
                && b.get_attribute("href").is_some()
        }
        PseudoClass::Visited => false,
        PseudoClass::Target => matches_target(node),
        PseudoClass::Lang(range) => matches_lang(node, range),
        PseudoClass::Dir(dir) => matches_dir(node, dir),
        PseudoClass::Not(args) => !args.iter().any(|c| matches_parts(node, &c.parts, ctx)),
        PseudoClass::Is(args) | PseudoClass::Where(args) => {
            args.iter().any(|c| matches_parts(node, &c.parts, ctx))
        }
        PseudoClass::Has(args) => {
            let key = (pc as *const PseudoClass as usize, Rc::as_ptr(node) as usize);
            if let Some(&hit) = ctx.has_memo.get(&key) {
                return hit;
            }
            let result = args.iter().any(|rel| matches_relative(node, rel, ctx));
            ctx.has_memo.insert(key, result);
            result
        }
    }
}

/// M264 `:target`: element id equals the document fragment
/// (stored on the Document node by the engine navigation
/// paths; empty fragment matches nothing).
pub(crate) fn matches_target_pub(node: &NodeRef) -> bool {
    matches_target(node)
}

fn matches_target(node: &NodeRef) -> bool {
    let id = node.borrow().get_attribute("id").map(str::to_string);
    let Some(id) = id.filter(|s| !s.is_empty()) else { return false };
    let mut cur = parent_node(node);
    while let Some(p) = cur {
        if matches!(p.borrow().kind, NodeKind::Document) {
            return p.borrow().document_fragment.as_deref() == Some(id.as_str());
        }
        cur = parent_node(&p);
    }
    false
}

/// M264 `:lang(range)`: nearest ancestor-or-self `lang` /
/// `xml:lang`, BCP 47 basic filtering (equal, or range + `-`).
fn matches_lang(node: &NodeRef, range: &str) -> bool {
    let mut cur = Some(node.clone());
    while let Some(n) = cur {
        let lang = {
            let b = n.borrow();
            b.get_attribute("lang")
                .or_else(|| b.get_attribute("xml:lang"))
                .map(|s| s.to_ascii_lowercase())
        };
        if let Some(lang) = lang {
            if lang.is_empty() {
                return false;
            }
            return lang == range
                || (lang.len() > range.len()
                    && lang.starts_with(range)
                    && lang.as_bytes()[range.len()] == b'-');
        }
        cur = parent_node(&n);
    }
    false
}

/// M264 `:dir(ltr|rtl)`: nearest ancestor-or-self `dir`
/// attribute; `auto` resolves from the first strong character
/// of the element's text (simplified bidi: Hebrew/Arabic
/// blocks are strong RTL, other letters strong LTR).
fn matches_dir(node: &NodeRef, want: &str) -> bool {
    let mut cur = Some(node.clone());
    while let Some(n) = cur {
        let dir = n.borrow().get_attribute("dir").map(|s| s.to_ascii_lowercase());
        if let Some(dir) = dir {
            return match dir.as_str() {
                "ltr" | "rtl" => dir == want,
                "auto" => dir_auto(&n) == want,
                _ => false,
            };
        }
        cur = parent_node(&n);
    }
    want == "ltr"
}

fn dir_auto(node: &NodeRef) -> &'static str {
    fn first_strong(node: &NodeRef) -> Option<&'static str> {
        if let NodeKind::Text(text) = &node.borrow().kind {
            for c in text.chars() {
                let cp = c as u32;
                if (0x0590..=0x08FF).contains(&cp) || (0xFB1D..=0xFDFF).contains(&cp) {
                    return Some("rtl");
                }
                if c.is_alphabetic() {
                    return Some("ltr");
                }
            }
            return None;
        }
        let children = node.borrow().children.clone();
        children.iter().find_map(first_strong)
    }
    first_strong(node).unwrap_or("ltr")
}

/// M264 `:has()` one relative selector: enumerate candidate
/// elements in the anchored scope and test the complex selector
/// with the leftmost compound constrained to stand in the
/// leading-combinator relation to `scope`.
fn matches_relative(
    scope: &NodeRef,
    rel: &veyra_css::RelativeSelector,
    ctx: &mut MatchContext,
) -> bool {
    use veyra_css::Combinator;
    let mut roots: Vec<NodeRef> = Vec::new();
    match rel.combinator {
        Combinator::Descendant | Combinator::Child => roots.push(scope.clone()),
        Combinator::AdjacentSibling => {
            if let Some(next) = next_element_sibling(scope) {
                roots.push(next);
            }
        }
        Combinator::GeneralSibling => {
            let mut cur = next_element_sibling(scope);
            while let Some(n) = cur {
                cur = next_element_sibling(&n);
                roots.push(n);
            }
        }
    }
    for root in &roots {
        // Candidates: root's descendant elements, plus root
        // itself for the sibling-anchored forms (the complex
        // selector's rightmost compound may match the sibling
        // itself, e.g. `:has(+ .x)`).
        let mut stack: Vec<NodeRef> = root.borrow().children.clone();
        if matches!(rel.combinator, Combinator::AdjacentSibling | Combinator::GeneralSibling) {
            stack.push(root.clone());
        }
        while let Some(candidate) = stack.pop() {
            if candidate.borrow().is_element()
                && matches_parts_bounded(&candidate, &rel.complex.parts, scope, rel.combinator, ctx)
            {
                return true;
            }
            stack.extend(candidate.borrow().children.iter().cloned());
        }
    }
    false
}

fn next_element_sibling(node: &NodeRef) -> Option<NodeRef> {
    let parent = parent_node(node)?;
    let children = parent.borrow().children.clone();
    let pos = children.iter().position(|c| Rc::ptr_eq(c, node))?;
    children[pos + 1..].iter().find(|c| c.borrow().is_element()).cloned()
}

/// Is `node` in the relation `combinator` to `scope`
/// (`:scope <combinator> node`)?
fn in_relation(scope: &NodeRef, node: &NodeRef, combinator: veyra_css::Combinator) -> bool {
    use veyra_css::Combinator;
    match combinator {
        Combinator::Child => {
            parent_node(node).is_some_and(|p| Rc::ptr_eq(&p, scope))
        }
        Combinator::Descendant => {
            let mut cur = parent_node(node);
            while let Some(p) = cur {
                if Rc::ptr_eq(&p, scope) {
                    return true;
                }
                cur = parent_node(&p);
            }
            false
        }
        Combinator::AdjacentSibling => {
            next_element_sibling(scope).is_some_and(|n| Rc::ptr_eq(&n, node))
        }
        Combinator::GeneralSibling => {
            let mut cur = next_element_sibling(scope);
            while let Some(n) = cur {
                if Rc::ptr_eq(&n, node) {
                    return true;
                }
                cur = next_element_sibling(&n);
            }
            false
        }
    }
}

/// Right-to-left complex matching for `:has()` arguments: like
/// `matches_parts`, but when the leftmost compound matches, the
/// node it matched must stand in the leading relation to
/// `scope`. Recursive (no M206 memo — bounded semantics differ
/// from the unbounded prefix function).
fn matches_parts_bounded(
    node: &NodeRef,
    parts: &[(Option<veyra_css::Combinator>, CompoundSelector)],
    scope: &NodeRef,
    leading: veyra_css::Combinator,
    ctx: &mut MatchContext,
) -> bool {
    let Some((_, comp)) = parts.last() else { return false };
    if !matches_compound(node, comp, ctx) {
        return false;
    }
    if parts.len() == 1 {
        return in_relation(scope, node, leading);
    }
    let prefix = &parts[..parts.len() - 1];
    match parts[parts.len() - 1].0 {
        Some(veyra_css::Combinator::Child) => match parent_node(node) {
            Some(p) if p.borrow().is_element() => {
                matches_parts_bounded(&p, prefix, scope, leading, ctx)
            }
            _ => false,
        },
        Some(veyra_css::Combinator::Descendant) => {
            let mut cur = parent_node(node);
            while let Some(p) = cur {
                if p.borrow().is_element()
                    && matches_parts_bounded(&p, prefix, scope, leading, ctx)
                {
                    return true;
                }
                // Ancestors at/above the scope's parent cannot
                // satisfy the leading relation for the leftmost
                // compound (sibling forms anchor at scope's
                // siblings, whose parent is scope's parent).
                if parent_node(scope).is_some_and(|sp| Rc::ptr_eq(&p, &sp)) {
                    break;
                }
                cur = parent_node(&p);
            }
            false
        }
        Some(veyra_css::Combinator::AdjacentSibling) => {
            match previous_element_sibling_ctx(node, ctx) {
                Some(prev) => matches_parts_bounded(&prev, prefix, scope, leading, ctx),
                None => false,
            }
        }
        Some(veyra_css::Combinator::GeneralSibling) => {
            let mut cur = previous_element_sibling_ctx(node, ctx);
            while let Some(sib) = cur {
                if matches_parts_bounded(&sib, prefix, scope, leading, ctx) {
                    return true;
                }
                cur = previous_element_sibling_ctx(&sib, ctx);
            }
            false
        }
        None => false,
    }
}

fn previous_element_sibling(node: &NodeRef) -> Option<NodeRef> {
    let mut cur = previous_sibling(node);
    while let Some(n) = cur {
        if n.borrow().is_element() {
            return Some(n);
        }
        cur = previous_sibling(&n);
    }
    None
}

/// `previous_element_sibling` via the cached per-parent sibling
/// order (M206): O(1) after the first evaluation for a parent,
/// instead of `previous_sibling`'s O(siblings) position scan.
/// Falls back to the scan when the node is not among its parent's
/// element children.
fn previous_element_sibling_ctx(node: &NodeRef, ctx: &mut MatchContext) -> Option<NodeRef> {
    let parent = parent_node(node)?;
    let data = ctx.sibling_data(&parent);
    match data.index.get(&(Rc::as_ptr(node) as usize)) {
        // 1-based index; the preceding element is at idx - 2.
        Some(&idx) if idx >= 2 => Some(data.order[idx - 2].clone()),
        Some(_) => None,
        None => previous_element_sibling(node),
    }
}

pub fn matches_selector(node: &NodeRef, selector: &ComplexSelector) -> bool {
    matches_selector_ctx(node, selector, &mut MatchContext::new())
}

/// Same as `matches_selector`, sharing the per-pass sibling cache
/// in `ctx` (see `MatchContext`). Use this in loops over many
/// elements (style computation) — the plain version builds a fresh
/// cache per call.
pub fn matches_selector_ctx(node: &NodeRef, selector: &ComplexSelector, ctx: &mut MatchContext) -> bool {
    matches_parts(node, &selector.parts, ctx)
}

/// Match `node` against a slice of selector parts, right-to-left,
/// memoized in `ctx` (M206 H23, see `MatchContext::memo`).
/// Single-compound slices skip the memo: no combinator means no
/// backtracking, and they are the hot common case in style passes.
/// Taking a slice (not a `ComplexSelector`) lets the descendant /
/// sibling arms recurse on the prefix `&parts[..i]` WITHOUT
/// cloning the selector — the old `matches_prefix` built a
/// truncated `ComplexSelector` (`parts[..=end].to_vec()`, a deep
/// clone of every compound) per ancestor tested, which was the
/// style-compute hotspot on real pages (M45: 56% of
/// `computed_styles` on Wikipedia). The prefix slice shares the
/// base pointer of the full `parts` allocation, so
/// (base pointer, prefix length) identifies the prefix exactly
/// while the selector outlives the context.
fn matches_parts(
    node: &NodeRef,
    parts: &[(Option<veyra_css::Combinator>, CompoundSelector)],
    ctx: &mut MatchContext,
) -> bool {
    if parts.len() <= 1 {
        return matches_parts_uncached(node, parts, ctx);
    }
    let key = (parts.as_ptr() as usize, parts.len(), Rc::as_ptr(node) as usize);
    if let Some(&hit) = ctx.memo.get(&key) {
        return hit;
    }
    let result = matches_parts_uncached(node, parts, ctx);
    ctx.memo.insert(key, result);
    result
}

fn matches_parts_uncached(
    node: &NodeRef,
    parts: &[(Option<veyra_css::Combinator>, CompoundSelector)],
    ctx: &mut MatchContext,
) -> bool {
    if parts.is_empty() {
        return false;
    }
    // Right-to-left.
    let mut current = node.clone();
    let mut i = parts.len();
    loop {
        i -= 1;
        let (comb, comp) = &parts[i];
        if !matches_compound(&current, comp, ctx) {
            return false;
        }
        if i == 0 {
            return true;
        }
        let _ = comb;
        // Combinator connecting parts[i-1] -> parts[i] is stored on parts[i].
        let combinator = parts[i].0;
        match combinator {
            Some(veyra_css::Combinator::Descendant) => {
                // Lazy ancestor walk (M45): the first ancestor
                // matching the prefix wins. The old code collected
                // ALL ancestors into a `Vec` (cloning every `Rc`)
                // and then deep-cloned the selector prefix per
                // ancestor tested.
                let mut cur = parent_node(&current);
                let mut found = false;
                while let Some(p) = cur {
                    if p.borrow().is_element() && matches_parts(&p, &parts[..i], ctx) {
                        found = true;
                        break;
                    }
                    cur = parent_node(&p);
                }
                // The prefix match already verified the whole
                // prefix; done either way.
                return found;
            }
            Some(veyra_css::Combinator::Child) => {
                let Some(parent) = parent_node(&current) else { return false };
                if !parent.borrow().is_element() {
                    return false;
                }
                current = parent;
            }
            Some(veyra_css::Combinator::AdjacentSibling) => {
                let Some(prev) = previous_element_sibling_ctx(&current, ctx) else { return false };
                current = prev;
            }
            Some(veyra_css::Combinator::GeneralSibling) => {
                // Walk preceding element siblings nearest-first
                // (M45 order). M206: step through the cached
                // per-parent sibling order instead of chaining
                // `previous_sibling`, which rescans the parent's
                // children for the node's position on every step
                // — O(siblings) per step made this walk quadratic
                // per memoized state even with the H23 memo.
                if let Some(parent) = parent_node(&current) {
                    let data = ctx.sibling_data(&parent);
                    if let Some(&idx) = data.index.get(&(Rc::as_ptr(&current) as usize)) {
                        // `idx` is 1-based; preceding elements are
                        // order[..idx - 1], nearest last.
                        for j in (0..idx - 1).rev() {
                            let sib = data.order[j].clone();
                            if matches_parts(&sib, &parts[..i], ctx) {
                                return true;
                            }
                        }
                        return false;
                    }
                }
                // No parent / node not among the parent's element
                // children (inconsistent tree): old walk.
                let mut cur = previous_element_sibling(&current);
                while let Some(sib) = cur {
                    if matches_parts(&sib, &parts[..i], ctx) {
                        return true;
                    }
                    cur = previous_element_sibling(&sib);
                }
                return false;
            }
            None => return false,
        }
    }
}

pub fn matches_selector_list(node: &NodeRef, list: &SelectorList) -> bool {
    matches_selector_list_ctx(node, list, &mut MatchContext::new())
}

/// Same as `matches_selector_list`, sharing the per-pass sibling
/// cache in `ctx`. Use this in loops over many elements.
pub fn matches_selector_list_ctx(node: &NodeRef, list: &SelectorList, ctx: &mut MatchContext) -> bool {
    list.0.iter().any(|s| matches_selector_ctx(node, s, ctx))
}

/// Parse `selector` and test `node` against it — full selector syntax
/// (combinators, attribute selectors, pseudo-classes) via the CSS
/// parser + matcher. This is what `querySelector`/`querySelectorAll`
/// use (NOT the `query_selector_all_simple` subset in `veyra-dom`).
/// Returns the parse error for an invalid selector.
/// M200 A200-H20/H21: specificity of the selectors that
/// actually match `node` (max among matching), excluding
/// pseudo-element selectors (they target the pseudo-box, not
/// the element). None = no match.
pub fn matching_specificity(
    node: &NodeRef,
    list: &SelectorList,
    ctx: &mut MatchContext,
) -> Option<(u32, u32, u32)> {
    list.0.iter()
        .filter(|sel| sel.parts.last().map(|(_, c)| c.pseudo_element.is_none()).unwrap_or(false))
        .filter(|sel| matches_selector_ctx(node, sel, ctx))
        .map(|sel| sel.specificity())
        .max()
}

/// M222: specificity of matching `::backdrop` selectors.
pub fn backdrop_specificity(
    node: &NodeRef,
    list: &SelectorList,
    ctx: &mut MatchContext,
) -> Option<(u32, u32, u32)> {
    list.0.iter()
        .filter(|sel| matches_pseudo_element_ctx(node, sel, PseudoElement::Backdrop, ctx))
        .map(|sel| sel.specificity())
        .max()
}

fn matches_pseudo_element_ctx(node: &NodeRef, selector: &ComplexSelector, pseudo: PseudoElement, ctx: &mut MatchContext) -> bool {
    let Some(last) = selector.parts.last() else { return false; };
    if last.1.pseudo_element != Some(pseudo) { return false; }
    let mut stripped = selector.clone();
    if let Some(last_part) = stripped.parts.last_mut() { last_part.1.pseudo_element = None; }
    matches_selector_ctx(node, &stripped, ctx)
}

pub fn matches_selector_str(node: &NodeRef, selector: &str) -> Result<bool, CssError> {
    let list = SelectorList::parse(selector)?;
    Ok(matches_selector_list(node, &list))
}

pub fn matches_pseudo_element(node: &NodeRef, selector: &ComplexSelector, pseudo: PseudoElement) -> bool {
    let Some(last) = selector.parts.last() else {
        return false;
    };
    if last.1.pseudo_element != Some(pseudo) {
        return false;
    }
    // Match the selector ignoring its pseudo-element.
    let mut stripped = selector.clone();
    if let Some(last_part) = stripped.parts.last_mut() {
        last_part.1.pseudo_element = None;
    }
    matches_selector_ctx(node, &stripped, &mut MatchContext::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::{append_child, Node};

    fn build() -> (NodeRef, NodeRef, NodeRef, NodeRef, NodeRef, NodeRef) {
        // html > body > div#main.wrap > p.a, p.b, span
        let doc = Node::document();
        let html = Node::element("html");
        let body = Node::element("body");
        let div = Node::element("div");
        div.borrow_mut().set_attribute("id", "main");
        div.borrow_mut().set_attribute("class", "wrap");
        div.borrow_mut().set_attribute("data-x", "hello-world");
        let p1 = Node::element("p");
        p1.borrow_mut().set_attribute("class", "a");
        let p2 = Node::element("p");
        p2.borrow_mut().set_attribute("class", "b");
        let span = Node::element("span");
        append_child(&div, p1.clone()).unwrap();
        append_child(&div, p2.clone()).unwrap();
        append_child(&div, span.clone()).unwrap();
        append_child(&body, div.clone()).unwrap();
        append_child(&html, body.clone()).unwrap();
        append_child(&doc, html.clone()).unwrap();
        (doc, html, div, p1, p2, span)
    }

    fn matches(node: &NodeRef, sel: &str) -> bool {
        let list = SelectorList::parse(sel).unwrap();
        matches_selector_list(node, &list)
    }

    #[test]
    fn combinators() {
        let (_doc, html, div, p1, p2, span) = build();
        assert!(matches(&p1, "div p"));
        assert!(matches(&p1, "div > p"));
        assert!(matches(&p1, "body div > p.a"));
        assert!(!matches(&p1, "body > p"));
        assert!(matches(&p2, "p.a + p.b"));
        assert!(matches(&span, "p.a ~ span"));
        assert!(matches(&span, "p.b + span"));
        let _ = (html, div);
    }

    #[test]
    fn adjacent_is_immediate() {
        let (_doc, _, _, p1, _, span) = build();
        assert!(matches(&span, "p.b + span"));
        assert!(!matches(&span, "p.a + span"));
        assert!(matches(&p1, "div > p:first-child"));
    }

    #[test]
    fn attrs_and_pseudo() {
        let (_doc, html, div, p1, p2, span) = build();
        assert!(matches(&div, "#main.wrap[data-x^=\"hello\"]"));
        assert!(matches(&div, "[data-x$=\"world\"]"));
        assert!(matches(&div, "[data-x*=\"llo-wo\"]"));
        assert!(matches(&div, "[data-x]"));
        assert!(!matches(&div, "[data-x=\"hello\"]"));
        assert!(matches(&html, ":root"));
        assert!(!matches(&div, ":root"));
        assert!(matches(&p1, "p:nth-child(2n+1)"));
        assert!(!matches(&p2, "p:nth-child(2n+1)"));
        assert!(matches(&p2, "p:nth-child(2)"));
        assert!(matches(&p1, "p:not(.b)"));
        assert!(!matches(&p2, "p:not(.b)"));
        assert!(matches(&span, "span:last-child"));
        assert!(matches(&span, ":empty"));
        assert!(!matches(&div, ":empty"));
        let _ = p2;
    }

    /// M206 H23: `depth` nested divs under body (optionally wrapped
    /// in a section). Returns (doc, deepest div, all divs).
    fn nested_divs(depth: usize, with_section: bool) -> (NodeRef, NodeRef, Vec<NodeRef>) {
        let doc = Node::document();
        let html = Node::element("html");
        let body = Node::element("body");
        append_child(&html, body.clone()).unwrap();
        append_child(&doc, html).unwrap();
        let mut parent = body;
        if with_section {
            let section = Node::element("section");
            append_child(&parent, section.clone()).unwrap();
            parent = section;
        }
        let mut divs = Vec::new();
        for _ in 0..depth {
            let div = Node::element("div");
            append_child(&parent, div.clone()).unwrap();
            parent = div.clone();
            divs.push(div);
        }
        let deepest = divs.last().unwrap().clone();
        (doc, deepest, divs)
    }

    #[test]
    fn h23_descendant_match_and_no_match() {
        // No <section> anywhere: the leftmost compound never
        // matches — the H23 worst case. Result must stay false.
        let (_doc, deepest, divs) = nested_divs(200, false);
        assert!(!matches(&deepest, "section div div div div"));
        assert!(matches(&deepest, "body div div div div"));
        assert!(matches(&deepest, "div div div div div"));
        assert!(!matches(&divs[2], "div div div div div"));
        // Shared ctx over every div (the style-pass shape): memo
        // hits across top-level calls must not change results.
        let list = SelectorList::parse("section div div div div").unwrap();
        let mut ctx = MatchContext::new();
        for div in &divs {
            assert!(!matches_selector_list_ctx(div, &list, &mut ctx));
        }
        // With a section ancestor the same selector matches.
        let (_doc2, deepest2, _divs2) = nested_divs(200, true);
        assert!(matches(&deepest2, "section div div div div"));
        assert!(!matches(&deepest2, "article div div div div"));
    }

    #[test]
    fn h23_general_sibling_match_and_no_match() {
        // 200 sibling divs, no section: `~` backtracking worst case.
        let doc = Node::document();
        let body = Node::element("body");
        append_child(&doc, body.clone()).unwrap();
        let mut divs = Vec::new();
        for _ in 0..200 {
            let div = Node::element("div");
            append_child(&body, div.clone()).unwrap();
            divs.push(div);
        }
        let last = divs.last().unwrap();
        assert!(!matches(last, "section ~ div ~ div ~ div ~ div"));
        assert!(matches(last, "div ~ div ~ div ~ div ~ div"));
        assert!(!matches(&divs[3], "div ~ div ~ div ~ div ~ div"));
        // Mixed combinators still exact.
        assert!(matches(last, "body > div ~ div"));
        assert!(!matches(last, "section > div ~ div"));
        // Section as first sibling: now it matches.
        let doc2 = Node::document();
        let body2 = Node::element("body");
        append_child(&doc2, body2.clone()).unwrap();
        append_child(&body2, Node::element("section")).unwrap();
        let mut last2 = body2.clone();
        for _ in 0..200 {
            let div = Node::element("div");
            append_child(&body2, div.clone()).unwrap();
            last2 = div;
        }
        assert!(matches(&last2, "section ~ div ~ div ~ div ~ div"));
    }

    #[test]
    fn h23_memo_key_separates_selectors_sharing_ctx() {
        // Two distinct selector objects, one shared ctx, same node,
        // same prefix lengths: identity is part of the key, so the
        // false result for one must not poison the other.
        let (_doc, deepest, _divs) = nested_divs(50, false);
        let no = SelectorList::parse("section div div div").unwrap();
        let yes = SelectorList::parse("body div div div").unwrap();
        let mut ctx = MatchContext::new();
        for _ in 0..2 {
            assert!(!matches_selector_list_ctx(&deepest, &no, &mut ctx));
            assert!(matches_selector_list_ctx(&deepest, &yes, &mut ctx));
        }
    }

    #[test]
    fn h23_no_match_backtracking_is_fast() {
        // Perf gate: without the memo these are O(n^(k+1)) —
        // ~C(200,4) compound tests, seconds. With it, each
        // (prefix, node) state is computed once: milliseconds.
        // 250 ms is >50x headroom over the memoized time and far
        // below the unmemoized time.
        let (_doc, deepest, divs) = nested_divs(200, false);
        let list = SelectorList::parse("section div div div div").unwrap();
        // Fresh-ctx single call (querySelector shape).
        let t = std::time::Instant::now();
        assert!(!matches_selector_list(&deepest, &list));
        let fresh = t.elapsed();
        eprintln!("h23 descendant fresh-ctx no-match: {fresh:?}");
        assert!(fresh < std::time::Duration::from_millis(250), "descendant fresh-ctx took {fresh:?}");
        // Shared ctx over all 200 divs (style-pass shape).
        let mut ctx = MatchContext::new();
        let t = std::time::Instant::now();
        for div in &divs {
            assert!(!matches_selector_list_ctx(div, &list, &mut ctx));
        }
        let shared = t.elapsed();
        eprintln!("h23 descendant shared-ctx x200 no-match: {shared:?}");
        assert!(shared < std::time::Duration::from_millis(250), "descendant shared-ctx took {shared:?}");

        // General-sibling variant: 200 sibling divs, no section.
        let doc2 = Node::document();
        let body = Node::element("body");
        append_child(&doc2, body.clone()).unwrap();
        let mut last = body.clone();
        for _ in 0..200 {
            let div = Node::element("div");
            append_child(&body, div.clone()).unwrap();
            last = div;
        }
        let sib_list = SelectorList::parse("section ~ div ~ div ~ div ~ div").unwrap();
        let t = std::time::Instant::now();
        assert!(!matches_selector_list(&last, &sib_list));
        let sib = t.elapsed();
        eprintln!("h23 general-sibling fresh-ctx no-match: {sib:?}");
        assert!(sib < std::time::Duration::from_millis(250), "general-sibling took {sib:?}");
    }

    #[test]
    fn m264_functional_and_state_pseudos() {
        let (_doc, _html, div, p1, p2, span) = build();
        // :is/:where/:not complex + list
        assert!(matches(&p1, ":is(p.a, span)"));
        assert!(matches(&span, ":where(p.a, span)"));
        assert!(!matches(&p2, ":is(p.a, span)"));
        assert!(matches(&p1, "p:not(.b, .c)"));
        assert!(!matches(&p1, "p:not(div > .a)"));
        assert!(matches(&p2, "p:not(div > .a)"));
        // :has relative forms
        assert!(matches(&div, "div:has(> p.a)"));
        assert!(matches(&div, "div:has(span)"));
        assert!(!matches(&div, "div:has(> table)"));
        assert!(matches(&p1, "p:has(+ p.b)"));
        assert!(matches(&p1, "p:has(~ span)"));
        assert!(matches(&p2, "p:has(+ span)"));
        assert!(!matches(&p1, "p:has(+ span)"));
        assert!(matches(&div, "div:has(> p .x, > span)"));
        // structural additions
        assert!(matches(&span, "span:only-of-type"));
        assert!(!matches(&p1, "p:only-of-type"));
        assert!(matches(&p2, "p:nth-last-of-type(1)"));
        assert!(matches(&p1, "p:nth-last-of-type(2)"));
        // interaction flags
        p1.borrow_mut().focused = true;
        p1.borrow_mut().focus_visible = true;
        div.borrow_mut().focus_within = true;
        span.borrow_mut().hover = true;
        assert!(matches(&p1, ":focus:focus-visible"));
        assert!(matches(&div, ":focus-within"));
        assert!(!matches(&p2, ":focus-within"));
        assert!(matches(&span, ":hover"));
        assert!(!matches(&span, ":active"));
        // lang/dir/link/target
        div.borrow_mut().set_attribute("lang", "en-US");
        assert!(matches(&p1, ":lang(en)"));
        assert!(!matches(&p1, ":lang(fr)"));
        assert!(matches(&p1, ":dir(ltr)"));
        assert!(!matches(&p1, ":dir(rtl)"));
    }

    #[test]
    fn matches_selector_str_parses_and_matches() {
        let (_doc, _html, div, p1, _p2, _span) = build();
        assert!(matches_selector_str(&p1, "div > p.a").unwrap());
        assert!(!matches_selector_str(&p1, "div > p.b").unwrap());
        assert!(matches_selector_str(&div, "#main.wrap[data-x]").unwrap());
        assert!(matches_selector_str(&p1, "p:first-child").unwrap());
        assert!(matches_selector_str(&p1, "div p, span").unwrap());
        assert!(matches_selector_str(&p1, "div | span").is_err());
        assert!(matches_selector_str(&p1, "div:unknown").is_err());
    }
}
