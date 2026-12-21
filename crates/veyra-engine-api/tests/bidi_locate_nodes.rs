//! Gate 0 (M53): BiDi node location at the engine level —
//! `bidi_locate_nodes` / `bidi_disown` / `bidi_node_for_object`
//! plus the `CallArgument::NodeSharedId` resolution in
//! `call_function_on`. No WebSocket, no driver: the engine
//! methods directly.

use veyra_engine_api::{
    BidiDisownHandle, BidiLocator, BidiNodeError, BidiStartNode, CallArgument, Config, Engine,
    InnerTextMatch, JsValue,
};

fn engine_with(html: &str) -> (Engine, u64) {
    let mut engine = Engine::new(Config::default());
    let tab = engine.browser().tab_ids()[0];
    engine
        .navigate(&format!("data:text/html,{html}"))
        .expect("fixture navigates");
    (engine, tab)
}

fn locate_css(engine: &mut Engine, tab: u64, selector: &str) -> Vec<serde_json::Value> {
    engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css(selector.to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect("css locate succeeds")
}

fn shared_id(node: &serde_json::Value) -> &str {
    node["sharedId"].as_str().expect("node has a sharedId")
}

fn text_of(engine: &mut Engine, node: &serde_json::Value) -> String {
    let out = engine
        .call_function_on(
            "(function(el){ return el.textContent; })",
            None,
            &[CallArgument::NodeSharedId(shared_id(node).to_string())],
            false,
            None,
        )
        .expect("callFunction with a node arg succeeds");
    match out {
        JsValue::String(s) => s,
        other => panic!("textContent is a string, got {other:?}"),
    }
}

const FIXTURE: &str = "<title>Locate</title>\
    <div id=\"a\" class=\"box\">Alpha</div>\
    <ul id=\"list1\"><li class=\"item\">one</li><li class=\"item\">two</li></ul>\
    <ul id=\"list2\"><li class=\"item\">three</li></ul>\
    <div id=\"hidden\" style=\"display:none\">Hidden</div>\
    <div id=\"nested\"><p>Para <span>One</span></p><p>Para Two</p></div>";

#[test]
fn css_matches_agree_with_in_page_query_selector_all() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = locate_css(&mut engine, tab, "li.item");
    assert_eq!(nodes.len(), 3, "three .item li elements: {nodes:?}");
    // Same node set, same order as in-page querySelectorAll —
    // proven by resolving each located node back through
    // callFunction and comparing textContent with the in-page
    // order.
    let texts: Vec<String> = nodes.iter().map(|n| text_of(&mut engine, n)).collect();
    assert_eq!(texts, ["one", "two", "three"]);
    let count = engine
        .evaluate_js("document.querySelectorAll('li.item').length")
        .expect("in-page count");
    assert_eq!(count, JsValue::Number(3.0));
    for (i, want) in ["one", "two", "three"].iter().enumerate() {
        let got = engine
            .evaluate_js(&format!(
                "document.querySelectorAll('li.item')[{i}].textContent"
            ))
            .expect("in-page text");
        assert_eq!(got, JsValue::String(want.to_string()));
    }
    // One sharedId per node, stable across a second locate.
    let again = locate_css(&mut engine, tab, "li.item");
    for (a, b) in nodes.iter().zip(again.iter()) {
        assert_eq!(a["sharedId"], b["sharedId"], "mint is idempotent");
    }
    // Every located node carries a resolvable handle too.
    for n in &nodes {
        assert!(n["handle"].as_str().is_some_and(|h| !h.is_empty()));
        assert_eq!(n["type"], "node");
    }
}

