//! Result providers, conversions, web/dictionary sources and action dispatch for Sift for
//! Windows.
//!
//! Built-in providers registered by [`register_builtin`]:
//! - [`apps`] — Start Menu shortcuts, App Paths, packaged apps
//! - [`settings`] — `ms-settings:` panes, Control Panel applets, special folders
//! - [`commands`] — system actions (lock/sleep/restart/shutdown/…, task manager, terminal…)
//! - [`calculator`] — arithmetic, functions, percent, bases
//! - [`units`] — natural-language unit conversions
//! - [`currency`] — ECB daily rates with offline cache
//! - [`timezone`] — world clock and time-zone conversion
//! - [`web`] — web search fallback, URL detection, cached Wikipedia cards, suggestions
//! - [`dictionary`] — offline WordNet pack (+ optional Wiktionary/online fallback)
//!
//! Actions live in [`actions`] behind [`actions::dispatch`] / [`actions::dispatch_opt`].
//! `placeholder` is kept only for the shell's existing quick-key constants; it is not registered.

pub mod actions;
pub mod apps;
pub mod calculator;
pub mod commands;
pub mod currency;
pub mod dictionary;
pub mod net;
pub mod placeholder;
pub mod scoring;
pub mod settings;
pub mod store;
pub mod timezone;
pub mod units;
pub mod util;
pub mod web;

use std::sync::{Arc, RwLock};

use sift_core::search_engines::PluginEngineSpec;
use sift_core::SearchEngine;

/// Register the built-in provider set with `engine`. Order is not priority: the engine ranks
/// purely by score.
pub fn register_builtin(engine: &mut SearchEngine) {
    register_builtin_with_plugin_engines(engine, Arc::new(RwLock::new(Vec::new())));
}

/// Register the built-in provider set sharing the plugin engine catalog with `PluginManager`, so
/// plugin-contributed search engines resolve in the web provider's catalog.
pub fn register_builtin_with_plugin_engines(
    engine: &mut SearchEngine,
    plugin_engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
) {
    engine.register(Box::new(apps::ApplicationsProvider::new()));
    engine.register(Box::new(settings::SettingsProvider::new()));
    engine.register(Box::new(commands::CommandsProvider::new()));
    engine.register(Box::new(calculator::CalculatorProvider::new()));
    engine.register(Box::new(units::UnitsProvider::new()));
    engine.register(Box::new(currency::CurrencyProvider::new()));
    engine.register(Box::new(timezone::TimezoneProvider::new()));
    engine.register(Box::new(web::WebProvider::new_with_plugin_engines(
        plugin_engines,
    )));
    engine.register(Box::new(dictionary::DictionaryProvider::new()));
}

/// Offline variant of [`register_builtin`] (no network workers) for tests and local-only mode.
pub fn register_builtin_offline(engine: &mut SearchEngine) {
    register_builtin_offline_with_plugin_engines(engine, Arc::new(RwLock::new(Vec::new())));
}

