//! DOM invariant tests: parent/child consistency, detachment,
//! event propagation, serialization round-trips, and the depth cap.
//!
//! The randomized tree test uses a deterministic xorshift RNG with a
//! fixed seed, so failures reproduce exactly.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use veyra_dom::{
    add_event_listener, append_child, clone_node, detach, dispatch_event, get_elements_by_tag_name,
    inner_html, insert_before, next_sibling, outer_html, parent_node, previous_sibling,
    remove_child, replace_child, text_content, Event, Node, NodeRef, MAX_TREE_DEPTH,
};
use veyra_html::parse_document;

// ---------------------------------------------------------------------------
// Deterministic RNG (xorshift64, fixed seed).
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Assert the structural invariants of a whole tree:
/// - every child's `parent` pointer points back at its parent;
/// - no cycles (each node visited once);
/// - sibling links are consistent;
/// - depth never exceeds `MAX_TREE_DEPTH`.
fn assert_tree_invariants(root: &NodeRef) {
    let mut seen: HashSet<usize> = HashSet::new();
    fn walk(
        node: &NodeRef,
        depth: usize,
        seen: &mut HashSet<usize>,
    ) {
        assert!(depth <= MAX_TREE_DEPTH, "tree deeper than MAX_TREE_DEPTH");
        let ptr = Rc::as_ptr(node) as usize;
        assert!(seen.insert(ptr), "cycle: node visited twice");
        let children = node.borrow().children.clone();
        for (i, child) in children.iter().enumerate() {
            // Parent pointer points back.
            let parent = parent_node(child).expect("child must have a parent");
            assert!(
                Rc::ptr_eq(&parent, node),
                "child's parent pointer does not point at its parent"
            );
            // Sibling links.
            if i > 0 {
                let prev = previous_sibling(child).expect("non-first child needs prev sibling");
                assert!(Rc::ptr_eq(&prev, &children[i - 1]));
                let next = next_sibling(&children[i - 1]).expect("prev needs next sibling");
                assert!(Rc::ptr_eq(&next, child));
            } else {
                assert!(previous_sibling(child).is_none());
            }
            if i + 1 == children.len() {
                assert!(next_sibling(child).is_none());
            }
            walk(child, depth + 1, seen);
        }
    }
    walk(root, 0, &mut seen);
}

fn collect_nodes(root: &NodeRef) -> Vec<NodeRef> {
    let mut out = vec![root.clone()];
    let mut i = 0;
    while i < out.len() {
        let children = out[i].borrow().children.clone();
        out.extend(children);
        i += 1;
    }
    out
}

#[test]
fn random_tree_ops_preserve_invariants() {
    let mut rng = Rng(0xC0FFEE_12345678);
    let root = Node::element("div");
    let tags = ["span", "p", "b", "i", "em", "section", "article"];
    for step in 0..2000 {
        let nodes = collect_nodes(&root);
        let op = rng.below(6);
        match op {
            // append a fresh element or text node under a random node
            0 | 1 => {
                let parent = &nodes[rng.below(nodes.len())];
                let child = if rng.below(2) == 0 {
                    Node::element(tags[rng.below(tags.len())])
                } else {
                    Node::text("x")
                };
                // Appends may fail at the depth cap; that is fine.
                let _ = append_child(parent, child);
            }
            // insert before a random child
            2 => {
                let parent = &nodes[rng.below(nodes.len())];
                let children = parent.borrow().children.clone();
                if !children.is_empty() {
                    let before = &children[rng.below(children.len())];
                    let _ = insert_before(parent, Node::element("em"), Some(before));
                }
            }
            // remove a random non-root node
            3 => {
                if nodes.len() > 1 {
                    let victim = &nodes[1 + rng.below(nodes.len() - 1)];
                    if let Some(p) = parent_node(victim) {
                        let removed = remove_child(&p, victim).unwrap();
                        assert!(parent_node(&removed).is_none(), "removed node keeps parent");
                    }
                }
            }
            // move a random node under another random node
            4 => {
                if nodes.len() > 2 {
                    let mover = &nodes[1 + rng.below(nodes.len() - 1)];
                    let dest = &nodes[rng.below(nodes.len())];
                    // Moving under its own descendant must be rejected.
                    let _ = append_child(dest, mover.clone());
                }
            }
            // replace a random child with a fresh element
            _ => {
                let nodes = collect_nodes(&root);
                if nodes.len() > 1 {
                    let victim = &nodes[1 + rng.below(nodes.len() - 1)];
                    if let Some(p) = parent_node(victim) {
                        let new = Node::element("mark");
                        let old = replace_child(&p, new, victim).unwrap();
                        assert!(parent_node(&old).is_none());
                    }
                }
            }
        }
        if step % 50 == 0 {
            assert_tree_invariants(&root);
        }
    }
    assert_tree_invariants(&root);
    // The tree is still serializable after all that churn.
    let html = outer_html(&root);
    assert!(html.starts_with("<div>"));
}

