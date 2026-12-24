//! Spawns the real plugin binary and speaks the NDJSON JSON-RPC contract over pipes.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn spawn_plugin() -> (std::process::Child, std::process::ChildStdin, BufReader<std::process::ChildStdout>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sift-plugin-stocks"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn plugin");
    let stdin = child.stdin.take().expect("stdin");
    let stdout = BufReader::new(child.stdout.take().expect("stdout"));
    (child, stdin, stdout)
}

fn send(stdin: &mut std::process::ChildStdin, stdout: &mut BufReader<std::process::ChildStdout>, request: Value) -> Value {
    let line = serde_json::to_string(&request).unwrap();
    stdin.write_all(line.as_bytes()).unwrap();
    stdin.write_all(b"\n").unwrap();
    stdin.flush().unwrap();
    let mut response = String::new();
    let read = stdout.read_line(&mut response).expect("read response line");
    assert!(read > 0, "plugin closed stdout unexpectedly");
    assert_eq!(response.matches('\n').count(), 1, "one JSON object per line");
    serde_json::from_str(response.trim()).expect("response is valid JSON")
}

#[test]
fn ndjson_pipe_lifecycle() {
    let (mut child, mut stdin, mut stdout) = spawn_plugin();

    let init = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"stocks","hostVersion":"0.1.0","dataDir":""}}),
    );
    assert_eq!(init["jsonrpc"], "2.0");
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["ok"], true);
    assert_eq!(init["result"]["name"], "Stocks");
    assert_eq!(init["result"]["categories"], json!(["stock"]));

    // Queries that are not `$TICKER` lookups return an empty list without any network traffic.
    for (id, raw) in [(2, "$100 to EUR"), (3, "hello world"), (4, "NVDA"), (5, "")] {
        let response = send(
            &mut stdin,
            &mut stdout,
            json!({"jsonrpc":"2.0","id":id,"method":"query","params":{"requestId":id,"raw":raw,"limit":8}}),
        );
        assert_eq!(response["id"], id);
        assert_eq!(response["result"]["items"], json!([]), "raw: {raw}");
    }

    let preview = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":6,"method":"preview","params":{"itemId":"stocks:NVDA","item":{"id":"stocks:NVDA"}}}),
    );
    assert_eq!(preview["result"]["preview"], json!({"type":"none"}));

    let unknown_method = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":7,"method":"bogus","params":{}}),
    );
    assert_eq!(unknown_method["error"]["code"], -32601);

    let shutdown = send(&mut stdin, &mut stdout, json!({"jsonrpc":"2.0","id":8,"method":"shutdown","params":{}}));
    assert_eq!(shutdown["result"], json!({"ok": true}));
    let status = child.wait().expect("plugin exits after shutdown");
    assert!(status.success(), "exit status: {status:?}");
}

#[test]
fn closing_stdin_exits_cleanly() {
    let (mut child, mut stdin, mut stdout) = spawn_plugin();
    let init = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"stocks","hostVersion":"0.1.0","dataDir":""}}),
    );
    assert_eq!(init["result"]["ok"], true);
    drop(stdin);
    let status = child.wait().expect("plugin exits when stdin closes");
    assert!(status.success(), "exit status: {status:?}");
}

#[test]
fn invalid_json_on_the_wire_gets_a_parse_error() {
    let (mut child, mut stdin, mut stdout) = spawn_plugin();
    stdin.write_all(b"{oops\n").unwrap();
    stdin.flush().unwrap();
    let mut response = String::new();
    stdout.read_line(&mut response).unwrap();
    let parsed: Value = serde_json::from_str(response.trim()).unwrap();
    assert_eq!(parsed["error"]["code"], -32700);
    assert_eq!(parsed["id"], Value::Null);
    drop(stdin);
    let _ = child.wait();
}

