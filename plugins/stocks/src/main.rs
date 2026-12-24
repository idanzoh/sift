//! Sift Stocks plugin — live stock quotes for `$TICKER` queries.
//!
//! Speaks newline-delimited JSON-RPC 2.0 on stdin/stdout (UTF-8, one JSON object per line,
//! flushed after each line). stderr carries diagnostics for the host log. See README.md.

mod cache;
mod portfolio;
mod protocol;
mod quote;
mod rows;
mod store;
mod yahoo;

use std::io::{self, BufRead, Write};

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut plugin = protocol::Plugin::production();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(line) => line,
            Err(err) => {
                eprintln!("[stocks] stdin read error: {err}");
                break;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(response) = plugin.handle_line(trimmed) else {
            continue;
        };
        if writeln!(out, "{response}").and_then(|_| out.flush()).is_err() {
            break;
        }
        if plugin.exit_requested() {
            break;
        }
    }
}
