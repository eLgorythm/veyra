//! Live ranges (M236): the DOM Standard boundary-point
//! adjustment steps, run from the central mutation primitives
//! in `node.rs` (`append_child` / `insert_before` /
//! `remove_child` / `detach`) plus the character-data hooks
//! the JS bindings call (`replace_data`, `split_text`,
//! `normalize`).
//!
//! A `LiveRangeState` is the shared state behind one JS
//! `Range` object (and behind the document `Selection` —
//! `addRange` stores the SAME state, no clone). Every created
//! range registers a `Weak` here; each hook iterates the
//! registry eagerly (the Servo/Lightpanda shape — no per-node
//! index) and prunes dead entries. The registry is
//! thread-local: Veyra's DOM is single-threaded (`Rc` tree),
//! and ranges from other documents simply never match a hook's
//! nodes (identity comparisons only).
//!
//! Offsets: child indices for element/document containers,
//! UTF-16 code units for character-data containers (the DOM
//! Standard boundary-point model). `utf16_len` /
//! `slice_utf16` are the conversion edge; a boundary inside a
//! surrogate pair slices lossily (U+FFFD) because a Rust
//! `String` cannot hold a lone surrogate — documented
//! deviation, boundary VALUES still round-trip exactly.
//!
//! `suppress` exists for `Range.extractContents`: contained
//! nodes MOVE into the fragment, and live ranges inside them
//! must follow the node, not relocate to the removal point
//! (the pre-remove step would do the latter). Delete keeps
//! hooks live — relocation to the deletion point is the spec
//! outcome there.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::node::{parent_node, NodeKind, NodeRef};

/// Boundary pair of one live range. `changed` is set by every
/// hook that moves a boundary; the JS layer reads+clears it to
/// decide whether the document selection needs a
/// `selectionchange` (weak Range→Selection back-reference:
/// the selection holds this same state, so a hook moving it
/// is observable without a back-pointer).
#[derive(Debug, Clone)]
pub struct LiveRangeState {
    pub start: NodeRef,
    pub start_offset: usize,
    pub end: NodeRef,
    pub end_offset: usize,
    pub changed: bool,
}

pub type LiveRangeRef = Rc<RefCell<LiveRangeState>>;