#[test]
fn inner_text_full_partial_ignore_case_max_depth() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let locate = |engine: &mut Engine,
                  value: &str,
                  ignore_case: bool,
                  match_type: InnerTextMatch,
                  max_depth: Option<usize>|
     -> Vec<serde_json::Value> {
        engine
            .bidi_locate_nodes(
                tab,
                BidiLocator::InnerText {
                    value: value.to_string(),
                    ignore_case,
                    match_type,
                    max_depth,
                },
                None,
                0,
                Vec::new(),
            )
            .expect("innerText locate succeeds")
    };
    // Full: the <p> "Para One" — its innerText is exactly that
    // (the span is inline, no newline).
    let nodes = locate(&mut engine, "Para One", false, InnerTextMatch::Full, None);
    assert_eq!(nodes.len(), 1, "full match finds the one <p>: {nodes:?}");
    assert_eq!(nodes[0]["value"]["localName"], "p");
    // Partial: "Para" matches every ancestor whose innerText
    // contains it — html, body, #nested, and both <p>s.
    let nodes = locate(&mut engine, "Para", false, InnerTextMatch::Partial, None);
    assert_eq!(nodes.len(), 5, "partial 'Para': {nodes:?}");
    let names: Vec<&str> = nodes
        .iter()
        .map(|n| n["value"]["localName"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["html", "body", "div", "p", "p"]);
    // Case-insensitive full: "alpha" matches #a ("Alpha").
    let nodes = locate(&mut engine, "alpha", true, InnerTextMatch::Full, None);
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["value"]["localName"], "div");
    // Case-sensitive full: "alpha" matches nothing.
    let nodes = locate(&mut engine, "alpha", false, InnerTextMatch::Full, None);
    assert_eq!(nodes.len(), 0);
    // maxDepth is counted from the document root (depth 0):
    // html = 1, body = 2, #a / #nested = 3, <p> = 4. The
    // "Para One" <p> is at depth 4: maxDepth 3 finds nothing,
    // maxDepth 4 finds it.
    let nodes = locate(
        &mut engine,
        "Para One",
        false,
        InnerTextMatch::Full,
        Some(3),
    );
    assert_eq!(nodes.len(), 0, "maxDepth 3 misses the depth-4 <p>");
    let nodes = locate(
        &mut engine,
        "Para One",
        false,
        InnerTextMatch::Full,
        Some(4),
    );
    assert_eq!(nodes.len(), 1, "maxDepth 4 finds the <p>: {nodes:?}");
    // display:none content is never matched (the M48 getter
    // returns "" for it — "Hidden" matches nothing).
    let nodes = locate(&mut engine, "Hidden", false, InnerTextMatch::Partial, None);
    assert_eq!(nodes.len(), 0);
}

#[test]
fn context_locator_is_empty_and_unknown_context_errors() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Context(tab.to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect("context locator on a valid context succeeds");
    assert_eq!(nodes.len(), 0, "a top-level context has no owning element");
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Context("9999".to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect_err("unknown context is an error");
    assert!(
        matches!(err, BidiNodeError::NoSuchBrowsingContext(_)),
        "unknown context: {err:?}"
    );
    let err = engine
        .bidi_locate_nodes(tab, BidiLocator::Context("9999".to_string()), None, 0, Vec::new())
        .expect_err("unknown context is an error");
    assert!(err.message().contains("9999"));
}

#[test]
fn unknown_locator_and_invalid_css_are_invalid_argument() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let err = engine
        .bidi_locate_nodes(tab, BidiLocator::Unknown("id".to_string()), None, 0, Vec::new())
        .expect_err("unknown locator type is an error");
    assert!(
        matches!(err, BidiNodeError::InvalidArgument(_)),
        "unknown locator: {err:?}"
    );
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("div >>".to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect_err("invalid css is an error, never an empty result");
    assert!(
        matches!(err, BidiNodeError::InvalidArgument(_)),
        "invalid css: {err:?}"
    );
    assert!(err.message().contains("invalid selector"));
}

/// M103: the xpath rejection is gone — the engine exists now, so
/// `//div` locates the three divs in the fixture, in document
/// order. Gated on `js`: `bidi_locate_nodes` mints node handles
/// through the runtime (`bidi_node_remote_value` →
/// `object_id_for_node`), so it errors in the stub build —
/// the same reason the css locate tests are in the 47
/// pre-existing true-no-default failures. Without the gate this
/// test would add a failure to the TND set and break the M103
/// Gate 2 requirement (TND failure-set diff vs M102 EMPTY).
#[cfg(feature = "js")]
#[test]
fn xpath_locates() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = engine
        .bidi_locate_nodes(tab, BidiLocator::Xpath("//div".to_string()), None, 0, Vec::new())
        .expect("xpath locate succeeds");
    // Three divs in the fixture (#a, #hidden, #nested), in
    // document order.
    assert_eq!(nodes.len(), 3, "{nodes:?}");
    assert_eq!(nodes[0]["value"]["attributes"]["id"], "a");
    assert_eq!(nodes[2]["value"]["attributes"]["id"], "nested");
}

