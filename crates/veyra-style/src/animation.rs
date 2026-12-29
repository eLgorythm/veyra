//! M258: WAAPI animated-value overlay.
//!
//! The JS layer (`veyra-js::waapi_bindings`) samples each
//! running/filling animation per frame and pushes the
//! resulting declarations here, keyed by node pointer —
//! the `veyra_dom::validity` thread-local overlay pattern.
//! `cascade::collect_matched_filtered` reads the overlay
//! after inline declarations and ranks it at
//! `Origin::Animation` (CSS Cascade 5: normal animations
//! beat normal inline, lose to author `!important`).
//! Animated values therefore reach computed style, layout
//! and paint without ever touching the `style` attribute
//! or firing MutationObserver records.
//!
//! Entries are replaced wholesale per animation id: the
//! JS layer owns animation identity and ordering (later
//! animations composite over earlier ones — the overlay
//! stores declarations in that order and the cascade's
//! order tie-break makes the last one win).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use veyra_dom::NodeRef;

/// One animation's sampled declarations for one element:
/// (kebab property, serialized value) pairs.
pub type AnimatedDeclarations = Vec<(String, String)>;

/// M265: which cascade origin an overlay entry ranks at.
/// WAAPI + CSS animations rank at `Origin::Animation`;
/// CSS transitions rank at `Origin::Transition` (above
/// author `!important`, CSS Cascade 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Animation,
    Transition,
}

thread_local! {
    /// node ptr → (animation id → declarations), plus the
    /// animation-id order for compositing.
    static OVERLAY: RefCell<HashMap<usize, Vec<(u64, OverlayKind, AnimatedDeclarations)>>> =
        RefCell::new(HashMap::new());
}

fn key(node: &NodeRef) -> usize {
    Rc::as_ptr(node) as usize
}

/// Replace animation `id`'s sampled declarations on `node`.
/// An empty declaration list removes the entry. Returns
/// true when the effective overlay for the node changed
/// (the caller bumps the style generation only then).
pub fn set_animated(node: &NodeRef, id: u64, decls: AnimatedDeclarations) -> bool {
    set_animated_kind(node, id, OverlayKind::Animation, decls)
}

/// M265: `set_animated` with an explicit cascade origin.
pub fn set_animated_kind(
    node: &NodeRef,
    id: u64,
    kind: OverlayKind,
    decls: AnimatedDeclarations,
) -> bool {
    OVERLAY.with(|o| {
        let mut map = o.borrow_mut();
        let k = key(node);
        if decls.is_empty() {
            let (changed, now_empty) = match map.get_mut(&k) {
                Some(entries) => {
                    let before = entries.len();
                    entries.retain(|(eid, _, _)| *eid != id);
                    (before != entries.len(), entries.is_empty())
                }
                None => (false, false),
            };
            if now_empty {
                map.remove(&k);
            }
            return changed;
        }
        let entries = map.entry(k).or_default();
        match entries.iter_mut().find(|(eid, _, _)| *eid == id) {
            Some(slot) => {
                if slot.1 == kind && slot.2 == decls {
                    false
                } else {
                    slot.1 = kind;
                    slot.2 = decls;
                    true
                }
            }
            None => {
                entries.push((id, kind, decls));
                true
            }
        }
    })
}

/// The node's animated declarations in composite order
/// (earlier animations first; later ones win ties).
pub fn animated_declarations(node: &NodeRef) -> AnimatedDeclarations {
    animated_declarations_kind(node)
        .into_iter()
        .map(|(prop, value, _)| (prop, value))
        .collect()
}

/// M265: the node's overlay declarations with their cascade
/// origin kind, in composite order.
pub fn animated_declarations_kind(
    node: &NodeRef,
) -> Vec<(String, String, OverlayKind)> {
    OVERLAY.with(|o| {
        let map = o.borrow();
        match map.get(&key(node)) {
            Some(entries) => entries
                .iter()
                .flat_map(|(_, kind, decls)| {
                    decls
                        .iter()
                        .map(move |(p, v)| (p.clone(), v.clone(), *kind))
                })
                .collect(),
            None => Vec::new(),
        }
    })
}

/// M265: does the node currently carry any overlay entry?
/// The transition differ clears the overlay to read the
/// underlying (before/after-change) style.
pub fn has_overlay(node: &NodeRef) -> bool {
    OVERLAY.with(|o| o.borrow().contains_key(&key(node)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::Node;

    #[test]
    fn overlay_replace_remove_and_order() {
        let node = Node::element("div");
        assert!(set_animated(
            &node,
            1,
            vec![("opacity".into(), "0.5".into())]
        ));
        assert!(!set_animated(
            &node,
            1,
            vec![("opacity".into(), "0.5".into())]
        ));
        assert!(set_animated(
            &node,
            2,
            vec![("opacity".into(), "0.8".into())]
        ));
        let decls = animated_declarations(&node);
        assert_eq!(decls.len(), 2);
        assert_eq!(decls[1].1, "0.8");
        assert!(set_animated(&node, 1, Vec::new()));
        assert_eq!(animated_declarations(&node).len(), 1);
        assert!(set_animated(&node, 2, Vec::new()));
        assert!(animated_declarations(&node).is_empty());
    }
}
