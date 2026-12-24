//! End-to-end tests that spawn a real plugin process (the `echo-plugin.js` Node fixture) through
//! the host's NDJSON JSON-RPC client and the `PluginManager`/engine integration. These tests skip
//! cleanly when `node` is not on PATH.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::json;
use tempfile::TempDir;

use sift_core::model::{ActionStatus, ResultItem};
use sift_core::{AppConfig, PluginsConfig, SearchEngine};
use sift_plugins::client::PluginClient;
use sift_plugins::error::PluginError;
use sift_plugins::{PluginManager, PluginStatus};

const FIXTURE_JS: &str = include_str!("fixtures/echo-plugin.js");

/// Returns the `node` executable when it exists on PATH.
fn node_available() -> bool {
    Command::new("node")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Install `plugin.json` + a `.cmd` shim + the Node fixture into `plugin_dir`.
fn install_fixture(plugin_dir: &Path, timeout_ms: u64) {
    std::fs::create_dir_all(plugin_dir).unwrap();
    std::fs::write(plugin_dir.join("echo-plugin.js"), FIXTURE_JS).unwrap();
    std::fs::write(
        plugin_dir.join("echo-plugin.cmd"),
        "@echo off\r\nnode \"%~dp0echo-plugin.js\" %*\r\n",
    )
    .unwrap();
    std::fs::write(
        plugin_dir.join("plugin.json"),
        format!(
            r#"{{
  "manifestVersion": 1,
  "id": "echo",
  "name": "Echo",
  "version": "0.1.0",
  "entry": "echo-plugin.cmd",
  "args": [],
  "categories": ["other"],
  "permissions": [],
  "timeoutMs": {timeout_ms}
}}"#
        ),
    )
    .unwrap();
}

/// Build a temp data dir with `plugins/echo/` installed, and a manager over it.
fn manager_with_fixture(timeout_ms: u64) -> (TempDir, std::sync::Arc<PluginManager>) {
    let data = TempDir::new().unwrap();
    install_fixture(&data.path().join("plugins").join("echo"), timeout_ms);
    let manager = PluginManager::new(data.path());
    manager.apply_config(&PluginsConfig::default());
    (data, manager)
}

fn engine_with_echo(manager: &std::sync::Arc<PluginManager>) -> SearchEngine {
    let mut engine = SearchEngine::new();
    manager.register_into(&mut engine);
    engine
}

#[test]
fn client_spawn_roundtrip_and_timeout() {
    if !node_available() {
        eprintln!("skipping: node not found on PATH");
        return;
    }
    let dir = TempDir::new().unwrap();
    install_fixture(dir.path(), 5000);
    let client = PluginClient::spawn("echo", dir.path(), "echo-plugin.cmd", &[]).unwrap();

    let init = client
        .request(
            "initialize",
            json!({ "protocolVersion": 1, "pluginId": "echo", "hostVersion": "0.1.0", "dataDir": "" }),
            2000,
        )
        .unwrap();
    assert_eq!(init["ok"], true);

    let query = client
        .request(
            "query",
            json!({ "requestId": 1, "raw": "hello", "limit": 10 }),
            2000,
        )
        .unwrap();
    let items = query["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], "echo:hello");
    assert_eq!(items[0]["provider"], "echo");

    // A query that sleeps longer than the timeout must return a Timeout error.
    let timed_out = client.request(
        "query",
        json!({ "requestId": 2, "raw": "SLEEP", "limit": 10 }),
        150,
    );
    assert!(matches!(timed_out, Err(PluginError::Timeout { .. })));

    assert!(client.is_alive());
    client.shutdown(Duration::from_millis(400));
    assert!(!client.is_alive());
}

#[test]
fn engine_returns_plugin_item_whose_title_does_not_contain_query() {
    if !node_available() {
        eprintln!("skipping: node not found on PATH");
        return;
    }
    let (_data, manager) = manager_with_fixture(5000);
    let engine = engine_with_echo(&manager);
    assert!(engine.provider_ids().contains(&"plugin:echo"));

    let config = AppConfig::default();
    // `$TEST` never appears in the result title; filters_itself() must keep it.
    let response = engine.search(7, "$TEST", &config);
    assert!(
        response.items.iter().any(|i| i.id == "echo:test"),
        "plugin item should survive engine text filtering: {:?}",
        response.items.iter().map(|i| &i.id).collect::<Vec<_>>()
    );
    let item: ResultItem = response
        .items
        .into_iter()
        .find(|i| i.id == "echo:test")
        .unwrap();
    assert!(!item.title.to_lowercase().contains("$test"));

    manager.shutdown_all();
}

#[test]
fn custom_action_routes_to_plugin_and_native_action_is_remembered() {
    if !node_available() {
        eprintln!("skipping: node not found on PATH");
        return;
    }
    let (_data, manager) = manager_with_fixture(5000);
    let engine = engine_with_echo(&manager);
    let config = AppConfig::default();
    let response = engine.search(1, "$TEST", &config);
    let item = response.items.iter().find(|i| i.id == "echo:test").unwrap().clone();

    // Custom action resolves through the owning plugin's `action` RPC.
    assert!(manager.is_plugin_item("echo:test"));
    assert_eq!(manager.owner_of("echo:test").as_deref(), Some("echo"));
    let outcome = manager
        .action("echo", "echo:test", "echo:test:custom", &item, None)
        .unwrap();
    assert_eq!(outcome.status, ActionStatus::Executed);
    assert_eq!(outcome.message.as_deref(), Some("echo action ran"));

    // Parameterised custom actions receive the JSON `input` the host forwards.
    let with_input = manager
        .action(
            "echo",
            "echo:test",
            "echo:test:custom",
            &item,
            Some(json!({"symbol": "NVDA", "shares": 10.5, "avgCost": 120.5})),
        )
        .unwrap();
    assert_eq!(with_input.status, ActionStatus::Executed);
    let message = with_input.message.unwrap_or_default();
    assert!(message.contains("input:"), "message was {message:?}");
    assert!(message.contains("\"symbol\":\"NVDA\""), "message was {message:?}");

    manager.shutdown_all();
}

#[test]
fn disable_and_reenable_update_engine_and_status() {
    if !node_available() {
        eprintln!("skipping: node not found on PATH");
        return;
    }
    let (_data, manager) = manager_with_fixture(5000);
    let mut engine = engine_with_echo(&manager);
    assert!(engine.provider_ids().contains(&"plugin:echo"));

    manager.set_enabled("echo", false, &mut engine).unwrap();
    assert!(!engine.provider_ids().contains(&"plugin:echo"));
    assert_eq!(manager.list()[0].status, PluginStatus::Disabled);

    manager.set_enabled("echo", true, &mut engine).unwrap();
    assert!(engine.provider_ids().contains(&"plugin:echo"));
    assert_eq!(manager.list()[0].status, PluginStatus::Running);

    manager.shutdown_all();
}

#[test]
fn crashed_plugin_is_marked_failed() {
    if !node_available() {
        eprintln!("skipping: node not found on PATH");
        return;
    }
    let (_data, manager) = manager_with_fixture(5000);
    let engine = engine_with_echo(&manager);
    let config = AppConfig::default();

    // First query warms the plugin; "CRASH" makes it exit without responding.
    let _ = engine.search(1, "CRASH", &config);
    let info = manager.list();
    assert_eq!(info[0].status, PluginStatus::Failed, "status was {:?}", info[0].status);

    manager.shutdown_all();
}