/// M164: the accessibility locator. `data:` navigation and
/// the fixture below mirror the plan §3 gate fixture: a
/// top-level header (implicit `banner`), two WPT `banner`
/// divs, a labelled button and a content-named button both
/// called "Save it", a labelled checkbox, a plain div, a
/// `display:none` banner, and an `#other` subtree for
/// startNodes scoping.
const AX_FIXTURE: &str = "<title>Locate AX</title>\
    <header aria-label=\"Site header\">H</header>\
    <div role=\"banner\" aria-label=\"bar\">B1</div>\
    <div role=\"banner\" aria-label=\"bar\">B2</div>\
    <button id=\"save\" aria-label=\"Save it\">Save</button>\
    <button>Save it</button>\
    <input type=\"checkbox\" aria-label=\"Remember me\">\
    <div id=\"plain\">x</div>\
    <div role=\"banner\" style=\"display:none\" aria-label=\"hidden banner\">HB</div>\
    <div id=\"other\"><button id=\"otherbtn\" aria-label=\"Other save\">Other</button><span>other text</span></div>";

fn locate_ax(
    engine: &mut Engine,
    tab: u64,
    name: Option<&str>,
    role: Option<&str>,
) -> Vec<serde_json::Value> {
    engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: name.map(str::to_string),
                role: role.map(str::to_string),
            },
            None,
            0,
            Vec::new(),
        )
        .expect("accessibility locate succeeds")
}

/// M164: neither `role` nor `name` is `invalid selector`.
/// Ungated: the error runs before any document/runtime use,
/// so it passes in the stub build too (the M103 test it
/// replaces was ungated for the same reason).
#[test]
fn accessibility_neither_field_is_invalid_selector() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: None,
                role: None,
            },
            None,
            0,
            Vec::new(),
        )
        .expect_err("neither role nor name is an error");
    assert!(
        matches!(err, BidiNodeError::InvalidSelector(_)),
        "neither field: {err:?}"
    );
    assert!(err.message().contains("role and/or a name"));
}

