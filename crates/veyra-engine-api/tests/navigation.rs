//! Integration tests: browser-core navigation through the public API.

use veyra_engine_api::{Config, Engine};
#[cfg(not(feature = "network"))]
use veyra_engine_api::NavigationError;

#[test]
fn local_navigation_back_forward_reload() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate("data:text/html,<title>One</title><p>1</p>")
        .unwrap();
    assert_eq!(engine.document_title(), "One");
    engine
        .navigate("data:text/html,<title>Two</title><p>2</p>")
        .unwrap();
    assert_eq!(engine.document_title(), "Two");

    assert!(engine.browser_mut().go_back());
    assert_eq!(engine.document_title(), "One");
    assert!(engine.browser_mut().go_forward());
    assert_eq!(engine.document_title(), "Two");
    assert!(engine.browser_mut().reload());
    assert_eq!(engine.document_title(), "Two");
}

#[test]
fn home_and_blank_pages() {
    let mut engine = Engine::new(Config::default());
    engine.navigate("veyra:home").unwrap();
    assert_eq!(engine.document_title(), "Veyra");
    assert!(engine
        .outer_html()
        .unwrap()
        .contains("A lighter way to explore the web."));
    engine.navigate("about:blank").unwrap();
    assert_eq!(engine.document_title(), "");
}

#[test]
#[cfg(not(feature = "network"))]
fn http_is_refused_honestly_not_faked() {
    // Without the `network` feature there is no HTTP stack: http(s)
    // is refused, never faked. (With the feature, see
    // tests/network.rs — the same inputs really fetch.)
    let mut engine = Engine::new(Config::default());
    let err = engine.navigate("https://example.com").unwrap_err();
    assert!(matches!(err, NavigationError::NetworkNotImplemented(_)));
    // A search query resolves to a search URL, then hits the same refusal.
    let err = engine.navigate("rust browser engine").unwrap_err();
    assert!(matches!(err, NavigationError::NetworkNotImplemented(_)));
    assert!(engine.navigate("").is_err());
}

#[test]
#[cfg(not(feature = "network"))]
fn navigate_network_is_refused_without_the_feature() {
    let mut engine = Engine::new(Config::default());
    let err = engine
        .navigate_network("https://example.com")
        .unwrap_err();
    assert!(matches!(err, NavigationError::NetworkNotImplemented(_)));
}

#[test]
fn tabs_and_bookmarks() {
    let mut engine = Engine::new(Config::default());
    let first = engine.browser().tab_ids();
    assert_eq!(first.len(), 1);
    let second = engine.browser_mut().new_tab();
    assert_eq!(engine.browser().tab_ids().len(), 2);
    assert!(engine.browser_mut().switch_to_tab(first[0]));
    assert!(engine.browser_mut().close_tab(second));
    assert_eq!(engine.browser().tab_ids().len(), 1);

    let id = engine
        .browser_mut()
        .bookmarks
        .add("https://example.com", "Example");
    assert!(engine.browser().bookmarks.is_bookmarked("https://example.com"));
    assert!(engine.browser_mut().bookmarks.remove(id));
}
