//! The "hello" example provider plugin — the smallest possible Sift plugin.
//!
//! It responds to `hello` and `hello <name>` with one result that carries an inline preview and
//! two actions: a native `copyText` action (executed by the host) and a `Custom` action that the
//! host routes back here via the `action` RPC. This proves the full query → preview → action
//! loop through the plugin framework.

use sift_plugin_sdk::{
    copy_text_action, custom_action, symbol_icon, ActionOutcome, ActionParams, InitResult,
    InitializeParams, Plugin, PreviewData, PreviewParams, QueryParams, ResultCategory, ResultItem,
    serve,
};

struct HelloPlugin;

impl Plugin for HelloPlugin {
    fn initialize(&mut self, _params: &InitializeParams) -> InitResult {
        InitResult::ok("Hello", vec!["other".to_string()])
    }

    fn query(&mut self, params: &QueryParams) -> Vec<ResultItem> {
        let raw = params.raw.trim();
        let lower = raw.to_ascii_lowercase();
        if lower != "hello" && !lower.starts_with("hello ") {
            return Vec::new();
        }

        let name = raw
            .strip_prefix("hello")
            .map(str::trim)
            .filter(|n| !n.is_empty());
        let greeting = match name {
            Some(name) => format!("Hello, {name}!"),
            None => "Hello, World!".to_string(),
        };
        let subtitle = match name {
            Some(name) => format!("The hello example plugin greets {name}"),
            None => "A greeting from the hello example plugin".to_string(),
        };

        let mut item = ResultItem::new(
            "hello:greeting",
            greeting.clone(),
            ResultCategory::Other,
            symbol_icon("sparkle"),
            0.95,
            "hello",
        )
        .with_subtitle(subtitle)
        .with_action(custom_action(
            "hello:greeting:again",
            "Greet again",
            "greet",
        ))
        .with_action(copy_text_action(
            "hello:greeting:copy",
            "Copy greeting",
            format!("{greeting} — from Sift"),
        ));

        // Inline preview: the overlay can render it without an extra RPC round-trip.
        item.preview = PreviewData::Text {
            title: greeting,
            body: "This preview ships inline with the result. The host only calls the `preview` RPC when an item's inline preview is `none` or `deferred`.".to_string(),
            language: None,
        };

        vec![item]
    }

    fn preview(&mut self, params: &PreviewParams) -> PreviewData {
        // Graceful fallback for the deferred path.
        PreviewData::Text {
            title: params.item.title.clone(),
            body: "Resolved via the `preview` RPC (deferred path).".to_string(),
            language: None,
        }
    }

    fn action(&mut self, params: &ActionParams) -> ActionOutcome {
        if params.action_id == "hello:greeting:again" {
            ActionOutcome::executed("Hello again from the hello plugin!", false)
        } else {
            ActionOutcome::failed("Unknown hello action")
        }
    }
}

fn main() {
    serve(HelloPlugin);
}