#[test]
fn watchlist_and_position_actions_persist_through_the_real_binary() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let data_dir = std::env::temp_dir().join(format!("sift-stocks-pipe-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&data_dir).unwrap();

    let (mut child, mut stdin, mut stdout) = spawn_plugin();
    let init = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"stocks","hostVersion":"0.1.0","dataDir":data_dir.to_string_lossy()}}),
    );
    assert_eq!(init["result"]["ok"], true);

    // Empty states answer without touching the network.
    let watch = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":2,"method":"query","params":{"requestId":2,"raw":"$watchlist","limit":8}}),
    );
    assert_eq!(watch["result"]["items"][0]["id"], "stocks:watchlist:empty");
    assert_eq!(watch["result"]["items"][0]["title"], "Your watchlist is empty");
    let portfolio = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":3,"method":"query","params":{"requestId":3,"raw":"$portfolio","limit":8}}),
    );
    assert_eq!(portfolio["result"]["items"][0]["id"], "stocks:portfolio:summary");
    assert_eq!(portfolio["result"]["items"][0]["title"], "Portfolio · No positions");
    let syntax_error = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":4,"method":"query","params":{"requestId":4,"raw":"$pos NVDA 0 @ 120","limit":8}}),
    );
    assert_eq!(syntax_error["result"]["items"][0]["id"], "stocks:pos:error");
    assert!(syntax_error["result"]["items"][0]["subtitle"].as_str().unwrap().contains("Shares"));

    // Watchlist add via custom action.
    let item = json!({
        "id": "stocks:NVDA",
        "actions": [{
            "id": "stocks:NVDA:watchlist-add",
            "title": "Add NVDA to Watchlist",
            "kind": {"type": "custom", "handler": "watchlist"},
            "isPrimary": false
        }]
    });
    let added = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":5,"method":"action","params":{"itemId":"stocks:NVDA","actionId":"stocks:NVDA:watchlist-add","item":item}}),
    );
    assert_eq!(added["result"]["outcome"]["status"], "executed");
    assert_eq!(added["result"]["outcome"]["message"], "Added NVDA to Watchlist");
    let watch_json: Value =
        serde_json::from_str(&std::fs::read_to_string(data_dir.join("watchlist.json")).unwrap()).unwrap();
    assert_eq!(watch_json["version"], 1);
    assert_eq!(watch_json["items"][0]["symbol"], "NVDA");

    // Position add with an input payload (host `perform_action` forwards it).
    let summary = json!({
        "id": "stocks:portfolio:summary",
        "actions": [{
            "id": "stocks:portfolio:position-add",
            "title": "Add Position",
            "kind": {"type": "custom", "handler": "position"},
            "isPrimary": true
        }]
    });
    let saved = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":6,"method":"action","params":{
            "itemId":"stocks:portfolio:summary",
            "actionId":"stocks:portfolio:position-add",
            "item":summary,
            "input":{"symbol":"nvda","shares":"10.5","avgCost":120.5,"note":"Core"}
        }}),
    );
    assert_eq!(saved["result"]["outcome"]["status"], "executed");
    assert_eq!(saved["result"]["outcome"]["message"], "Saved NVDA position");
    let pos_json: Value =
        serde_json::from_str(&std::fs::read_to_string(data_dir.join("positions.json")).unwrap()).unwrap();
    assert_eq!(pos_json["version"], 1);
    assert_eq!(pos_json["positions"][0]["symbol"], "NVDA");
    assert_eq!(pos_json["positions"][0]["shares"], 10.5);
    assert_eq!(pos_json["positions"][0]["avgCost"], 120.5);
    assert_eq!(pos_json["positions"][0]["note"], "Core");

    let bad = send(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":7,"method":"action","params":{
            "itemId":"stocks:portfolio:summary",
            "actionId":"stocks:portfolio:position-add",
            "item":summary,
            "input":{"symbol":"NVDA","shares":0,"avgCost":120}
        }}),
    );
    assert_eq!(bad["result"]["outcome"]["status"], "failed");

    let shutdown = send(&mut stdin, &mut stdout, json!({"jsonrpc":"2.0","id":8,"method":"shutdown","params":{}}));
    assert_eq!(shutdown["result"], json!({"ok": true}));
    let status = child.wait().expect("plugin exits");
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&data_dir);
}