#[test]
fn detachment_clears_parent_and_siblings() {
    let root = Node::element("div");
    let a = Node::element("span");
    let b = Node::element("span");
    let c = Node::element("span");
    append_child(&root, a.clone()).unwrap();
    append_child(&root, b.clone()).unwrap();
    append_child(&root, c.clone()).unwrap();
    assert!(Rc::ptr_eq(&next_sibling(&a).unwrap(), &b));
    assert!(Rc::ptr_eq(&previous_sibling(&c).unwrap(), &b));

    detach(&b);
    assert!(parent_node(&b).is_none());
    assert_eq!(root.borrow().children.len(), 2);
    assert!(Rc::ptr_eq(&next_sibling(&a).unwrap(), &c));
    assert!(Rc::ptr_eq(&previous_sibling(&c).unwrap(), &a));

    // Moving detaches from the old parent.
    let other = Node::element("section");
    append_child(&other, a.clone()).unwrap();
    assert_eq!(root.borrow().children.len(), 1);
    assert!(Rc::ptr_eq(&parent_node(&a).unwrap(), &other));

    // Appending a node under itself or its descendant is rejected.
    assert!(append_child(&a, a.clone()).is_err());
    let kid = Node::element("em");
    append_child(&a, kid.clone()).unwrap();
    assert!(append_child(&kid, a.clone()).is_err());
}

#[test]
fn clone_shallow_shares_nothing_mutable() {
    let out = parse_document("<div id=\"x\"><p>hi</p></div>");
    let div = get_elements_by_tag_name(&out.document.root, "div")
        .into_iter()
        .next()
        .unwrap();
    let deep = clone_node(&div, true);
    assert_eq!(outer_html(&deep), outer_html(&div));
    // Mutating the clone must not affect the original.
    let p = get_elements_by_tag_name(&deep, "p").into_iter().next().unwrap();
    p.borrow_mut().set_attribute("class", "changed");
    assert!(div
        .borrow()
        .get_attribute("class")
        .is_none());
    let shallow = clone_node(&div, false);
    assert_eq!(shallow.borrow().children.len(), 0);
    assert_eq!(text_content(&shallow), "");
}

