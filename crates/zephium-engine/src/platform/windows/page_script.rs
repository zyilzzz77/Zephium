//! The browser's own scripts in a page. WebView2's `ExecuteScript` counts as
//! the person using the page: it lets the page open windows, play aloud and go
//! fullscreen as after a click. What the browser runs by itself goes through
//! here instead and leaves no such mark.
use std::rc::Rc;
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::core::HSTRING;

/// Runs `script` in the page's own world as nobody's click, and answers as
/// `ExecuteScript` does: its value as JSON, `null` without one. The answer is
/// `None` when the script never ran, and none comes when this returns false.
pub(crate) fn evaluate_passively(
    core: &ICoreWebView2,
    script: &str,
    done: impl FnOnce(Option<String>) + 'static,
) -> bool {
    call(
        core,
        "Runtime.evaluate",
        serde_json::json!({
            "expression": script, "returnByValue": true, "userGesture": false,
            "awaitPromise": false, "silent": true, "includeCommandLineAPI": false,
        }),
        move |response| done(response.as_ref().map(encoded)),
    )
}

/// The value of an evaluation that did not throw, as JSON.
fn encoded(response: &serde_json::Value) -> String {
    response
        .pointer("/result/value")
        .filter(|_| response.get("exceptionDetails").is_none())
        .map_or_else(|| "null".into(), ToString::to_string)
}

/// One script for [`evaluate_isolated`], in a world of its own: it sees the
/// page's document, and the page sees neither it nor its answer.
pub(crate) struct IsolatedScript {
    /// Names the world: the same name in the same document is the same world.
    pub(crate) world: &'static str,
    pub(crate) source: String,
    /// Runs with the rights of a user's own gesture.
    pub(crate) gesture: bool,
}

/// Hears exactly once: `None` when the script never ran or threw, however
/// that came about.
struct Answer(Option<Box<dyn FnOnce(Option<serde_json::Value>)>>);

impl Answer {
    fn give(mut self, value: Option<serde_json::Value>) {
        if let Some(done) = self.0.take() {
            done(value);
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(done) = self.0.take() {
            done(None);
        }
    }
}

/// Runs `script` in the view's top document for as long as `current` holds,
/// and answers with its value once a promise it returns has settled. `done`
/// can hear `None` while the view is being torn down, so it must not count on
/// the host then.
pub(crate) fn evaluate_isolated(
    core: &ICoreWebView2,
    script: IsolatedScript,
    current: Rc<dyn Fn() -> bool>,
    done: impl FnOnce(Option<serde_json::Value>) + 'static,
) {
    let answer = Answer(Some(Box::new(done)));
    let next = core.clone();
    let _ = call(
        core,
        "Page.getFrameTree",
        serde_json::json!({}),
        move |response| {
            if !current() {
                return;
            }
            let Some(frame) = response
                .as_ref()
                .and_then(|value| value.pointer("/frameTree/frame/id"))
                .and_then(|value| value.as_str())
            else {
                return;
            };
            let last = next.clone();
            let _ = call(
                &next,
                "Page.createIsolatedWorld",
                serde_json::json!({ "frameId": frame, "worldName": script.world }),
                move |response| {
                    if !current() {
                        return;
                    }
                    let Some(context) = response
                        .as_ref()
                        .and_then(|value| value.get("executionContextId"))
                        .and_then(|value| value.as_i64())
                        .filter(|id| *id > 0)
                    else {
                        return;
                    };
                    let _ = call(
                        &last,
                        "Runtime.evaluate",
                        serde_json::json!({
                            "expression": script.source, "contextId": context,
                            "userGesture": script.gesture, "awaitPromise": true,
                            "returnByValue": true,
                        }),
                        move |response| {
                            answer.give(
                                response
                                    .filter(|value| value.get("exceptionDetails").is_none())
                                    .and_then(|value| value.pointer("/result/value").cloned()),
                            );
                        },
                    );
                },
            );
        },
    );
}

/// Sends one DevTools protocol command to the view. `done` hears its answer,
/// `None` when it failed, and nothing when this returns false.
pub(crate) fn call(
    core: &ICoreWebView2,
    method: &str,
    parameters: serde_json::Value,
    done: impl FnOnce(Option<serde_json::Value>) + 'static,
) -> bool {
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, response| {
            done(
                status
                    .is_ok()
                    .then(|| serde_json::from_str(&response).ok())
                    .flatten(),
            );
            Ok(())
        }));
    // SAFETY: a live view's core on its own thread; the strings outlive the
    // call. A refused request drops the handler, and with it the answer.
    unsafe {
        core.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(parameters.to_string()),
            &handler,
        )
    }
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::encoded;
    use serde_json::json;

    #[test]
    fn values_come_back_as_execute_script_gives_them() {
        let value = |result| encoded(&json!({ "result": result }));
        assert_eq!(value(json!({"type": "boolean", "value": true})), "true");
        assert_eq!(
            value(json!({"type": "string", "value": "a\"b"})),
            r#""a\"b""#
        );
        assert_eq!(
            value(json!({"type": "object", "value": {"a": [1]}})),
            r#"{"a":[1]}"#
        );
        assert_eq!(value(json!({"type": "undefined"})), "null");
        let threw = json!({
            "result": {"type": "string", "value": "said while throwing"},
            "exceptionDetails": {"text": "Uncaught"}
        });
        assert_eq!(encoded(&threw), "null");
        assert_eq!(encoded(&json!({})), "null");
    }
}
