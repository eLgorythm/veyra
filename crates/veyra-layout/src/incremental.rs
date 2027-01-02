//! M275: incremental layout — clean-subtree transplant.
//!
//! The all-or-nothing layout cache (audit High, 2027-01-02)
//! rebuilt and re-laid-out the whole tree on any mutation.
//! This module keeps the existing full-layout algorithm as the
//! only layout implementation, but lets `layout_node` reuse a
//! previously laid-out subtree when — and only when — every
//! input that can affect its internal geometry is provably
//! unchanged:
//!
//! - the subtree fingerprint (structure, shared computed-style
//!   identity, text, DOM attributes/flags layout reads,
//!   intrinsic image size), computed bottom-up once per pass;
//! - the layout inputs at the subtree root (containing-block
//!   size, constraints, parent font/weight, size overrides,
//!   forced-origin presence, viewport, root font size,
//!   text-measurer identity probe). Forced origins themselves
//!   are pure translation and are shifted, not keyed.
//!
//! A hit clones the cached subtree and translates it by the
//! containing-block origin delta. The cached clone is taken at
//! `layout_node` exit — before relative-position shifts and
//! anchor resolution — so those final passes apply exactly
//! once, exactly as on a fresh layout. Callers that shift or
//! mutate the node after `layout_node` returns (flex/grid
//! alignment, bottom-anchored abs, modal centering) operate
//! on the transplant, never on the cache entry.
//!
//! Blocked subtrees (never transplanted): any subtree with a
//! strict-descendant `position: fixed` box (viewport
//! containing block — translation would move it), or a strict-
//! descendant `position: absolute` box with no positioned
//! ancestor inside the subtree (its containing block is
//! outside, so its geometry is not a function of the subtree
//! inputs). The abs/fixed box itself may still be reused at
//! its own `layout_node` entry, where the caller supplies the
//! resolved containing block as an input.
//!
//! Style mutation during layout (margin-collapse / abs
//! auto-margin zeroing via copy-on-write) changes the subtree
//! root's style content identity before entry; that identity
//! is part of the key, so a mutated entry can only hit an
//! identically mutated cached entry. Fingerprints hash style
//! CONTENT (`style_identity`, memoized per style object),
//! not Rc identity — the style sharing cache does not
//! guarantee the same Rc across recomputes.
//!
//! Headless-lite (M273) is untouched: reuse happens only
//! inside a layout pass that a forced boundary already
//! triggered. Nothing here schedules layout eagerly.
//!
//! `layout_document` (the free function) never uses the
//! cache: it stays the full-layout oracle.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use veyra_dom::NodeKind;

use crate::text::TextMeasurer;
use crate::tree::{LayoutNode, Position};

/// Minimum subtree size worth transplanting (a lone leaf box
/// is cheaper to lay out than to clone).
pub(crate) const MIN_REUSE_NODES: u32 = 2;
/// Largest subtree stored (bounds clone cost + cache memory;
/// the document root of a big page is never stored whole).
pub(crate) const MAX_REUSE_NODES: u32 = 4096;
/// Entry cap; exceeding it clears the cache (generational —
/// correctness-neutral, one cold pass).
pub(crate) const MAX_CACHE_ENTRIES: usize = 8192;
/// Total cached-node cap: cached clones pin their styles, so
/// the cache's memory is bounded by nodes, not just entries.
pub(crate) const MAX_CACHED_NODES: u64 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ReuseKey {
    fp: (u64, u64),
    inputs: u64,
}

struct CachedSubtree {
    node: LayoutNode,
    cb_origin: (f32, f32),
    forced_xy: Option<(f32, f32)>,
    forced_y: Option<f32>,
}

/// Per-pass + cumulative reuse accounting (metrics surface).
#[derive(Debug, Default, Clone, Copy)]
pub struct ReuseStats {
    pub hits: u64,
    pub misses: u64,
    pub reused_nodes: u64,
    pub reused_subtrees: u64,
    pub stored: u64,
}

