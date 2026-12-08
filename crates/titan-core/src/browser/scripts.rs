//! What Claude's browser tools run in a page: Swift Titan's `PageScripts`
//! (`PageReader.swift`) and the pane's own scripts (`BrowserSession.swift`),
//! copied as they are into `js/`. Each tool script is an async function
//! body answering `{ok, text}` or `{error}`.

/// The page as text, with a ref on everything that can be used. Takes
/// `limit`, `prefix` and `token`.
pub const SNAPSHOT: &str = include_str!("js/snapshot.js");
/// The events a real click sends, at the element's middle. Takes `ref`.
pub const CLICK: &str = concat!(include_str!("js/find.js"), include_str!("js/click.js"));
/// A value set the way typing sets it. Takes `ref`, `text`, `submit`.
pub const TYPE: &str = concat!(include_str!("js/find.js"), include_str!("js/type.js"));
/// In every frame at document end, in Titan's world: tells the reader about
/// frames WebKit keeps no list of.
pub const ANNOUNCE: &str = include_str!("js/announce.js");
/// A new page, before anything in it: its frames can finish before it does.
pub const NEW_PAGE: &str = include_str!("js/new_page.js");
/// At the start of every page: the console, uncaught errors and rejected
/// promises, posted to `titanConsole`.
pub const CONSOLE: &str = include_str!("js/console.js");
/// Password and one-time-code fields on a page that is not local: locked,
/// and the page offered to the person's browser. Runs in its own content
/// world, so the page can neither undo it nor fake its message.
pub const PASSWORD_LOCK: &str = include_str!("js/password.js");

/// Content world names. The reader's world is Swift's `"titan"`; the
/// password lock gets one of its own (Swift used `.defaultClient`).
pub const READER_WORLD: &str = "titan";
pub const LOCK_WORLD: &str = "titan-lock";

/// Message handler names, as the scripts post to them.
pub const CONSOLE_HANDLER: &str = "titanConsole";
pub const SIGN_IN_HANDLER: &str = "titanSignIn";
pub const FRAME_HANDLER: &str = "titanFrame";

/// A tool script as one async function body that answers a JSON string:
/// the arguments become constants in front of it (JSON is a JS literal),
/// and whatever it returns is stringified, so the result crosses from
/// WebKit as one string rather than an object graph.
pub fn call(body: &str, arguments: &serde_json::Map<String, serde_json::Value>) -> String {
    let mut out = String::with_capacity(body.len() + 256);
    for (name, value) in arguments {
        // Names are ours (limit, ref, …), never the agent's.
        debug_assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        let literal = serde_json::to_string(value).unwrap_or_else(|_| "null".into());
        out.push_str(&format!("const {name} = {literal};\n"));
    }
    out.push_str("const __titanAnswer = await (async () => {\n");
    out.push_str(body);
    out.push_str("\n})();\nreturn JSON.stringify(__titanAnswer === undefined ? null : __titanAnswer);");
    out
}

/// `browser_evaluate`'s script, in the page's world: its value as
/// `{"v": …}` JSON, or `{"u": true}` for undefined, so Rust can tell a
/// string from JSON and undefined from null.
pub fn evaluate(script: &str) -> String {
    format!(
        "const __titanValue = await (async () => {{\n{script}\n}})();\n\
         return __titanValue === undefined ? '{{\"u\":true}}' : JSON.stringify({{ v: __titanValue }});"
    )
}

/// The page's full height, for a full-page capture.
pub const PAGE_HEIGHT: &str =
    "return String(Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0));";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_whole() {
        assert!(SNAPSHOT.contains("data-titan-ref"));
        assert!(CLICK.starts_with("// Matched as a value") && CLICK.contains("el.click();"));
        assert!(TYPE.contains("requestSubmit"));
        // Swift's `\\s` became JS's `\s`.
        assert!(SNAPSHOT.contains(r"replace(/\s+/g"));
        assert!(PASSWORD_LOCK.contains(r"/^172\.(1[6-9]|2\d|3[01])\./"));
    }

    #[test]
    fn arguments_are_literals() {
        let mut args = serde_json::Map::new();
        args.insert("ref".into(), "e1'); alert(1); ('".into());
        args.insert("submit".into(), true.into());
        let js = call("return {ok: true};", &args);
        assert!(js.contains(r#"const ref = "e1'); alert(1); ('";"#));
        assert!(js.contains("const submit = true;"));
    }
}
