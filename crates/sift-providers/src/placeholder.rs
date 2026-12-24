//! Placeholder provider — temporary scaffolding, replace with real providers.
//!
//! Keeps the end-to-end pipeline alive in the foundation shell:
//! - query matching a settings intent offers a real "Open Sift Settings" quick key whose
//!   action is executed by the app shell;
//! - every other non-empty query offers a single "Search the web for …" placeholder row so the
//!   overlay shows the IPC round trip, selection and Enter handling working.

use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::{SearchEngine, SearchQuery};

pub const PROVIDER_ID: &str = "placeholder";

/// Action id handled by the app shell (opens the Settings window).
pub const ACTION_OPEN_SETTINGS: &str = "app.open-settings";
/// Action id for the placeholder web-search row.
pub const ACTION_WEB_SEARCH: &str = "placeholder.web-search";

pub struct PlaceholderProvider;

impl ResultProvider for PlaceholderProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Placeholder"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::SystemSetting, ResultCategory::WebSearch]
    }

    fn query(&self, _ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        if query.is_empty() {
            return Vec::new();
        }
        let lower = query.text.to_ascii_lowercase();
        let mut items = Vec::new();

        if lower.contains("setting") || lower == "preferences" || lower == "prefs" {
            items.push(
                ResultItem::new(
                    "placeholder.open-settings",
                    "Open Sift Settings",
                    ResultCategory::SystemSetting,
                    IconRef::Symbol {
                        name: "gear".into(),
                    },
                    0.95,
                    PROVIDER_ID,
                )
                .with_subtitle("Placeholder quick key · opens the Settings window")
                .with_action(ResultAction {
                    id: ACTION_OPEN_SETTINGS.into(),
                    title: "Open Settings".into(),
                    kind: ActionKind::Custom {
                        handler: ACTION_OPEN_SETTINGS.into(),
                    },
                    shortcut: Some("Enter".into()),
                    is_primary: true,
                })
                .with_metadata("kind", "settings"),
            );
        }

        if items.is_empty() {
            let shown = query.raw.trim();
            items.push(
                ResultItem::new(
                    "placeholder.web-search",
                    format!("Search the web for \u{201c}{shown}\u{201d}"),
                    ResultCategory::WebSearch,
                    IconRef::Symbol {
                        name: "globe".into(),
                    },
                    0.20,
                    PROVIDER_ID,
                )
                .with_subtitle("Placeholder provider · web search arrives with the providers milestone")
                .with_action(ResultAction {
                    id: ACTION_WEB_SEARCH.into(),
                    title: "Search the Web".into(),
                    kind: ActionKind::OpenUrl {
                        url: format!("https://www.bing.com/search?q={}", url_encode(shown)),
                    },
                    shortcut: Some("Enter".into()),
                    is_primary: true,
                })
                .with_metadata("kind", "web")
                .with_metadata("scope", "web"),
            );
        }

        items
    }
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Preview stub: inline text for placeholder rows, `None` otherwise.
pub fn preview_for(item: &ResultItem) -> PreviewData {
    if item.provider != PROVIDER_ID {
        return PreviewData::None;
    }
    PreviewData::Text {
        title: item.title.clone(),
        body: format!(
            "{}\n\nThis is a placeholder result from the foundation scaffold. Real previews and Quick Look arrive with the preview milestone.",
            item.subtitle.clone().unwrap_or_default()
        ),
        language: None,
    }
}

pub fn register(engine: &mut SearchEngine) {
    engine.register(Box::new(PlaceholderProvider));
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    #[test]
    fn settings_query_yields_open_settings_action() {
        let engine = {
            let mut e = SearchEngine::new();
            register(&mut e);
            e
        };
        let response = engine.search(1, "Settings", &AppConfig::default());
        assert_eq!(response.items.len(), 1);
        let item = &response.items[0];
        assert_eq!(item.category, ResultCategory::SystemSetting);
        assert_eq!(item.actions[0].id, ACTION_OPEN_SETTINGS);
    }

    #[test]
    fn generic_query_yields_single_web_search_placeholder() {
        let engine = {
            let mut e = SearchEngine::new();
            register(&mut e);
            e
        };
        let response = engine.search(2, "weather tel aviv", &AppConfig::default());
        assert_eq!(response.items.len(), 1);
        let item = &response.items[0];
        assert_eq!(item.category, ResultCategory::WebSearch);
        assert!(item.title.contains("weather tel aviv"));
        match &item.actions[0].kind {
            ActionKind::OpenUrl { url } => assert_eq!(url, "https://www.bing.com/search?q=weather+tel+aviv"),
            other => panic!("unexpected action kind {other:?}"),
        }
    }

    #[test]
    fn web_search_item_is_filterable_by_kind() {
        let mut engine = SearchEngine::new();
        register(&mut engine);
        let config = AppConfig::default();
        assert!(!engine.search(1, "kind:web hello", &config).items.is_empty());
        assert!(engine.search(2, "kind:pdf hello", &config).items.is_empty());
    }
}
