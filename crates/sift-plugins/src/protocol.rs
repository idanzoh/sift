//! NDJSON JSON-RPC 2.0 framing and the v1 protocol payload shapes shared by host and plugins.
//!
//! One JSON object per line, UTF-8, flushed after every line. Requests carry a monotonically
//! increasing numeric `id`; responses echo it. The plugin process is the server, the host the
//! client: the host sends `initialize`/`query`/`preview`/`action`/`shutdown`, the plugin replies
//! `{ "jsonrpc": "2.0", "id": N, "result": … }` or `{ "jsonrpc": "2.0", "id": N, "error": … }`.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use sift_core::model::{ActionOutcome, PreviewData, ResultItem};

use crate::error::{PluginError, PluginResult};

pub const PROTOCOL_VERSION: u32 = 1;
pub const HOST_VERSION: &str = "0.1.0";

/// Serialize one JSON-RPC request to a single line (no trailing newline; caller appends `\n`).
pub fn request_line(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

/// A parsed JSON-RPC response: either a result or an error, always for a given id.
#[derive(Debug, Clone, PartialEq)]
pub enum RpcResponse {
    Result { id: u64, value: Value },
    Error { id: u64, code: i64, message: String },
}

impl RpcResponse {
    pub fn id(&self) -> u64 {
        match self {
            RpcResponse::Result { id, .. } | RpcResponse::Error { id, .. } => *id,
        }
    }
}

/// Parse one received line into an [`RpcResponse`]. Returns `Ok(None)` for notifications or
/// lines without an `id` (the host never sends notifications; treat them as ignorable).
pub fn parse_response_line(line: &str) -> PluginResult<Option<RpcResponse>> {
    let value: Value = serde_json::from_str(line)
        .map_err(|e| PluginError::Protocol { id: String::new(), message: format!("bad JSON line: {e}") })?;
    let Some(object) = value.as_object() else {
        return Err(PluginError::Protocol {
            id: String::new(),
            message: "response must be a JSON object".into(),
        });
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(PluginError::Protocol {
            id: String::new(),
            message: "response must declare \"jsonrpc\": \"2.0\"".into(),
        });
    }
    let Some(id) = object.get("id").and_then(Value::as_u64) else {
        return Ok(None); // notification / no id
    };
    if let Some(result) = object.get("result") {
        return Ok(Some(RpcResponse::Result {
            id,
            value: result.clone(),
        }));
    }
    if let Some(error) = object.get("error") {
        let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32000);
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("plugin error")
            .to_string();
        return Ok(Some(RpcResponse::Error { id, code, message }));
    }
    Err(PluginError::Protocol {
        id: id.to_string(),
        message: "response has neither `result` nor `error`".into(),
    })
}

/// Extract `result` from a matched [`RpcResponse`] and deserialize into `T`.
pub fn result_as<T: DeserializeOwned>(response: RpcResponse, plugin_id: &str) -> PluginResult<T> {
    match response {
        RpcResponse::Result { value, .. } => serde_json::from_value(value).map_err(|e| {
            PluginError::Protocol {
                id: plugin_id.to_string(),
                message: format!("could not decode result: {e}"),
            }
        }),
        RpcResponse::Error { code, message, .. } => Err(PluginError::Protocol {
            id: plugin_id.to_string(),
            message: format!("plugin error {code}: {message}"),
        }),
    }
}

// ---------------------------------------------------------------------------------------------
// Request/response payloads
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub plugin_id: String,
    pub host_version: String,
    pub data_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub ok: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryParams {
    pub request_id: u64,
    pub raw: String,
    pub limit: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    #[serde(default)]
    pub items: Vec<ResultItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewParams {
    pub item_id: String,
    pub item: ResultItem,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewResult {
    pub preview: PreviewData,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionParams {
    pub item_id: String,
    pub action_id: String,
    pub item: ResultItem,
    /// Optional JSON arguments supplied by the frontend for parameterised custom actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub outcome: ActionOutcome,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownResult {
    pub ok: bool,
}

// ---------------------------------------------------------------------------------------------
// Item hygiene
// ---------------------------------------------------------------------------------------------

/// Validate a plugin-returned item id and normalise its `provider` field. Plugin item ids must
/// start with `"<plugin-id>:"`; the provider field defaults to the plugin id when missing.
/// Returns `Err` for items that must be dropped (and logged) rather than surfaced.
pub fn sanitize_item(mut item: ResultItem, plugin_id: &str) -> PluginResult<ResultItem> {
    let prefix = format!("{plugin_id}:");
    if !item.id.starts_with(&prefix) {
        return Err(PluginError::Protocol {
            id: plugin_id.to_string(),
            message: format!(
                "item id {:?} does not start with required prefix {prefix:?}",
                item.id
            ),
        });
    }
    if item.provider.trim().is_empty() {
        item.provider = plugin_id.to_string();
    }
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_line_is_single_line_jsonrpc() {
        let line = request_line(7, "query", json!({ "raw": "$NVDA" }));
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["jsonrpc"], "2.0");
        assert_eq!(v["id"], 7);
        assert_eq!(v["method"], "query");
        assert_eq!(v["params"]["raw"], "$NVDA");
    }

    #[test]
    fn parse_response_handles_result_error_and_notification() {
        let result = parse_response_line(r#"{"jsonrpc":"2.0","id":3,"result":{"ok":true}}"#).unwrap();
        assert_eq!(
            result,
            Some(RpcResponse::Result {
                id: 3,
                value: json!({ "ok": true })
            })
        );

        let error = parse_response_line(r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32601,"message":"nope"}}"#).unwrap();
        assert!(matches!(error, Some(RpcResponse::Error { id: 4, code: -32601, .. })));

        let notify = parse_response_line(r#"{"jsonrpc":"2.0","method":"log"}"#).unwrap();
        assert_eq!(notify, None);

        assert!(parse_response_line("not json").is_err());
    }

    #[test]
    fn sanitize_item_enforces_prefix_and_defaults_provider() {
        use sift_core::model::{IconRef, ResultCategory};
        let good = ResultItem::new(
            "stocks:NVDA",
            "NVDA",
            ResultCategory::Other,
            IconRef::Symbol { name: "chart".into() },
            0.9,
            "",
        );
        let item = sanitize_item(good.clone(), "stocks").unwrap();
        assert_eq!(item.provider, "stocks");

        let bad = ResultItem::new(
            "wrong:NVDA",
            "NVDA",
            ResultCategory::Other,
            IconRef::Symbol { name: "chart".into() },
            0.9,
            "stocks",
        );
        assert!(sanitize_item(bad, "stocks").is_err());
    }
}
