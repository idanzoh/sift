//! A single plugin child process speaking newline-delimited JSON-RPC 2.0 over stdio.
//!
//! The client spawns the process (cwd = plugin dir, no console window on Windows), drains its
//! stdout on a reader thread that routes responses back to whichever request id they belong to,
//! mirrors stderr into the `sift_plugins` log target, and enforces per-request timeouts so a
//! hung plugin can never stall the search path indefinitely.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::error::{PluginError, PluginResult};
use crate::protocol::{parse_response_line, request_line};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A message routed from the stdout reader thread to a waiting request.
enum ResponseMsg {
    Ok(Value),
    Err(String),
}

struct ClientInner {
    id: String,
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    pending: Mutex<HashMap<u64, mpsc::Sender<ResponseMsg>>>,
    next_id: AtomicU64,
}

/// A live connection to a plugin child process. `Clone` is cheap (shared `Arc`).
#[derive(Clone)]
pub struct PluginClient {
    inner: Arc<ClientInner>,
}

impl PluginClient {
    /// Spawn the plugin executable `entry` (relative to `dir`) with `args`, cwd = `dir`.
    pub fn spawn(id: &str, dir: &Path, entry: &str, args: &[String]) -> PluginResult<Self> {
        let entry_path = dir.join(entry);
        let mut cmd = Command::new(&entry_path);
        cmd.current_dir(dir);
        cmd.args(args);
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| PluginError::Io(std::io::Error::new(e.kind(), format!("spawn {}: {e}", entry_path.display()))))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| PluginError::Protocol { id: id.to_string(), message: "no stdin".into() })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| PluginError::Protocol { id: id.to_string(), message: "no stdout".into() })?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| PluginError::Protocol { id: id.to_string(), message: "no stderr".into() })?;

        let inner = Arc::new(ClientInner {
            id: id.to_string(),
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        });
        let client = Self { inner: inner.clone() };
        client.spawn_stdout_reader(stdout);
        client.spawn_stderr_reader(stderr);
        Ok(client)
    }

    /// The plugin id this connection belongs to (used in error/log messages).
    pub fn id(&self) -> &str {
        &self.inner.id
    }

    /// True while the child process has not exited.
    pub fn is_alive(&self) -> bool {
        match self.inner.child.lock() {
            Ok(mut child) => match child.try_wait() {
                Ok(None) => true,
                Ok(Some(_)) => false,
                Err(_) => false,
            },
            Err(_) => false,
        }
    }

    /// Best-effort human-readable exit status (for the Settings status line).
    pub fn exit_status(&self) -> Option<String> {
        match self.inner.child.lock() {
            Ok(mut child) => child.try_wait().ok().flatten().map(|s| s.to_string()),
            Err(_) => None,
        }
    }

    /// Send one request and block until the matching response arrives or `timeout_ms` elapses.
    /// Returns the raw `result` value; callers deserialize it with `serde_json::from_value`.
    pub fn request(&self, method: &str, params: Value, timeout_ms: u64) -> PluginResult<Value> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, tx);

        let line = request_line(id, method, params);
        {
            let mut stdin = self
                .inner
                .stdin
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            stdin
                .write_all(line.as_bytes())
                .and_then(|_| stdin.write_all(b"\n"))
                .and_then(|_| stdin.flush())
                .map_err(|e| {
                    self.inner.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
                    PluginError::Exited {
                        id: self.inner.id.clone(),
                        message: format!("write to stdin failed: {e}"),
                    }
                })?;
        }

        match rx.recv_timeout(Duration::from_millis(timeout_ms)) {
            Ok(ResponseMsg::Ok(value)) => Ok(value),
            Ok(ResponseMsg::Err(message)) => {
                self.inner.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
                // A response arrived for an already-dead process means it exited mid-request;
                // a live process that sent an error object is a protocol error.
                if self.is_alive() {
                    Err(PluginError::Protocol {
                        id: self.inner.id.clone(),
                        message,
                    })
                } else {
                    Err(PluginError::Exited {
                        id: self.inner.id.clone(),
                        message,
                    })
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                self.inner.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
                Err(PluginError::Timeout {
                    id: self.inner.id.clone(),
                    timeout_ms,
                })
            }
            Err(RecvTimeoutError::Disconnected) => Err(PluginError::Exited {
                id: self.inner.id.clone(),
                message: "response channel closed (process exited)".into(),
            }),
        }
    }

    /// Ask the plugin to shut down, then kill it (and its process tree on Windows) after `grace`
    /// elapses. Never fails: a plugin that refuses to exit is killed.
    pub fn shutdown(&self, grace: Duration) {
        // Best effort: give the plugin a chance to clean up.
        let _ = self.request("shutdown", Value::Object(Default::default()), grace.as_millis() as u64);
        self.kill();
    }

    /// Kill the child process tree unconditionally (Windows), or the child on other platforms.
    pub fn kill(&self) {
        let pid = self
            .inner
            .child
            .lock()
            .map(|c| c.id())
            .unwrap_or(0);
        if pid == 0 {
            return;
        }
        #[cfg(windows)]
        {
            // `taskkill /T` kills the whole tree (relevant when `entry` is a .cmd/.bat that
            // launched a real runtime). Null stdio so it never flashes a console.
            let _ = Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(not(windows))]
        {
            let _ = self.inner.child.lock().map(|mut c| c.kill());
        }
        if let Ok(mut child) = self.inner.child.lock() {
            let _ = child.wait();
        }
    }

    fn spawn_stdout_reader(&self, stdout: ChildStdout) {
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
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
                        match parse_response_line(trimmed) {
                            Ok(Some(resp)) => {
                                let id = resp.id();
                                let msg = match resp {
                                    crate::protocol::RpcResponse::Result { value, .. } => {
                                        ResponseMsg::Ok(value)
                                    }
                                    crate::protocol::RpcResponse::Error { code, message, .. } => {
                                        ResponseMsg::Err(format!("plugin error {code}: {message}"))
                                    }
                                };
                                if let Some(tx) = inner.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&id) {
                                    let _ = tx.send(msg);
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                log::warn!(target: "sift_plugins", "{}: {e}", inner.id);
                            }
                        }
                    }
                    Err(e) => {
                        log::warn!(target: "sift_plugins", "{}: read error: {e}", inner.id);
                        break;
                    }
                }
            }
            fail_all_pending(&inner, "stdout closed (process exited)");
            // Reap the child so its exit status is available and no zombie lingers.
            if let Ok(mut child) = inner.child.lock() {
                let _ = child.wait();
            }
        });
    }

    fn spawn_stderr_reader(&self, stderr: ChildStderr) {
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim_end_matches(['\r', '\n']);
                        if !trimmed.is_empty() {
                            log::warn!(target: "sift_plugins", "{}: {trimmed}", inner.id);
                        }
                    }
                }
            }
        });
    }
}

fn fail_all_pending(inner: &Arc<ClientInner>, reason: &str) {
    let pending: Vec<mpsc::Sender<ResponseMsg>> = inner
        .pending
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .drain()
        .map(|(_, tx)| tx)
        .collect();
    for tx in pending {
        let _ = tx.send(ResponseMsg::Err(reason.to_string()));
    }
}
