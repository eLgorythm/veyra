//! M50: request interception at the engine level — the hook round
//! trip over the real network (TestServer). No CDP here: the hook
//! is installed directly, exactly as the devtools actor does when
//! it arms a tab. The wire shapes are Gate 2's job; this file
//! proves the engine underneath them.

#![cfg(feature = "network")]

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use veyra_engine_api::{Config, Engine, InterceptDecision, InterceptPhase, JsValue};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

/// Fulfill the DOCUMENT: the page shows the hooked HTML, not the
/// server's `/ok` body — the server's title would be "Local OK".
#[test]
fn hook_fulfills_the_document() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.set_interception_hook(Some(Box::new(|q| {
        assert_eq!(q.resource_type, "Document", "query: {q:?}");
        InterceptDecision::Fulfill {
            status: 200,
            headers: vec![("content-type".to_string(), "text/html".to_string())],
            body: b"<html><head><title>Fulfilled</title></head><body><p>from-hook</p></body></html>"
                .to_vec(),
        }
    })));
    engine.navigate(&srv.url("/ok")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "Fulfilled");
    assert!(engine.text_content().unwrap().contains("from-hook"));
}

/// Continue with a URL override: navigating to `/ok` lands on
/// `/final` instead.
#[test]
fn hook_continue_rewrites_the_document_url() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let final_url = srv.url("/final");
    engine.set_interception_hook(Some(Box::new(move |_| InterceptDecision::Continue {
        url: Some(final_url.clone()),
        method: None,
        headers: None,
        post_data: None,
    })));
    engine.navigate(&srv.url("/ok")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "Redirect target");
}

/// Fail the DOCUMENT: the navigation returns a network error and
/// the page is not replaced.
#[test]
fn hook_fail_aborts_the_document_navigation() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.set_interception_hook(Some(Box::new(|_| InterceptDecision::Fail {
        error_reason: "Aborted".to_string(),
    })));
    let err = engine.navigate(&srv.url("/ok")).unwrap_err();
    engine.set_interception_hook(None);
    assert!(
        err.to_string().contains("request aborted"),
        "err: {err}"
    );
}

/// Fulfill a SUBRESOURCE: `/page.html` loads `/app.js` from the
/// hook, and the hooked script runs (the real script would write
/// 'external').
#[test]
fn hook_fulfills_a_subresource_script() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.set_interception_hook(Some(Box::new(|q| {
        if q.url.ends_with("/app.js") {
            InterceptDecision::Fulfill {
                status: 200,
                headers: vec![("content-type".to_string(), "text/javascript".to_string())],
                body: b"document.getElementById('t').textContent='fulfilled';".to_vec(),
            }
        } else {
            InterceptDecision::cont()
        }
    })));
    engine.navigate(&srv.url("/page.html")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('t').textContent"),
        "fulfilled"
    );
}

/// M61: `continueResponse` at response phase turns the
/// stylesheet into a 404 — the sheet is NOT applied, while
/// the script still runs (its own request was untouched).
/// The control navigation (no hook) proves the observable
/// first: with the sheet, #box IS rgb(0, 0, 255).
#[test]
fn hook_continue_response_turns_stylesheet_404() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    assert_eq!(
        eval_str(
            &mut engine,
            "getComputedStyle(document.getElementById('box')).getPropertyValue('background-color')"
        ),
        "#0000ff",
        "control: the sheet applies without the hook"
    );
    engine.set_interception_hook(Some(Box::new(|q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => {
            if q.url.ends_with("/style.css") {
                InterceptDecision::ContinueResponse {
                    status: Some(404),
                    headers: None,
                }
            } else {
                InterceptDecision::cont()
            }
        }
        // M64: no 401 in this fixture — the Auth phase never
        // fires here; the arm exists only for exhaustiveness.
        InterceptPhase::Auth => InterceptDecision::cont(),
    })));
    engine.navigate(&srv.url("/page.html")).unwrap();
    engine.set_interception_hook(None);
    // The script still ran (its own request was untouched).
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('t').textContent"),
        "external"
    );
    // The stylesheet did NOT apply: #box has no blue background.
    assert_ne!(
        eval_str(
            &mut engine,
            "getComputedStyle(document.getElementById('box')).getPropertyValue('background-color')"
        ),
        "#0000ff",
        "the 404 override must un-apply the sheet"
    );
}