#[derive(Default)]
pub struct ReuseCache {
    map: HashMap<ReuseKey, CachedSubtree>,
    cached_nodes: u64,
    /// Memoized `style_identity` by style Rc address. The
    /// `Weak` guards against address recycling: a dead entry
    /// never matches a new allocation at the same address.
    style_memo: HashMap<usize, (std::rc::Weak<veyra_style::ComputedStyle>, u64)>,
    /// Stats of the most recent layout pass.
    pub last: ReuseStats,
    /// Cumulative stats since creation / last clear.
    pub total: ReuseStats,
}

impl ReuseCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        self.map.clear();
        self.cached_nodes = 0;
        self.style_memo.clear();
        self.last = ReuseStats::default();
        self.total = ReuseStats::default();
    }
    /// Content identity of a computed style, memoized by Rc
    /// address (styles are shared heavily; the identity sort
    /// is paid once per distinct style object).
    pub(crate) fn style_identity(&mut self, style: &Rc<veyra_style::ComputedStyle>) -> u64 {
        let ptr = Rc::as_ptr(style) as usize;
        if let Some((weak, id)) = self.style_memo.get(&ptr) {
            if weak.upgrade().is_some_and(|alive| Rc::ptr_eq(&alive, style)) {
                return *id;
            }
        }
        let id = veyra_style::style_identity(style);
        if self.style_memo.len() >= MAX_CACHE_ENTRIES {
            self.style_memo.clear();
        }
        self.style_memo.insert(ptr, (Rc::downgrade(style), id));
        id
    }
    pub fn entries(&self) -> usize {
        self.map.len()
    }
    pub(crate) fn begin_pass(&mut self) {
        self.last = ReuseStats::default();
    }
    fn bump(&mut self, f: impl Fn(&mut ReuseStats)) {
        f(&mut self.last);
        f(&mut self.total);
    }
    /// Look up a clean subtree; on hit returns the transplant
    /// already translated to the new containing-block origin.
    pub(crate) fn take(
        &mut self,
        key: ReuseKey,
        cb_origin: (f32, f32),
        forced_xy: Option<(f32, f32)>,
        forced_y: Option<f32>,
    ) -> Option<LayoutNode> {
        let cached = self.map.get(&key)?;
        let mut node = cached.node.clone();
        // Origin is pure translation, never a geometry input:
        // shift by the forced-origin delta when the caller
        // forced one, else by the containing-block delta.
        let dx = match (forced_xy, cached.forced_xy) {
            (Some(n), Some(o)) => n.0 - o.0,
            _ => cb_origin.0 - cached.cb_origin.0,
        };
        let dy = match (forced_xy, cached.forced_xy) {
            (Some(n), Some(o)) => n.1 - o.1,
            _ => match (forced_y, cached.forced_y) {
                (Some(n), Some(o)) => n - o,
                _ => cb_origin.1 - cached.cb_origin.1,
            },
        };
        if dx != 0.0 || dy != 0.0 {
            node.shift_subtree_except_fixed(dx, dy);
        }
        let nodes = node.reuse_nodes as u64;
        self.bump(|s| {
            s.hits += 1;
            s.reused_subtrees += 1;
            s.reused_nodes += nodes;
        });
        Some(node)
    }
    pub(crate) fn note_miss(&mut self) {
        self.bump(|s| s.misses += 1);
    }
    pub(crate) fn store(
        &mut self,
        key: ReuseKey,
        node: &LayoutNode,
        cb_origin: (f32, f32),
        forced_xy: Option<(f32, f32)>,
        forced_y: Option<f32>,
    ) {
        if !self.map.contains_key(&key)
            && (self.map.len() >= MAX_CACHE_ENTRIES
                || self.cached_nodes + node.reuse_nodes as u64 > MAX_CACHED_NODES)
        {
            self.map.clear();
            self.cached_nodes = 0;
        }
        if let Some(old) = self.map.insert(
            key,
            CachedSubtree { node: node.clone(), cb_origin, forced_xy, forced_y },
        ) {
            self.cached_nodes -= old.node.reuse_nodes as u64;
        }
        self.cached_nodes += node.reuse_nodes as u64;
        self.bump(|s| s.stored += 1);
    }
}

