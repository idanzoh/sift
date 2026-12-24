//! Rust SDK for building Sift provider plugins.
//!
//! A plugin is a standalone executable that the host spawns and talks to over newline-delimited
//! JSON-RPC 2.0 on stdin/stdout. This crate gives you:
//!
//! - the [`Plugin`] trait (implement `query`, optionally `initialize`/`preview`/`action`),
//! - [`serve`], which runs the read/dispatch/respond loop for you,
//! - typed request/response payloads for the v1 protocol,
//! - item/action/icon helpers, and
//! - re-exports of the shared result model from `sift_core::model` so your types stay in
//!   lock-step with the app.
//!
//! See `docs/plugin-development.md` and `examples/plugins/hello/` for a complete working plugin.

use std::io::{BufRead, BufReader, Write};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

// Schema-synced re-exports: plugins build these exact types and they cross the wire as camelCase.
pub use sift_core::model::{
    ActionKind, ActionOutcome, ActionStatus, IconDirection, IconRef, IconState, IconTone,
    PreviewData, ResultAction, ResultCategory, ResultItem,
};

pub mod manifest;

/// `initialize` request params sent by the host once the process has started.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub plugin_id: String,
    pub host_version: String,
    /// Absolute, writable, per-plugin directory (`<data-dir>/plugin-data/<id>`).
    pub data_dir: String,
}

/// What a plugin returns from `initialize`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitResult {
    pub ok: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub categories: Vec<String>,
}

impl InitResult {
    pub fn ok(name: impl Into<String>, categories: Vec<String>) -> Self {
        Self {
            ok: true,
            name: name.into(),
            categories,
        }
    }
}

/// `query` request params.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryParams {
    pub request_id: u64,
    /// The raw query text exactly as the user typed it (filters included).
    pub raw: String,
    /// Maximum number of items the host wants back.
    pub limit: u64,
}

/// `preview` request params (called when an item's inline preview is `none`/`deferred`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewParams {
    pub item_id: String,
    pub item: ResultItem,
}

/// `action` request params (called for `ActionKind::Custom` actions owned by the plugin).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionParams {
    pub item_id: String,
    pub action_id: String,
    pub item: ResultItem,
    /// Optional JSON arguments forwarded by the host for parameterised custom actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
}

/// `shutdown` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownResult {
    pub ok: bool,
}

/// A Sift provider plugin. Implement the methods you need; every method has a sane default
/// so a minimal plugin only implements [`Plugin::query`].
pub trait Plugin {
    /// Called once after the process starts. Return your display name and category strings.
    fn initialize(&mut self, params: &InitializeParams) -> InitResult {
        InitResult::ok(params.plugin_id.clone(), Vec::new())
    }

    /// Return items for a query, or an empty `Vec` when the query doesn't apply. Item ids must
    /// start with `"<plugin-id>:"` (e.g. `hello:greeting`).
    fn query(&mut self, params: &QueryParams) -> Vec<ResultItem> {
        let _ = params;
        Vec::new()
    }

    /// Optional: produce a preview when an item's inline preview is `none`/`deferred`.
    fn preview(&mut self, params: &PreviewParams) -> PreviewData {
        let _ = params;
        PreviewData::None
    }

    /// Optional: handle a `Custom` action owned by this plugin.
    fn action(&mut self, params: &ActionParams) -> ActionOutcome {
        let _ = params;
        ActionOutcome::stub("No action handler is implemented for this plugin")
    }

    /// Called on host shutdown / stdin EOF. Use it to flush caches or stop background work.
    fn shutdown(&mut self) {}
}

/// Run the protocol loop: read one JSON-RPC request per line from stdin, dispatch it to `plugin`,
/// and write one response line per request to stdout (flushed). Returns only when stdin closes
/// or the host sends `shutdown`; then calls [`Plugin::shutdown`] and exits.
pub fn serve(mut plugin: impl Plugin) -> ! {
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match dispatch(&mut plugin, trimmed) {
                    Dispatch::Respond(response) => write_line(&response),
                    Dispatch::Shutdown(response) => {
                        write_line(&response);
                        break;
                    }
                    Dispatch::Ignore => {}
                }
            }
            Err(_) => break,
        }
    }
    plugin.shutdown();
    std::process::exit(0);
}

enum Dispatch {
    Respond(Value),
    Shutdown(Value),
    Ignore,
}

fn write_line(value: &Value) {
    let line = value.to_string();
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(line.as_bytes());
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
}

fn dispatch(plugin: &mut impl Plugin, line: &str) -> Dispatch {
    let value: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return Dispatch::Ignore, // malformed line: ignore (host logs its side)
    };
    let Some(object) = value.as_object() else {
        return Dispatch::Ignore;
    };
    let id = object.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Dispatch::Ignore;
    };
    let params = object
        .get("params")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    let result: Result<Value, String> = match method {
        "initialize" => match serde_json::from_value::<InitializeParams>(params) {
            Ok(p) => serde_json::to_value(plugin.initialize(&p)).map_err(|e| e.to_string()),
            Err(e) => Err(format!("invalid initialize params: {e}")),
        },
        "query" => match serde_json::from_value::<QueryParams>(params) {
            Ok(p) => serde_json::to_value(json!({ "items": plugin.query(&p) }))
                .map_err(|e| e.to_string()),
            Err(e) => Err(format!("invalid query params: {e}")),
        },
        "preview" => match serde_json::from_value::<PreviewParams>(params) {
            Ok(p) => serde_json::to_value(json!({ "preview": plugin.preview(&p) }))
                .map_err(|e| e.to_string()),
            Err(e) => Err(format!("invalid preview params: {e}")),
        },
        "action" => match serde_json::from_value::<ActionParams>(params) {
            Ok(p) => serde_json::to_value(json!({ "outcome": plugin.action(&p) }))
                .map_err(|e| e.to_string()),
            Err(e) => Err(format!("invalid action params: {e}")),
        },
        "shutdown" => {
            let response = respond(&id, serde_json::to_value(ShutdownResult { ok: true }).map_err(|e| e.to_string()));
            return Dispatch::Shutdown(response);
        }
        other => Err(format!("unknown method {other:?}")),
    };

    Dispatch::Respond(respond(&id, result))
}