/// M61: a response-phase `Fail` on the document aborts the
/// navigation exactly like the request-phase `Fail` (M50) —
/// the response existed, the interceptor refused to consume it.
#[test]
fn hook_fail_at_response_phase_aborts_document() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.set_interception_hook(Some(Box::new(|q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::Fail {
            error_reason: "Aborted".to_string(),
        },
        // M64: no 401 in this fixture — the Auth phase never
        // fires here; the arm exists only for exhaustiveness.
        InterceptPhase::Auth => InterceptDecision::cont(),
    })));
    let err = engine.navigate(&srv.url("/ok")).unwrap_err();
    engine.set_interception_hook(None);
    assert!(
        err.to_string().contains("request aborted"),
        "err: {err}"
    );
}

/// M61: a response-phase `Fulfill` on the document replaces
/// the body wholesale — the page shows the hooked HTML, not
/// the server's `/ok` body (same observable as the M50
/// request-phase fulfill, decided one phase later).
#[test]
fn hook_fulfill_at_response_phase_replaces_document() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.set_interception_hook(Some(Box::new(|q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::Fulfill {
            status: 200,
            headers: vec![("content-type".to_string(), "text/html".to_string())],
            body: b"<html><head><title>ResponseFulfilled</title></head><body><p>from-response-hook</p></body></html>"
                .to_vec(),
        },
        // M64: no 401 in this fixture — the Auth phase never
        // fires here; the arm exists only for exhaustiveness.
        InterceptPhase::Auth => InterceptDecision::cont(),
    })));
    engine.navigate(&srv.url("/ok")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "ResponseFulfilled");
    assert!(engine.text_content().unwrap().contains("from-response-hook"));
}

/// M64: a document 401 with a Basic challenge pauses at the
/// Auth phase; `provideCredentials` retries with the
/// `Authorization` header and the 200 replaces the 401 — the
/// page shows the secret, not the denial.
#[test]
fn hook_continue_with_auth_resolves_basic_document() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                q.auth_challenges,
                vec![("Basic".to_string(), "Veyra".to_string())],
                "challenges: {:?}",
                q.auth_challenges
            );
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/basic")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "Secret");
    assert!(engine.text_content().unwrap().contains("SECRET-MARKER"));
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause"
    );
}

/// M64: the one-retry rule — wrong credentials retry once, the
/// second 401 does NOT pause again and loads as a normal 401
/// document (no hang, no loop).
#[test]
fn hook_continue_with_auth_wrong_credentials_pauses_once() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("wrong".to_string(), "creds".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/basic")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "Denied");
    assert!(engine
        .text_content()
        .unwrap()
        .contains("UNAUTHORIZED-MARKER"));
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "no second Auth pause"
    );
}

/// M64: `default` / `cancel` (no credentials) at Auth resume
/// with the 401 — the denial loads, no retry, one pause.
#[test]
fn hook_continue_with_auth_default_resumes_with_401() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            InterceptDecision::ContinueWithAuth { credentials: None }
        }
    })));
    engine.navigate(&srv.url("/basic")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "Denied");
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause"
    );
}

/// M68: a Digest-only challenge is now answered with a Digest
/// `Authorization` and resolves (M64's "never retries" was
/// Tier 2 — the engine did not know Digest then). The server
/// recomputes the response from the header's own fields, so
/// a 200 proves the Digest header was correct, not merely
/// present.
#[test]
fn hook_continue_with_auth_digest_only_resolves_with_digest() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                q.auth_challenges,
                vec![("Digest".to_string(), "Veyra".to_string())],
                "challenges: {:?}",
                q.auth_challenges
            );
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/basic-digest")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "DigestSecret");
    assert!(engine
        .text_content()
        .unwrap()
        .contains("DIGEST-SECRET-MARKER"));
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause"
    );
}