/// M164: role-only matching, document order, and the
/// no-visibility-filter rule — the `display:none` banner is
/// the fourth match. Gated on `js`: serialization mints node
/// handles through the runtime (same reason as `xpath_locates`).
#[cfg(feature = "js")]
#[test]
fn accessibility_role_only_in_document_order() {
    let (mut engine, tab) = engine_with(AX_FIXTURE);
    let nodes = locate_ax(&mut engine, tab, None, Some("banner"));
    assert_eq!(nodes.len(), 4, "header + 2 WPT divs + hidden div: {nodes:?}");
    let names: Vec<&str> = nodes
        .iter()
        .map(|n| n["value"]["localName"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["header", "div", "div", "div"]);
    let texts: Vec<String> = nodes.iter().map(|n| text_of(&mut engine, n)).collect();
    assert_eq!(texts, ["H", "B1", "B2", "HB"]);
}

/// M164: name-only (aria-label AND name-from-content),
/// role+name, mismatch, case-sensitivity, unknown role.
#[cfg(feature = "js")]
#[test]
fn accessibility_name_role_and_case() {
    let (mut engine, tab) = engine_with(AX_FIXTURE);
    // Name-only: both buttons are called "Save it" — one by
    // aria-label, one by content.
    let nodes = locate_ax(&mut engine, tab, Some("Save it"), None);
    assert_eq!(nodes.len(), 2, "{nodes:?}");
    assert!(nodes.iter().all(|n| n["value"]["localName"] == "button"));
    assert_eq!(nodes[0]["value"]["attributes"]["id"], "save");
    // Role+name: both buttons have role `button`.
    let nodes = locate_ax(&mut engine, tab, Some("Save it"), Some("button"));
    assert_eq!(nodes.len(), 2, "{nodes:?}");
    // Mismatch: no button is called "Nope".
    let nodes = locate_ax(&mut engine, tab, Some("Nope"), Some("button"));
    assert_eq!(nodes.len(), 0, "{nodes:?}");
    // The two WPT divs, by name alone.
    let nodes = locate_ax(&mut engine, tab, Some("bar"), None);
    assert_eq!(nodes.len(), 2, "{nodes:?}");
    // Exact, case-sensitive equality — no folding, no
    // substring.
    let nodes = locate_ax(&mut engine, tab, Some("save it"), None);
    assert_eq!(nodes.len(), 0, "{nodes:?}");
    let nodes = locate_ax(&mut engine, tab, None, Some("Button"));
    assert_eq!(nodes.len(), 0, "{nodes:?}");
    // An unknown role is NOT an error — nothing has it.
    let nodes = locate_ax(&mut engine, tab, None, Some("banana"));
    assert_eq!(nodes.len(), 0, "{nodes:?}");
}

/// M164: startNodes scoping, start-node self-match, and
/// maxNodeCount in document order.
#[cfg(feature = "js")]
#[test]
fn accessibility_start_nodes_and_max_count() {
    let (mut engine, tab) = engine_with(AX_FIXTURE);
    let other = locate_css(&mut engine, tab, "#other");
    assert_eq!(other.len(), 1);
    let start = |id: &str| BidiStartNode {
        shared_id: Some(id.to_string()),
        handle: None,
    };
    // Scoped at #other: no banner lives inside it, so the
    // outer banners are NOT returned.
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: None,
                role: Some("banner".to_string()),
            },
            None,
            0,
            vec![start(shared_id(&other[0]))],
        )
        .expect("scoped locate succeeds");
    assert_eq!(nodes.len(), 0, "{nodes:?}");
    // Scoped at #other: the inner button IS found by name.
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: Some("Other save".to_string()),
                role: None,
            },
            None,
            0,
            vec![start(shared_id(&other[0]))],
        )
        .expect("scoped locate succeeds");
    assert_eq!(nodes.len(), 1, "{nodes:?}");
    assert_eq!(nodes[0]["value"]["attributes"]["id"], "otherbtn");
    // The start node itself is checked: starting AT the
    // button returns it.
    let btn_id = shared_id(&nodes[0]).to_string();
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: Some("Other save".to_string()),
                role: None,
            },
            None,
            0,
            vec![start(&btn_id)],
        )
        .expect("self-match locate succeeds");
    assert_eq!(nodes.len(), 1, "{nodes:?}");
    assert_eq!(nodes[0]["value"]["attributes"]["id"], "otherbtn");
    // maxNodeCount caps in document order: 1 keeps the
    // header, 10 keeps all four banners.
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: None,
                role: Some("banner".to_string()),
            },
            Some(1),
            0,
            Vec::new(),
        )
        .expect("capped locate succeeds");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["value"]["localName"], "header");
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: None,
                role: Some("banner".to_string()),
            },
            Some(10),
            0,
            Vec::new(),
        )
        .expect("capped locate succeeds");
    assert_eq!(nodes.len(), 4);
}

/// M164: the plain div matches `{role: "generic"}` (and text
/// nodes never match — the banner count above is exactly 4
/// despite text nodes throughout), and a located node
/// round-trips through `script.callFunction` as an argument.
#[cfg(feature = "js")]
#[test]
fn accessibility_generic_and_shared_id_round_trip() {
    let (mut engine, tab) = engine_with(AX_FIXTURE);
    let plain = locate_css(&mut engine, tab, "#plain");
    assert_eq!(plain.len(), 1);
    let plain_id = shared_id(&plain[0]).to_string();
    let nodes = locate_ax(&mut engine, tab, None, Some("generic"));
    assert!(
        nodes.iter().any(|n| shared_id(n) == plain_id),
        "#plain is among the generic matches: {nodes:?}"
    );
    // The checkbox, located by role+name, is usable as a
    // callFunction argument: its `checked` property reads back.
    let nodes = locate_ax(&mut engine, tab, Some("Remember me"), Some("checkbox"));
    assert_eq!(nodes.len(), 1, "{nodes:?}");
    assert_eq!(nodes[0]["value"]["localName"], "input");
    let out = engine
        .call_function_on(
            "(function(el){ return el.checked; })",
            None,
            &[CallArgument::NodeSharedId(shared_id(&nodes[0]).to_string())],
            false,
            None,
        )
        .expect("callFunction with a located node succeeds");
    assert_eq!(out, JsValue::Bool(false));
}