fn respond(id: &Value, result: Result<Value, String>) -> Value {
    let mut object = Map::new();
    object.insert("jsonrpc".into(), json!("2.0"));
    object.insert("id".into(), id.clone());
    match result {
        Ok(value) => {
            object.insert("result".into(), value);
        }
        Err(message) => {
            object.insert(
                "error".into(),
                json!({ "code": -32603, "message": message }),
            );
        }
    }
    Value::Object(object)
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// Build a semantic symbol icon, e.g. `symbol_icon("chart")`.
pub fn symbol_icon(name: impl Into<String>) -> IconRef {
    IconRef::Symbol { name: name.into() }
}

/// Attach a live-state annotation to a result's icon, e.g.
/// `with_icon_state(item, IconState::positive().with_direction(IconDirection::Up))`.
pub fn with_icon_state(mut item: ResultItem, state: IconState) -> ResultItem {
    item.icon_state = Some(state);
    item
}

/// Build an action from an id, title and [`ActionKind`].
pub fn action(id: impl Into<String>, title: impl Into<String>, kind: ActionKind) -> ResultAction {
    ResultAction {
        id: id.into(),
        title: title.into(),
        kind,
        shortcut: None,
        is_primary: false,
    }
}

/// A primary `openUrl` action.
pub fn open_url_action(id: impl Into<String>, title: impl Into<String>, url: impl Into<String>) -> ResultAction {
    let mut action = action(id, title, ActionKind::OpenUrl { url: url.into() });
    action.is_primary = true;
    action
}

/// A `copyText` action.
pub fn copy_text_action(id: impl Into<String>, title: impl Into<String>, text: impl Into<String>) -> ResultAction {
    action(id, title, ActionKind::CopyText { text: text.into() })
}

/// A `Custom` action routed back to this plugin's `action` method.
pub fn custom_action(id: impl Into<String>, title: impl Into<String>, handler: impl Into<String>) -> ResultAction {
    action(id, title, ActionKind::Custom { handler: handler.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestPlugin;

    impl Plugin for TestPlugin {
        fn query(&mut self, params: &QueryParams) -> Vec<ResultItem> {
            if params.raw == "ping" {
                vec![ResultItem::new(
                    "test:pong",
                    "Pong",
                    ResultCategory::Other,
                    symbol_icon("sparkle"),
                    1.0,
                    "test",
                )]
            } else {
                vec![]
            }
        }

        fn action(&mut self, _params: &ActionParams) -> ActionOutcome {
            ActionOutcome::executed("ok", false)
        }

        fn preview(&mut self, _params: &PreviewParams) -> PreviewData {
            PreviewData::Text {
                title: "Pong".into(),
                body: "body".into(),
                language: None,
            }
        }
    }

    #[test]
    fn dispatch_wraps_query_preview_and_action_in_the_protocol_shape() {
        let mut plugin = TestPlugin;
        let query = dispatch(
            &mut plugin,
            r#"{"jsonrpc":"2.0","id":1,"method":"query","params":{"requestId":1,"raw":"ping","limit":5}}"#,
        );
        let Dispatch::Respond(query) = query else { panic!("expected respond") };
        let obj = query.as_object().unwrap();
        assert!(obj.get("result").unwrap().get("items").is_some());
        assert_eq!(obj["result"]["items"][0]["id"], "test:pong");

        let item = r#"{"id":"test:pong","title":"Pong","category":"other","icon":{"type":"symbol","name":"sparkle"},"score":1.0,"provider":"test"}"#;
        let preview = dispatch(
            &mut plugin,
            &format!(r#"{{"jsonrpc":"2.0","id":2,"method":"preview","params":{{"itemId":"test:pong","item":{item}}}}}"#),
        );
        let Dispatch::Respond(preview) = preview else { panic!("expected respond") };
        assert_eq!(preview["result"]["preview"]["type"], "text");

        let action = dispatch(
            &mut plugin,
            &format!(r#"{{"jsonrpc":"2.0","id":3,"method":"action","params":{{"itemId":"test:pong","actionId":"x","item":{item}}}}}"#),
        );
        let Dispatch::Respond(action) = action else { panic!("expected respond") };
        assert_eq!(action["result"]["outcome"]["status"], "executed");
    }

    #[test]
    fn icon_state_helpers_serialize_on_result_items() {
        let item = with_icon_state(
            ResultItem::new(
                "test:up",
                "Up",
                ResultCategory::Other,
                symbol_icon("sparkle"),
                1.0,
                "test",
            ),
            IconState::positive()
                .with_direction(IconDirection::Up)
                .with_label("+4.2%"),
        );
        let value = serde_json::to_value(&item).unwrap();
        assert_eq!(
            value["iconState"],
            json!({"tone": "positive", "direction": "up", "label": "+4.2%"})
        );
        let back: ResultItem = serde_json::from_value(value).unwrap();
        assert_eq!(back.icon_state, item.icon_state);

        // Old items without a state still serialize without `iconState`.
        let plain = ResultItem::new(
            "test:plain",
            "Plain",
            ResultCategory::Other,
            symbol_icon("sparkle"),
            1.0,
            "test",
        );
        assert!(serde_json::to_value(&plain).unwrap().get("iconState").is_none());
    }
}