/// M68: wrong Digest credentials retry once, the second 401
/// does NOT pause again and loads as a normal 401 document
/// (no hang, no loop).
#[test]
fn hook_continue_with_auth_digest_wrong_credentials_pauses_once() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("wrong".to_string(), "creds".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/basic-digest")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "Denied");
    assert!(engine.text_content().unwrap().contains("DIGEST-MARKER"));
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "no second Auth pause"
    );
}

/// M68: a mixed Basic+Digest challenge is answered with
/// Digest (the server accepts Digest ONLY — a Basic attempt
/// would earn a 401), so the 200 proves the preference.
#[test]
fn hook_continue_with_auth_digest_mixed_prefers_digest() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                q.auth_challenges,
                vec![
                    ("Basic".to_string(), "Veyra".to_string()),
                    ("Digest".to_string(), "Veyra".to_string()),
                ],
                "challenges: {:?}",
                q.auth_challenges
            );
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/digest-mixed")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "DigestMixed");
    assert!(engine
        .text_content()
        .unwrap()
        .contains("DIGEST-MIXED-MARKER"));
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause"
    );
}

/// M68: `stale=true` earns ONE bounded engine-internal
/// re-retry — the second fetch uses the fresh nonce and
/// resolves, with no second driver consult.
#[test]
fn hook_continue_with_auth_digest_stale_retries_once() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/digest-stale")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "DigestStale");
    assert!(engine
        .text_content()
        .unwrap()
        .contains("DIGEST-STALE-MARKER"));
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause — the stale re-retry is engine-internal"
    );
}

/// M68: SHA-256 + qop=auth resolves (the algorithm is taken
/// from the challenge, not assumed to be MD5).
#[test]
fn hook_continue_with_auth_digest_sha256() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/digest-sha256")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "DigestSha256");
    assert!(engine
        .text_content()
        .unwrap()
        .contains("DIGEST-SHA256-MARKER"));
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause"
    );
}

/// M68: the loader path — a script AND an image behind Digest
/// auth each pause at Auth, each retry resolves, the script
/// runs and the image decodes.
#[test]
fn hook_continue_with_auth_resolves_digest_subresource() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/page-digest.html")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('t').textContent"),
        "authed"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "String(document.getElementById('img').naturalWidth)"
        ),
        "100"
    );
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        2,
        "one Auth pause per Digest-gated subresource"
    );
}

/// M68: the §2.3 GET-only retry bug — a POST navigation behind
/// Basic auth retries as a POST carrying the same body (the
/// echo page proves method + body survived the retry).
#[test]
fn hook_continue_with_auth_post_navigation_keeps_method_and_body() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine
        .navigate_with_body(
            &srv.url("/auth-echo"),
            "POST",
            Some(b"name=Elfan".to_vec()),
        )
        .unwrap();
    engine.set_interception_hook(None);
    assert_eq!(engine.document_title(), "AuthEcho");
    let text = engine.text_content().unwrap();
    assert!(text.contains("method=POST"), "echo: {text}");
    assert!(text.contains("name=Elfan"), "echo: {text}");
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause"
    );
}


/// M64: the loader path — a script behind Basic auth pauses at
/// Auth, the retry resolves it, and the script runs.
#[test]
fn hook_continue_with_auth_resolves_basic_subresource() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let auth_pauses = Arc::new(AtomicUsize::new(0));
    let auth_pauses_hook = auth_pauses.clone();
    engine.set_interception_hook(Some(Box::new(move |q| match q.phase {
        InterceptPhase::Request => InterceptDecision::cont(),
        InterceptPhase::Response => InterceptDecision::cont(),
        InterceptPhase::Auth => {
            auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
            assert_eq!(q.resource_type, "Script", "query: {q:?}");
            InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            }
        }
    })));
    engine.navigate(&srv.url("/page-auth.html")).unwrap();
    engine.set_interception_hook(None);
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('t').textContent"),
        "authed"
    );
    assert_eq!(
        auth_pauses.load(Ordering::SeqCst),
        1,
        "exactly one Auth pause"
    );
}