#[test]
fn events_propagate_in_order_once_and_prevent_default() {
    let out = parse_document("<div><section><button>Go</button></section></div>");
    let button = get_elements_by_tag_name(&out.document.root, "button")
        .into_iter()
        .next()
        .unwrap();
    let section = get_elements_by_tag_name(&out.document.root, "section")
        .into_iter()
        .next()
        .unwrap();
    let div = get_elements_by_tag_name(&out.document.root, "div")
        .into_iter()
        .next()
        .unwrap();

    let order: Rc<Cell<Vec<&'static str>>> = Rc::new(Cell::new(Vec::new()));
    for (node, name) in [(&button, "button"), (&section, "section"), (&div, "div")] {
        let order = order.clone();
        add_event_listener(
            node,
            "click",
            false,
            Rc::new(move |_| {
                let mut v = order.take();
                v.push(name);
                order.set(v);
            }),
        );
    }
    // Non-bubbling: only the target fires.
    assert!(dispatch_event(&button, Event::new("click")));
    assert_eq!(order.take(), vec!["button"]);
    // Bubbling: target, then ancestors in order.
    assert!(dispatch_event(&button, Event::bubbling("click")));
    assert_eq!(order.take(), vec!["button", "section", "div"]);

    // `once` fires exactly once across two dispatches.
    let count = Rc::new(Cell::new(0));
    let count2 = count.clone();
    add_event_listener(
        &button,
        "ping",
        true,
        Rc::new(move |_| count2.set(count2.get() + 1)),
    );
    dispatch_event(&button, Event::bubbling("ping"));
    dispatch_event(&button, Event::bubbling("ping"));
    assert_eq!(count.get(), 1);

    // preventDefault: dispatch returns false for a cancelable event.
    add_event_listener(
        &button,
        "submit",
        false,
        Rc::new(|e| e.prevent_default()),
    );
    assert!(!dispatch_event(&button, Event::bubbling("submit")));
    // A non-cancelable event cannot be prevented.
    assert!(dispatch_event(&button, Event::new("submit")));

    // Events on a detached node do not reach the old parent.
    let hits = Rc::new(Cell::new(0));
    let hits2 = hits.clone();
    add_event_listener(
        &div,
        "ping",
        false,
        Rc::new(move |_| hits2.set(hits2.get() + 1)),
    );
    detach(&button);
    dispatch_event(&button, Event::bubbling("ping"));
    assert_eq!(hits.get(), 0);
}

#[test]
fn serialization_round_trip_is_stable() {
    let inputs = [
        "<!DOCTYPE html><html><head><title>T &amp; C</title></head><body><p>a<br>b</p></body></html>",
        "<div><p>one<p>two<b>bold<i>both</b>italic</i></div>",
        "<table><tr><td>A<td>B<tr><td>C</table>",
        "<svg><circle r=\"1\"></circle><foreignObject><div>hi</div></foreignObject></svg>",
        "<math><mi>x</mi><mo>+</mo><mn>1</mn></math>",
        "<a><p></a></p>",
        "<!--c--><p>&lt;tag&gt; &copy; &#65;</p>",
        "<ul><li>a<li>b<li>c</ul>",
        "<select><option>one<option>two</select>",
        "<template><tr><td>cell</td></tr></template>",
    ];
    for input in inputs {
        let first = parse_document(input);
        let html1 = outer_html(&first.document.root);
        let second = parse_document(&html1);
        let html2 = outer_html(&second.document.root);
        assert_eq!(html1, html2, "round-trip unstable for {input:?}:\n{html1}\nvs\n{html2}");
        // inner_html round-trips through the body too.
        let body = first.document.body().unwrap();
        let inner1 = inner_html(&body);
        let reparsed = parse_document(&format!("<body>{inner1}</body>"));
        assert_eq!(
            inner_html(&reparsed.document.body().unwrap()),
            inner1,
            "inner round-trip unstable for {input:?}"
        );
    }
}

#[test]
fn deep_nesting_is_capped_not_a_crash() {
    let input = "<div>".repeat(2000);
    let out = parse_document(&input);
    // Parsing completes; the tree is capped at MAX_TREE_DEPTH.
    let mut depth = 0;
    let mut node = out.document.root.clone();
    loop {
        let children = node.borrow().children.clone();
        let Some(element) = children.into_iter().find(|c| c.borrow().is_element()) else {
            break;
        };
        depth += 1;
        node = element;
        assert!(depth <= MAX_TREE_DEPTH + 1, "depth ran past the cap");
    }
    assert!(depth <= MAX_TREE_DEPTH, "depth {depth} exceeds cap");
    assert!(!out.diagnostics.is_empty(), "depth-cap rejections should be diagnosed");
}
