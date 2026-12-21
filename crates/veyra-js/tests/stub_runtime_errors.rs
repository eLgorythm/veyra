// Stub-build regression (M23 drive-by fix): in the no-`js` build the
// `JsRuntime` trait impl must NOT delegate `eval_awaited` /
// `call_function_on` to inherent methods that do not exist there —
// the path would resolve to the trait method itself and recurse
// forever (stack overflow). The trait defaults apply instead:
// `eval_awaited` falls back to plain `eval`, `call_function_on`
// returns the disabled error.
//
// NOTE: this file is empty in the normal build; the workspace
// `--no-default-features` run does NOT exercise it (feature
// unification through veyra-bidi/veyra-devtools re-enables `js`).
// Run it isolated: `cargo test -p veyra-js --no-default-features`.
#![cfg(not(feature = "js"))]

use veyra_js::{BoaRuntime, JsRuntime};

#[test]
fn stub_eval_awaited_returns_error_not_recursion() {
    let mut rt = BoaRuntime::new_empty().expect("stub runtime builds");
    let err = rt.eval_awaited("1+1", "stub_test", None).unwrap_err();
    assert!(
        format!("{err}").contains("disabled"),
        "unexpected error: {err}"
    );
}

#[test]
fn stub_call_function_on_returns_error_not_recursion() {
    let mut rt = BoaRuntime::new_empty().expect("stub runtime builds");
    let err = rt
        .call_function_on("function() { return 1; }", None, &[], false, None)
        .unwrap_err();
    assert!(
        format!("{err}").contains("disabled"),
        "unexpected error: {err}"
    );
}