#[test]
fn disown_drops_the_id() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = locate_css(&mut engine, tab, "#a");
    assert_eq!(nodes.len(), 1);
    let id = shared_id(&nodes[0]).to_string();
    assert!(engine
        .bidi_disown(tab, vec![BidiDisownHandle::SharedId(id.clone())])
        .is_ok());
    let err = engine
        .bidi_disown(tab, vec![BidiDisownHandle::SharedId(id.clone())])
        .expect_err("disowning twice is an error");
    assert!(
        matches!(err, BidiNodeError::NoSuchHandle(_)),
        "second disown: {err:?}"
    );
    // A disowned id no longer resolves as an argument.
    let err = engine
        .call_function_on(
            "(function(el){ return el.textContent; })",
            None,
            &[CallArgument::NodeSharedId(id.clone())],
            false,
            None,
        )
        .expect_err("disowned sharedId fails as an argument");
    assert!(
        err.message.starts_with("no such handle: "),
        "disowned arg error: {}",
        err.message
    );
    // ...nor as `this`.
    let err = engine
        .call_function_on(
            "(function(){ return this.textContent; })",
            Some(CallArgument::NodeSharedId(id)),
            &[],
            false,
            None,
        )
        .expect_err("disowned sharedId fails as `this`");
    assert!(err.message.starts_with("no such handle: "));
}

#[test]
fn disown_by_handle_drops_the_mapping() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = locate_css(&mut engine, tab, "#a");
    let id = shared_id(&nodes[0]).to_string();
    let handle: u64 = nodes[0]["handle"]
        .as_str()
        .expect("handle present")
        .parse()
        .expect("handle is a decimal object id");
    assert!(engine
        .bidi_disown(tab, vec![BidiDisownHandle::Handle(handle)])
        .is_ok());
    // The sharedId mapping is gone with the handle.
    let err = engine
        .call_function_on(
            "(function(el){ return el.textContent; })",
            None,
            &[CallArgument::NodeSharedId(id)],
            false,
            None,
        )
        .expect_err("sharedId is dead after disown-by-handle");
    assert!(err.message.starts_with("no such handle: "));
    // An unknown handle id is `no such handle`.
    let err = engine
        .bidi_disown(tab, vec![BidiDisownHandle::Handle(999_999)])
        .expect_err("unknown handle disown is an error");
    assert!(matches!(err, BidiNodeError::NoSuchHandle(_)));
    // A known NON-node handle is a mapping-only no-op.
    let obj = engine
        .evaluate_js("({x: 1})")
        .expect("plain object evaluates");
    let JsValue::Object(plain_id) = obj else {
        panic!("plain object is an object id: {obj:?}");
    };
    assert!(engine
        .bidi_disown(tab, vec![BidiDisownHandle::Handle(plain_id)])
        .is_ok());
}

#[test]
fn max_node_count_caps_in_document_order() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("li.item".to_string()),
            Some(2),
            0,
            Vec::new(),
        )
        .expect("capped locate succeeds");
    assert_eq!(nodes.len(), 2);
    let texts: Vec<String> = nodes.iter().map(|n| text_of(&mut engine, n)).collect();
    assert_eq!(texts, ["one", "two"], "cap keeps document order");
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("li.item".to_string()),
            Some(0),
            0,
            Vec::new(),
        )
        .expect("maxNodeCount 0 succeeds");
    assert_eq!(nodes.len(), 0);
}