thread_local! {
    static REGISTRY: RefCell<Vec<Weak<RefCell<LiveRangeState>>>> =
        const { RefCell::new(Vec::new()) };
    static SUPPRESS_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Create + register a live range.
pub fn new_live_range(
    start: NodeRef,
    start_offset: usize,
    end: NodeRef,
    end_offset: usize,
) -> LiveRangeRef {
    let range = Rc::new(RefCell::new(LiveRangeState {
        start,
        start_offset,
        end,
        end_offset,
        changed: false,
    }));
    REGISTRY.with(|registry| registry.borrow_mut().push(Rc::downgrade(&range)));
    range
}

/// Register an existing state (Selection-created ranges).
pub fn register(range: &LiveRangeRef) {
    REGISTRY.with(|registry| registry.borrow_mut().push(Rc::downgrade(range)));
}

/// RAII guard: hooks are no-ops while alive (extractContents
/// node moves). Nesting-safe.
pub struct SuppressGuard;

pub fn suppress() -> SuppressGuard {
    SUPPRESS_DEPTH.with(|d| d.set(d.get() + 1));
    SuppressGuard
}

impl Drop for SuppressGuard {
    fn drop(&mut self) {
        SUPPRESS_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

fn suppressed() -> bool {
    SUPPRESS_DEPTH.with(|d| d.get() > 0)
}

/// Iterate live ranges, pruning dead weaks. The callback
/// mutates one range at a time; ranges whose state is already
/// borrowed (the operated range inside its own method) are
/// skipped via `try_borrow_mut` — the operating method is
/// responsible for its own boundary outcome, per spec.
fn for_each_range(mut f: impl FnMut(&mut LiveRangeState)) {
    if suppressed() {
        return;
    }
    // Fast path: no live ranges ever registered (parser,
    // layout clones) — one thread-local read, no allocation.
    if REGISTRY.with(|registry| registry.borrow().is_empty()) {
        return;
    }
    let ranges: Vec<LiveRangeRef> = REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        registry.retain(|weak| weak.strong_count() > 0);
        registry.iter().filter_map(|weak| weak.upgrade()).collect()
    });
    for range in ranges {
        if let Ok(mut state) = range.try_borrow_mut() {
            f(&mut state);
        }
    }
}

fn is_inclusive_descendant(node: &NodeRef, ancestor: &NodeRef) -> bool {
    let mut current = Some(node.clone());
    while let Some(candidate) = current {
        if Rc::ptr_eq(&candidate, ancestor) {
            return true;
        }
        current = parent_node(&candidate);
    }
    false
}

fn adjust_boundary_insert(container: &mut NodeRef, offset: &mut usize, parent: &NodeRef, index: usize, count: usize, changed: &mut bool) {
    if Rc::ptr_eq(container, parent) && *offset > index {
        *offset += count;
        *changed = true;
    }
}

/// DOM "insert" live-range step: `count` nodes inserted into
/// `parent` at child `index`.
pub fn on_insert(parent: &NodeRef, index: usize, count: usize) {
    if count == 0 {
        return;
    }
    for_each_range(|range| {
        let mut changed = false;
        adjust_boundary_insert(&mut range.start, &mut range.start_offset, parent, index, count, &mut changed);
        adjust_boundary_insert(&mut range.end, &mut range.end_offset, parent, index, count, &mut changed);
        if changed {
            range.changed = true;
        }
    });
}

fn adjust_boundary_pre_remove(
    container: &mut NodeRef,
    offset: &mut usize,
    parent: &NodeRef,
    index: usize,
    removed: &NodeRef,
    changed: &mut bool,
) {
    if is_inclusive_descendant(container, removed) {
        *container = parent.clone();
        *offset = index;
        *changed = true;
    } else if Rc::ptr_eq(container, parent) && *offset > index {
        *offset -= 1;
        *changed = true;
    }
}

/// DOM "pre-remove" live-range step: `removed` is about to
/// leave `parent` from child `index`.
pub fn on_pre_remove(parent: &NodeRef, index: usize, removed: &NodeRef) {
    for_each_range(|range| {
        let mut changed = false;
        adjust_boundary_pre_remove(&mut range.start, &mut range.start_offset, parent, index, removed, &mut changed);
        adjust_boundary_pre_remove(&mut range.end, &mut range.end_offset, parent, index, removed, &mut changed);
        if changed {
            range.changed = true;
        }
    });
}

fn adjust_boundary_replace_data(
    container: &NodeRef,
    offset: &mut usize,
    node: &NodeRef,
    at: usize,
    count: usize,
    new_len: usize,
    changed: &mut bool,
) {
    if !Rc::ptr_eq(container, node) {
        return;
    }
    if *offset > at + count {
        *offset = *offset - count + new_len;
        *changed = true;
    } else if *offset > at {
        *offset = at + new_len;
        *changed = true;
    }
}

/// DOM "replace data" live-range step: in character-data
/// `node`, `count` UTF-16 units at `at` replaced by
/// `new_len` units.
pub fn on_replace_data(node: &NodeRef, at: usize, count: usize, new_len: usize) {
    for_each_range(|range| {
        let mut changed = false;
        adjust_boundary_replace_data(&range.start, &mut range.start_offset, node, at, count, new_len, &mut changed);
        adjust_boundary_replace_data(&range.end, &mut range.end_offset, node, at, count, new_len, &mut changed);
        if changed {
            range.changed = true;
        }
    });
}

fn adjust_boundary_split(
    container: &mut NodeRef,
    offset: &mut usize,
    node: &NodeRef,
    at: usize,
    new_node: &NodeRef,
    parent: Option<&NodeRef>,
    index: Option<usize>,
    changed: &mut bool,
) {
    if Rc::ptr_eq(container, node) && *offset > at {
        *container = new_node.clone();
        *offset -= at;
        *changed = true;
    } else if let (Some(parent), Some(index)) = (parent, index) {
        if Rc::ptr_eq(container, parent) && *offset == index + 1 {
            *offset += 1;
            *changed = true;
        }
    }
}

/// DOM `splitText` live-range step: `node` split at UTF-16
/// `at`, tail moved to `new_node` (already inserted after
/// `node`, or about to be — `parent`/`index` describe
/// `node`'s position BEFORE insertion; the insert hook must
/// NOT also run for the tail or parent boundaries would
/// shift twice).
pub fn on_split(node: &NodeRef, at: usize, new_node: &NodeRef) {
    let parent = parent_node(node);
    let index = parent.as_ref().and_then(|p| {
        p.borrow()
            .children
            .iter()
            .position(|c| Rc::ptr_eq(c, node))
    });
    for_each_range(|range| {
        let mut changed = false;
        adjust_boundary_split(&mut range.start, &mut range.start_offset, node, at, new_node, parent.as_ref(), index, &mut changed);
        adjust_boundary_split(&mut range.end, &mut range.end_offset, node, at, new_node, parent.as_ref(), index, &mut changed);
        if changed {
            range.changed = true;
        }
    });
}

/// DOM `normalize` live-range step for one merged run:
/// `removed` text nodes (each with the UTF-16 length of all
/// run text before it) merge into `first`; boundaries inside
/// a removed node move into `first` at cumulative offset;
/// boundaries in `parent` past the run shift left by the
/// number of removed nodes. When `first` itself is removed
/// (empty merged text), pass it in `removed` with cumulative
/// 0 and `first` = the parent-boundary fallback handled by
/// `empty_at` = Some((parent, index)).
pub fn on_normalize(
    parent: &NodeRef,
    first: &NodeRef,
    first_index: usize,
    removed: &[(NodeRef, usize)],
    empty_at: Option<usize>,
) {
    if removed.is_empty() {
        return;
    }
    let removed_count = removed.len();
    for_each_range(|range| {
        let mut changed = false;
        for (container, offset) in [
            (&mut range.start, &mut range.start_offset),
            (&mut range.end, &mut range.end_offset),
        ] {
            if let Some((_, cumulative)) = removed.iter().find(|(n, _)| Rc::ptr_eq(container, n)) {
                if let Some(index) = empty_at {
                    *container = parent.clone();
                    *offset = index;
                } else {
                    *offset += cumulative;
                    *container = first.clone();
                }
                changed = true;
            } else if Rc::ptr_eq(container, parent) && *offset > first_index {
                // Boundaries inside the run's child-index span
                // collapse to just after the surviving node;
                // past the run they shift by the removal count.
                let run_end = first_index + removed_count + if empty_at.is_some() { 0 } else { 1 };
                if *offset < run_end {
                    *offset = if empty_at.is_some() { first_index } else { first_index + 1 };
                } else {
                    *offset -= removed_count;
                }
                changed = true;
            }
        }
        if changed {
            range.changed = true;
        }
    });
}

/// UTF-16 code-unit length (DOM boundary offset unit).
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Slice by UTF-16 code-unit offsets, clamped. Mid-surrogate
/// cuts decode lossily (U+FFFD).
pub fn slice_utf16(s: &str, from: usize, to: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let from = from.min(units.len());
    let to = to.min(units.len()).max(from);
    String::from_utf16_lossy(&units[from..to])
}

/// Character-data length of a node in UTF-16 units, child
/// count for element/document/fragment/shadow, else 0 —
/// the DOM boundary length.
pub fn boundary_length(node: &NodeRef) -> usize {
    match &node.borrow().kind {
        NodeKind::Text(data) | NodeKind::Comment(data) | NodeKind::CdataSection(data) => {
            utf16_len(data)
        }
        NodeKind::ProcessingInstruction { data, .. } => utf16_len(data),
        NodeKind::Element(_)
        | NodeKind::Document
        | NodeKind::DocumentFragment
        | NodeKind::ShadowRoot { .. } => node.borrow().children.len(),
        NodeKind::DocumentType { .. } => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{append_child, insert_before, remove_child, Node};

    fn text(parent: &NodeRef, data: &str) -> NodeRef {
        let node = Node::text(data);
        append_child(parent, node.clone()).unwrap();
        node
    }

    #[test]
    fn insert_and_remove_shift_parent_boundaries() {
        let div = Node::element("div");
        let a = text(&div, "a");
        let _b = text(&div, "b");
        let range = new_live_range(div.clone(), 1, div.clone(), 2);
        let c = Node::text("c");
        insert_before(&div, c.clone(), Some(&a)).unwrap();
        assert_eq!(range.borrow().start_offset, 2);
        assert_eq!(range.borrow().end_offset, 3);
        remove_child(&div, &c).unwrap();
        assert_eq!(range.borrow().start_offset, 1);
        assert_eq!(range.borrow().end_offset, 2);
    }

    #[test]
    fn pre_remove_relocates_descendant_boundaries() {
        let div = Node::element("div");
        let p = Node::element("p");
        append_child(&div, p.clone()).unwrap();
        let t = text(&p, "hello");
        let range = new_live_range(t.clone(), 2, t.clone(), 4);
        remove_child(&div, &p).unwrap();
        let state = range.borrow();
        assert!(Rc::ptr_eq(&state.start, &div));
        assert_eq!(state.start_offset, 0);
        assert_eq!(state.end_offset, 0);
    }

    #[test]
    fn replace_data_adjusts() {
        let div = Node::element("div");
        let t = text(&div, "hello");
        let range = new_live_range(t.clone(), 1, t.clone(), 5);
        on_replace_data(&t, 1, 2, 4);
        assert_eq!(range.borrow().start_offset, 1);
        assert_eq!(range.borrow().end_offset, 7);
        on_replace_data(&t, 0, 3, 0);
        assert_eq!(range.borrow().start_offset, 0);
        assert_eq!(range.borrow().end_offset, 4);
    }

    #[test]
    fn utf16_helpers() {
        assert_eq!(utf16_len("a\u{1F600}b"), 4);
        assert_eq!(slice_utf16("a\u{1F600}b", 1, 3), "\u{1F600}");
        assert_eq!(slice_utf16("hello", 2, 99), "llo");
    }
}