/// Two independent 64-bit hashes of the same byte stream
/// (FNV-1a + SipHash via `DefaultHasher`): a fingerprint
/// collision needs both to collide.
struct DualHasher {
    fnv: u64,
    sip: DefaultHasher,
}
impl DualHasher {
    fn new() -> Self {
        DualHasher { fnv: 0xcbf2_9ce4_8422_2325, sip: DefaultHasher::new() }
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.fnv ^= b as u64;
            self.fnv = self.fnv.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.sip.write(bytes);
    }
    fn u64(&mut self, v: u64) {
        self.write(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u64(s.len() as u64);
        self.write(s.as_bytes());
    }
    fn finish(&self) -> (u64, u64) {
        (self.fnv, self.sip.finish())
    }
}

/// Bottom-up fingerprint annotation. Fills `reuse_fp`,
/// `reuse_nodes`, `reuse_blocked` on every node. Runs once
/// per layout pass over the freshly built tree (O(n), no
/// text measurement, no style resolution).
pub(crate) fn annotate(root: &mut LayoutNode, cache: &mut ReuseCache) {
    fn walk(node: &mut LayoutNode, ancestor_positioned: bool, cache: &mut ReuseCache) {
        let self_positioned = node.position != Position::Static;
        for child in &mut node.children {
            walk(child, ancestor_positioned || self_positioned, cache);
        }
        let mut h = DualHasher::new();
        h.u64(node.display as u64);
        h.u64(node.position as u64);
        h.u64(node.z_index.map(|z| z as i64 as u64).unwrap_or(u64::MAX));
        h.u64(node.creates_bfc as u64);
        h.u64(node.is_anonymous as u64);
        // Computed-style CONTENT identity (not Rc identity:
        // the sharing cache does not guarantee the same Rc
        // across recomputes when :has-observable hashes move).
        // Memoized per style object in the cache.
        let style_id = cache.style_identity(&node.style);
        h.u64(style_id);
        match &node.text {
            Some(t) => {
                h.u64(1);
                h.str(t);
            }
            None => h.u64(0),
        }
        match node.intrinsic_size {
            Some((w, hh)) => {
                h.u64(1);
                h.u64(w as u64);
                h.u64(hh as u64);
            }
            None => h.u64(0),
        }
        // DOM inputs layout reads directly (attributes for
        // replaced/form/frameset sizing, top-layer flags).
        match &node.node {
            Some(dom) => {
                h.u64(Rc::as_ptr(dom) as usize as u64);
                let borrowed = dom.borrow();
                h.u64(borrowed.dialog_modal as u64);
                h.u64(borrowed.popover_open as u64);
                h.u64(borrowed.fullscreen as u64);
                if let NodeKind::Element(el) = &borrowed.kind {
                    h.str(&el.tag);
                    h.u64(el.attributes.len() as u64);
                    for attr in &el.attributes {
                        h.str(&attr.name);
                        h.str(&attr.value);
                    }
                }
            }
            None => h.u64(0),
        }
        let mut nodes: u32 = 1;
        let mut blocked = false;
        for child in &node.children {
            h.u64(child.reuse_fp.0);
            h.u64(child.reuse_fp.1);
            nodes += child.reuse_nodes;
            if child.reuse_blocked {
                blocked = true;
            }
            // Strict-descendant out-of-flow boxes whose
            // containing block is outside this subtree.
            match child.position {
                Position::Fixed => blocked = true,
                Position::Absolute if !(ancestor_positioned || self_positioned) => {
                    blocked = true;
                }
                _ => {}
            }
        }
        node.reuse_fp = h.finish();
        node.reuse_nodes = nodes;
        node.reuse_blocked = blocked;
    }
    walk(root, false, cache);
}

/// Identity probe for a text measurer: layout geometry is a
/// function of the measurer, so reuse across measurer kinds
/// (fallback estimator vs real fonts vs fixed test measurer)
/// must miss. Probing a few measurements distinguishes the
/// implementations in tree without a trait change.
pub(crate) fn measurer_id(measurer: &dyn TextMeasurer) -> u64 {
    let mut h = DefaultHasher::new();
    for (text, size, family, weight) in [
        ("Incremental layout probe 0123456789", 16.0, "sans-serif", 400u16),
        ("Www iii mmm", 20.0, "serif", 700),
        ("a", 13.5, "monospace", 400),
    ] {
        measurer.measure_text(text, size, family, weight).to_bits().hash(&mut h);
    }
    measurer.line_height(16.0).to_bits().hash(&mut h);
    measurer.baseline_offset(16.0).to_bits().hash(&mut h);
    h.finish()
}

/// Hash of every scalar input `layout_node` geometry depends
/// on besides the subtree itself. Origins enter only as
/// deltas from the containing-block origin (translation is
/// handled by shifting the transplant).
#[allow(clippy::too_many_arguments)]
pub(crate) fn inputs_hash(
    cb_content_w: f32,
    cb_content_h: f32,
    positioned_w: f32,
    positioned_h: f32,
    avail_w: f32,
    avail_h: Option<f32>,
    parent_font_size: f32,
    parent_weight: u16,
    override_w: Option<f32>,
    override_h: Option<f32>,
    forced_xy_present: bool,
    forced_y_present: bool,
    viewport_w: f32,
    viewport_h: f32,
    root_font_size: f32,
    style_identity: u64,
    measurer: u64,
) -> u64 {
    let mut h = DefaultHasher::new();
    for v in [
        cb_content_w, cb_content_h, positioned_w, positioned_h, avail_w,
        parent_font_size, viewport_w, viewport_h, root_font_size,
    ] {
        v.to_bits().hash(&mut h);
    }
    for v in [avail_h, override_w, override_h] {
        match v {
            Some(x) => {
                1u8.hash(&mut h);
                x.to_bits().hash(&mut h);
            }
            None => 0u8.hash(&mut h),
        }
    }
    // Forced origins are translation only (see `take`):
    // presence is keyed, values are not.
    forced_xy_present.hash(&mut h);
    forced_y_present.hash(&mut h);
    parent_weight.hash(&mut h);
    style_identity.hash(&mut h);
    measurer.hash(&mut h);
    h.finish()
}

pub(crate) fn make_key(fp: (u64, u64), inputs: u64) -> ReuseKey {
    ReuseKey { fp, inputs }
}

/// Eligibility gate shared by lookup and store.
pub(crate) fn eligible(node: &LayoutNode) -> bool {
    node.reuse_fp != (0, 0)
        && !node.reuse_blocked
        && (MIN_REUSE_NODES..=MAX_REUSE_NODES).contains(&node.reuse_nodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::LayoutSize;
    use crate::layout::{layout_document, LayoutEngine};
    use crate::text::FixedMeasurer;
    use crate::tree::LayoutTree;
    use std::collections::HashMap;
    use veyra_dom::traversal::get_elements_by_tag_name;
    use veyra_style::StyleEngine;

    fn rows_html(n: usize, changed: Option<usize>) -> String {
        let mut s = String::from("<body style='margin:0'>");
        for i in 0..n {
            let h = if changed == Some(i) { 30 } else { 20 };
            s.push_str(&format!(
                "<div id='r{i}' style='height:{h}px'><span>row {i} text</span></div>"
            ));
        }
        s.push_str("</body>");
        s
    }

    fn geometry_by_id(tree: &LayoutTree) -> HashMap<String, (f32, f32, f32, f32)> {
        fn walk(node: &LayoutNode, out: &mut HashMap<String, (f32, f32, f32, f32)>) {
            if let Some(dom) = &node.node {
                if let Some(id) = dom.borrow().get_attribute("id") {
                    let b = node.border_box();
                    out.insert(id.to_string(), (b.x, b.y, b.width, b.height));
                }
            }
            for c in &node.children {
                walk(c, out);
            }
        }
        let mut out = HashMap::new();
        if let Some(root) = &tree.root {
            walk(root, &mut out);
        }
        out
    }

    #[test]
    fn incremental_matches_full_after_small_mutation() {
        // Oracle: incremental (engine + reuse cache) geometry
        // must equal full layout (layout_document, no cache)
        // after one row changes height and every later row
        // shifts down.
        let doc = veyra_html::parse_document(&rows_html(40, None)).document;
        let mut style_engine = StyleEngine::new();
        let styles = style_engine.compute(&doc);
        let mut engine = LayoutEngine::new(LayoutSize::new(800.0, 600.0));
        engine.layout(&doc, &styles, style_engine.version, &FixedMeasurer(0.5));
        let first = geometry_by_id(engine.tree().unwrap());
        assert_eq!(first["r39"].1, 39.0 * 20.0);

        // Mutate one row in place (same document).
        let divs = get_elements_by_tag_name(&doc.root, "div");
        divs[5].borrow_mut().set_attribute("style", "height:30px");
        style_engine.mark_dirty();
        let styles2 = style_engine.compute(&doc);
        engine.mark_dirty();
        engine.layout(&doc, &styles2, style_engine.version, &FixedMeasurer(0.5));
        let incremental = geometry_by_id(engine.tree().unwrap());
        let stats = engine.reuse_stats();
        assert!(stats.hits > 0, "expected subtree reuse, got {stats:?}");
        assert!(
            stats.reused_nodes >= 60,
            "most rows should be transplanted, got {stats:?}"
        );

        let full_tree = layout_document(
            &doc,
            &styles2,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let full = geometry_by_id(&full_tree);
        assert_eq!(incremental.len(), full.len());
        for (id, rect) in &full {
            let got = incremental[id];
            assert!(
                (got.0 - rect.0).abs() < 0.01
                    && (got.1 - rect.1).abs() < 0.01
                    && (got.2 - rect.2).abs() < 0.01
                    && (got.3 - rect.3).abs() < 0.01,
                "{id}: incremental {got:?} != full {rect:?}"
            );
        }
        assert_eq!(incremental["r39"].1, 39.0 * 20.0 + 10.0);
    }

    #[test]
    fn abs_descendant_subtree_not_transplanted_but_correct() {
        // A subtree containing an abs box with an external
        // containing block is blocked; geometry must still
        // match full layout after a sibling grows.
        let html = "<body style='margin:0'>\
            <div id='a' style='height:20px'></div>\
            <div id='wrap'><div id='abs' style='position:absolute;top:5px;left:7px;width:10px;height:10px'></div><div id='in' style='height:15px'></div></div>\
            </body>";
        let doc = veyra_html::parse_document(html).document;
        let mut style_engine = StyleEngine::new();
        let styles = style_engine.compute(&doc);
        let mut engine = LayoutEngine::new(LayoutSize::new(800.0, 600.0));
        engine.layout(&doc, &styles, style_engine.version, &FixedMeasurer(0.5));
        let divs = get_elements_by_tag_name(&doc.root, "div");
        divs[0].borrow_mut().set_attribute("style", "height:60px");
        style_engine.mark_dirty();
        let styles2 = style_engine.compute(&doc);
        engine.mark_dirty();
        engine.layout(&doc, &styles2, style_engine.version, &FixedMeasurer(0.5));
        let incremental = geometry_by_id(engine.tree().unwrap());
        let full_tree = layout_document(
            &doc,
            &styles2,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let full = geometry_by_id(&full_tree);
        for (id, rect) in &full {
            let got = incremental[id];
            assert!(
                (got.0 - rect.0).abs() < 0.01 && (got.1 - rect.1).abs() < 0.01,
                "{id}: incremental {got:?} != full {rect:?}"
            );
        }
        // #in shifted by the grown sibling; #abs stayed at its
        // containing-block offset.
        assert_eq!(incremental["in"].1, 60.0);
        assert_eq!(incremental["abs"].1, 5.0);
    }

    #[test]
    fn measurer_change_misses() {
        let doc = veyra_html::parse_document(&rows_html(10, None)).document;
        let mut style_engine = StyleEngine::new();
        let styles = style_engine.compute(&doc);
        let mut engine = LayoutEngine::new(LayoutSize::new(800.0, 600.0));
        engine.layout(&doc, &styles, style_engine.version, &FixedMeasurer(0.5));
        engine.mark_dirty();
        engine.layout(&doc, &styles, style_engine.version, &FixedMeasurer(1.0));
        assert_eq!(engine.reuse_stats().hits, 0);
    }
}