#[test]
fn start_nodes_scope_the_search_both_shapes() {
    let (mut engine, tab) = engine_with(FIXTURE);
    // By sharedId: locate #list1, then search within it.
    let list1 = locate_css(&mut engine, tab, "#list1");
    assert_eq!(list1.len(), 1);
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("li.item".to_string()),
            None,
            0,
            vec![BidiStartNode {
                shared_id: Some(shared_id(&list1[0]).to_string()),
                handle: None,
            }],
        )
        .expect("startNodes locate succeeds");
    let texts: Vec<String> = nodes.iter().map(|n| text_of(&mut engine, n)).collect();
    assert_eq!(texts, ["one", "two"], "the #list2 match is NOT returned");
    // By handle: the object id of #list2 from evaluate.
    let list2_obj = engine
        .evaluate_js("document.getElementById('list2')")
        .expect("list2 evaluates");
    let JsValue::Object(list2_id) = list2_obj else {
        panic!("list2 is an object id: {list2_obj:?}");
    };
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("li.item".to_string()),
            None,
            0,
            vec![BidiStartNode {
                shared_id: None,
                handle: Some(list2_id),
            }],
        )
        .expect("handle startNodes locate succeeds");
    let texts: Vec<String> = nodes.iter().map(|n| text_of(&mut engine, n)).collect();
    assert_eq!(texts, ["three"]);
    // A stale sharedId as a start node is `no such handle`.
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("li".to_string()),
            None,
            0,
            vec![BidiStartNode {
                shared_id: Some("shared-1-999".to_string()),
                handle: None,
            }],
        )
        .expect_err("stale start node is an error");
    assert!(matches!(err, BidiNodeError::NoSuchHandle(_)));
    // A non-node handle as a start node is `invalid argument`.
    let obj = engine.evaluate_js("({x: 1})").expect("plain object");
    let JsValue::Object(plain_id) = obj else {
        panic!("plain object is an object id: {obj:?}");
    };
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("li".to_string()),
            None,
            0,
            vec![BidiStartNode {
                shared_id: None,
                handle: Some(plain_id),
            }],
        )
        .expect_err("non-node start node is an error");
    assert!(matches!(err, BidiNodeError::InvalidArgument(_)));
}

#[test]
fn node_properties_shape_and_max_dom_depth() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = locate_css(&mut engine, tab, "#a");
    assert_eq!(nodes.len(), 1);
    let value = &nodes[0]["value"];
    assert_eq!(value["nodeType"], 1);
    assert_eq!(value["localName"], "div");
    assert_eq!(value["attributes"]["id"], "a");
    assert_eq!(value["attributes"]["class"], "box");
    assert_eq!(value["childNodeCount"], 1);
    assert_eq!(value["namespaceURI"], "http://www.w3.org/1999/xhtml");
    // nodeValue is ABSENT for elements (spec-optional; the
    // serializer only sets it for text/comment nodes) — assert
    // absence explicitly, not via `value["nodeValue"]` (serde
    // indexing a missing key yields Null, which would pass
    // vacuously either way).
    assert!(value.get("nodeValue").is_none());
    assert!(
        value.get("children").is_none(),
        "maxDomDepth 0 (default) has no children: {value}"
    );
    assert!(value.get("shadowRoot").is_none(), "no shadow DOM");
    // maxDomDepth 1: direct children present, each a full
    // NodeRemoteValue with its own sharedId; grandchildren
    // absent (depth 1 means one level).
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("#nested".to_string()),
            None,
            1,
            Vec::new(),
        )
        .expect("depth-1 locate succeeds");
    let kids = nodes[0]["value"]["children"]
        .as_array()
        .expect("children present at maxDomDepth 1");
    assert_eq!(kids.len(), 2, "two <p> children: {kids:?}");
    assert_eq!(kids[0]["type"], "node");
    assert!(kids[0]["sharedId"].as_str().is_some());
    assert_eq!(kids[0]["value"]["localName"], "p");
    assert!(
        kids[0]["value"].get("children").is_none(),
        "grandchildren absent at depth 1"
    );
    // The text child of #a is a node too (nodeType 3).
    let nodes = engine
        .bidi_locate_nodes(tab, BidiLocator::Css("#a".to_string()), None, 1, Vec::new())
        .expect("depth-1 locate succeeds");
    let kids = nodes[0]["value"]["children"]
        .as_array()
        .expect("children present");
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0]["value"]["nodeType"], 3);
    assert_eq!(kids[0]["value"]["nodeValue"], "Alpha");
    assert_eq!(kids[0]["value"]["childNodeCount"], 0);
}

#[test]
fn store_dies_with_the_runtime_on_navigation() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = locate_css(&mut engine, tab, "#a");
    let id = shared_id(&nodes[0]).to_string();
    // Navigate away: the old TabJs (and its node store) drops.
    engine
        .navigate("data:text/html,<title>Two</title><div id=\"b\">Bee</div>")
        .expect("second navigation");
    // The old sharedId is gone — disown reports it, and a
    // start-node lookup reports it too.
    let err = engine
        .bidi_disown(tab, vec![BidiDisownHandle::SharedId(id.clone())])
        .expect_err("pre-navigation sharedId is dead");
    assert!(matches!(err, BidiNodeError::NoSuchHandle(_)));
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("div".to_string()),
            None,
            0,
            vec![BidiStartNode {
                shared_id: Some(id),
                handle: None,
            }],
        )
        .expect_err("pre-navigation start node is dead");
    assert!(matches!(err, BidiNodeError::NoSuchHandle(_)));
    // The new document locates fine under its own ids.
    let nodes = locate_css(&mut engine, tab, "#b");
    assert_eq!(nodes.len(), 1);
    assert_eq!(text_of(&mut engine, &nodes[0]), "Bee");
}