/// Offline variant sharing a plugin engine catalog (tests).
pub fn register_builtin_offline_with_plugin_engines(
    engine: &mut SearchEngine,
    plugin_engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
) {
    engine.register(Box::new(apps::ApplicationsProvider::with_entries(
        Vec::new(),
    )));
    engine.register(Box::new(settings::SettingsProvider::new()));
    engine.register(Box::new(commands::CommandsProvider::new()));
    engine.register(Box::new(calculator::CalculatorProvider::new()));
    engine.register(Box::new(units::UnitsProvider::new()));
    engine.register(Box::new(currency::CurrencyProvider::offline()));
    engine.register(Box::new(timezone::TimezoneProvider::new()));
    engine.register(Box::new(web::WebProvider::offline_with_plugin_engines(
        plugin_engines,
    )));
    engine.register(Box::new(dictionary::DictionaryProvider::offline()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;
    use sift_core::model::ResultCategory;

    fn engine() -> SearchEngine {
        let mut engine = SearchEngine::new();
        register_builtin_offline(&mut engine);
        engine
    }

    #[test]
    fn builtin_registers_all_provider_ids_and_is_pluggin_clean() {
        let mut engine = SearchEngine::new();
        register_builtin_offline(&mut engine);
        let ids = engine.provider_ids();
        for expected in [
            "apps",
            "settings",
            "commands",
            "calculator",
            "units",
            "currency",
            "timezone",
            "web",
            "dictionary",
        ] {
            assert!(
                ids.contains(&expected),
                "missing provider {expected}: {ids:?}"
            );
        }
        assert!(
            !ids.contains(&"placeholder"),
            "placeholder provider must not be registered"
        );
        assert_eq!(ids.len(), 9);
    }

    #[test]
    fn real_queries_route_to_the_right_providers() {
        let engine = engine();
        let config = AppConfig::default();

        let calc = engine.search(1, "956*23.94", &config);
        assert_eq!(calc.items[0].provider, "calculator");
        assert_eq!(calc.items[0].title, "22886.64");
        assert_eq!(calc.items[0].category, ResultCategory::Calculation);

        let units = engine.search(2, "10 km in miles", &config);
        assert_eq!(units.items[0].provider, "units");
        assert!(units.items[0].title.ends_with(" mi"));

        let time = engine.search(3, "time in Tokyo", &config);
        assert_eq!(time.items[0].provider, "timezone");
        assert!(time.items[0].title.ends_with("in Tokyo"));

        let settings = engine.search(4, "night light", &config);
        assert_eq!(settings.items[0].provider, "settings");
        assert_eq!(settings.items[0].title, "Night Light");

        let commands = engine.search(5, "task manager", &config);
        assert_eq!(commands.items[0].provider, "commands");
        assert_eq!(commands.items[0].title, "Task Manager");

        let dict = engine.search(6, "computer", &config);
        assert!(dict
            .items
            .iter()
            .any(|i| i.provider == "dictionary" && i.title == "computer"));

        let web = engine.search(7, "weather tel aviv", &config);
        assert!(web
            .items
            .iter()
            .any(|i| i.provider == "web" && i.category == ResultCategory::WebSearch));

        let url = engine.search(8, "example.com", &config);
        assert!(url
            .items
            .iter()
            .any(|i| i.provider == "web" && i.title.contains("example.com")));
    }

    #[test]
    fn sift_settings_quick_key_still_works() {
        let engine = engine();
        let config = AppConfig::default();
        let response = engine.search(1, "Settings", &config);
        let sift = response
            .items
            .iter()
            .find(|i| i.provider == "settings" && i.id == "setting:sift")
            .expect("Sift Settings quick key");
        assert_eq!(sift.actions[0].id, placeholder::ACTION_OPEN_SETTINGS);
        assert!(response.items.iter().any(|i| i.title == "Windows Settings"));
    }

    #[test]
    fn kind_filters_keep_working_with_providers() {
        let engine = engine();
        let mut config = AppConfig::default();
        config.search.max_results = 20;
        let settings = engine.search(1, "kind:settings sound", &config);
        assert!(!settings.items.is_empty());
        assert!(settings
            .items
            .iter()
            .all(|i| i.category == ResultCategory::SystemSetting));
        let web = engine.search(2, "kind:web hello", &config);
        assert!(web.items.iter().any(|i| i.provider == "web"));
        let commands = engine.search(3, "kind:command lock", &config);
        assert!(commands.items.iter().any(|i| i.provider == "commands"));
    }

    #[test]
    fn search_engine_keywords_route_through_engine_and_config() {
        use sift_core::search_engines::PluginEngineSpec;
        use std::sync::{Arc, RwLock};

        let engine = engine();
        let mut config = AppConfig::default();
        let res = engine.search(1, "g rust async", &config);
        let google = res
            .items
            .iter()
            .find(|i| i.provider == "web" && i.title.contains("Search Google for"))
            .expect("keyword-scoped Google row");
        assert_eq!(google.metadata.get("engineId").map(String::as_str), Some("google"));
        match &google.preview {
            sift_core::PreviewData::SearchEngine { engine_id, .. } => {
                assert_eq!(engine_id, "google")
            }
            other => panic!("expected engine preview, got {other:?}"),
        }
        let hint = engine.search(2, "!yt", &config);
        assert!(hint
            .items
            .iter()
            .any(|i| i.title == "YouTube \u{2014} type to search" && i.actions.is_empty()));

        // Config default engine drives the plain fallback row.
        config.search_engines.default_engine = "duckduckgo".into();
        let plain = engine.search(3, "weather tel aviv", &config);
        let fallback = plain
            .items
            .iter()
            .find(|i| i.provider == "web" && i.category == ResultCategory::WebSearch)
            .expect("web fallback row");
        assert!(fallback.subtitle.as_deref().unwrap().contains("DuckDuckGo"));

        // Plugin-contributed engines resolve through the shared handle.
        let handle = Arc::new(RwLock::new(vec![PluginEngineSpec {
            plugin_id: "mdn".into(),
            label: "MDN".into(),
            keyword: "mdn".into(),
            url_template: "https://developer.mozilla.org/en-US/search?q={query}".into(),
            suggestion_url: None,
            color: "#1B1B1B".into(),
            description: "Docs".into(),
        }]));
        let mut plugin_engine = SearchEngine::new();
        register_builtin_offline_with_plugin_engines(&mut plugin_engine, handle.clone());
        let res = plugin_engine.search(4, "mdn fetch api", &AppConfig::default());
        let row = res
            .items
            .iter()
            .find(|i| i.provider == "web" && i.title == "Search MDN for \u{201c}fetch api\u{201d}")
            .expect("plugin engine row");
        match &row.actions[0].kind {
            sift_core::ActionKind::OpenUrl { url } => {
                assert_eq!(url, "https://developer.mozilla.org/en-US/search?q=fetch+api")
            }
            other => panic!("unexpected action {other:?}"),
        }
        // Once the plugin stops contributing its engine (disabled/removed) the keyword falls back.
        handle.write().unwrap().clear();
        let gone = plugin_engine.search(5, "mdn fetch api", &AppConfig::default());
        assert!(gone
            .items
            .iter()
            .any(|i| i.provider == "web" && i.title.contains("Search the web for")));
    }

    #[test]
    fn dry_run_dispatch_for_provider_items() {
        use crate::actions::{dispatch_with, DispatchMode};
        let engine = engine();
        let config = AppConfig::default();
        let calc = engine.search(1, "6*7", &config);
        let item = &calc.items[0];
        let outcome = dispatch_with(&item.id, &item.actions[0].id, DispatchMode::DryRun);
        assert!(outcome.message.unwrap().contains("42"));

        let settings = engine.search(2, "display", &config);
        let item = &settings.items[0];
        let outcome = dispatch_with(&item.id, &item.actions[0].id, DispatchMode::DryRun);
        assert!(outcome.message.unwrap().contains("ms-settings:display"));

        let commands = engine.search(3, "lock pc", &config);
        let item = &commands.items[0];
        let outcome = dispatch_with(&item.id, &item.actions[0].id, DispatchMode::DryRun);
        assert!(outcome.message.unwrap().contains("LockWorkStation"));
    }
}