#[test]
fn this_accepts_a_node_reference() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = locate_css(&mut engine, tab, "#a");
    let out = engine
        .call_function_on(
            "(function(){ return this.textContent; })",
            Some(CallArgument::NodeSharedId(shared_id(&nodes[0]).to_string())),
            &[],
            false,
            None,
        )
        .expect("callFunction with a node `this` succeeds");
    assert_eq!(out, JsValue::String("Alpha".to_string()));
}

#[test]
fn node_for_object_returns_the_node_shape_only_for_nodes() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let el = engine
        .evaluate_js("document.getElementById('a')")
        .expect("#a evaluates");
    let JsValue::Object(el_id) = el else {
        panic!("#a is an object id: {el:?}");
    };
    let node = engine
        .bidi_node_for_object(tab, el_id)
        .expect("a DOM node result has the node shape");
    assert_eq!(node["type"], "node");
    assert_eq!(node["value"]["localName"], "div");
    // The handle is a FRESH `__veyra_refs` id for the node (the
    // M34 rule — one fresh id per resolve, NOT the evaluate
    // id) — but it resolves to the same node.
    let handle: u64 = node["handle"]
        .as_str()
        .expect("handle present")
        .parse()
        .expect("handle is a decimal object id");
    let out = engine
        .call_function_on(
            "(function(el){ return el.id; })",
            None,
            &[CallArgument::ObjectId(handle)],
            false,
            None,
        )
        .expect("Tier 2 handle resolves");
    assert_eq!(out, JsValue::String("a".to_string()));
    assert!(
        node["value"].get("children").is_none(),
        "Tier 2 uses maxDomDepth 0"
    );
    // A plain object is NOT a node — the caller keeps the
    // object behaviour.
    let obj = engine.evaluate_js("({x: 1})").expect("plain object");
    let JsValue::Object(obj_id) = obj else {
        panic!("plain object is an object id: {obj:?}");
    };
    assert!(engine.bidi_node_for_object(tab, obj_id).is_none());
    // An unknown object id is None, not a panic.
    assert!(engine.bidi_node_for_object(tab, 999_999).is_none());
    // The sharedId minted by the Tier 2 path resolves as an
    // argument (the locate and evaluate paths share one store).
    let shared = node["sharedId"].as_str().expect("sharedId present");
    let out = engine
        .call_function_on(
            "(function(el){ return el.id; })",
            None,
            &[CallArgument::NodeSharedId(shared.to_string())],
            false,
            None,
        )
        .expect("Tier 2 sharedId resolves");
    assert_eq!(out, JsValue::String("a".to_string()));
}

#[cfg(feature = "js")]
#[test]
fn shadow_root_in_node_properties() {
    // M180: a host's NodeProperties carry `shadowRoot` (a full
    // NodeRemoteValue, nodeType 11, mode open); a non-host omits
    // it (asserted in node_properties_shape_and_max_dom_depth).
    let html = "<div id=\"host\"><template shadowrootmode=\"open\"><span id=\"in\">x</span></template></div>";
    let (mut engine, tab) = engine_with(html);
    let nodes = locate_css(&mut engine, tab, "#host");
    assert_eq!(nodes.len(), 1);
    let shadow = &nodes[0]["value"]["shadowRoot"];
    assert_eq!(shadow["type"], "node", "shadowRoot present: {shadow}");
    assert_eq!(shadow["value"]["nodeType"], 11);
    assert_eq!(shadow["value"]["mode"], "open");
    assert_eq!(shadow["value"]["childNodeCount"], 1);
    // Encapsulation: css locate from the document does not
    // pierce into the shadow tree.
    let inside = locate_css(&mut engine, tab, "#in");
    assert!(inside.is_empty(), "shadow content not located: {inside:?}");
}
