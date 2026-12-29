//! Applications provider: Start Menu shortcuts (user + all users), registry App Paths,
//! packaged/UWP apps from `shell:AppsFolder`, and a few well-known Windows tools. Resolves
//! `.lnk` targets through `IShellLinkW`, caches the catalog under `%APPDATA%\Sift\cache`,
//! refreshes in the background, and ranks with name/alias/fuzzy matching plus usage boost.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::scoring;
use crate::store;
use crate::util::{encode_payload, normalize, now_unix, read_json_file, write_json_file};

pub const PROVIDER_ID: &str = "apps";
pub const ACTION_OPEN: &str = "sp.app.open";
pub const ACTION_REVEAL: &str = "sp.app.reveal";
pub const ACTION_RUN_AS_ADMIN: &str = "sp.app.run-as-admin";

const CACHE_VERSION: u32 = 1;
const CACHE_TTL_SECS: u64 = 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppSource {
    StartMenu,
    AppPath,
    Uwp,
    System,
}

impl AppSource {
    fn label(self) -> &'static str {
        match self {
            AppSource::StartMenu => "Start Menu",
            AppSource::AppPath => "App Paths",
            AppSource::Uwp => "Packaged app",
            AppSource::System => "Windows tool",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppEntry {
    pub item_id: String,
    pub name: String,
    /// `.lnk`/`.exe` path for desktop apps, or the AUMID for packaged apps.
    pub launch_target: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub shortcut_path: Option<String>,
    #[serde(default)]
    pub aumid: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub icon_path: Option<String>,
    #[serde(default)]
    pub broken: bool,
    pub source: AppSource,
}

impl AppEntry {
    pub fn is_uwp(&self) -> bool {
        self.aumid.is_some() && self.source == AppSource::Uwp
    }

    fn console_hint(&self) -> bool {
        let name = self.name.to_lowercase();
        name.contains("command prompt") || name.contains("powershell") || name.contains("terminal")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AppCacheFile {
    version: u32,
    built_at: u64,
    entries: Vec<AppEntry>,
}

pub fn cache_path() -> PathBuf {
    crate::util::cache_dir("apps-catalog.json")
}

pub fn save_catalog_to(path: &Path, entries: &[AppEntry]) -> bool {
    let file = AppCacheFile {
        version: CACHE_VERSION,
        built_at: now_unix(),
        entries: entries.to_vec(),
    };
    write_json_file(path, &file)
}

fn load_catalog_from(path: &Path) -> Option<(Vec<AppEntry>, u64)> {
    let file = read_json_file::<AppCacheFile>(path)?;
    if file.version != CACHE_VERSION {
        return None;
    }
    Some((file.entries, file.built_at))
}

fn start_menu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Some(programdata) = std::env::var_os("PROGRAMDATA") {
        dirs.push(
            PathBuf::from(programdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    dirs
}

fn should_skip_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    if lower.is_empty() {
        return true;
    }
    const SKIP: &[&str] = &[
        "uninstall",
        "unins",
        "remove ",
        "help",
        "readme",
        "read me",
        "license",
        "licence",
        "changelog",
        "release notes",
        "documentation",
        "website",
        "homepage",
        "manual",
        "repair",
        "modify",
        "setup",
        "installer",
        "uninstaller",
        "default programs",
        "command prompt",
    ];
    if SKIP
        .iter()
        .any(|kw| lower == *kw || lower.starts_with(kw) || lower.ends_with(&format!(" {kw}")))
    {
        return true;
    }
    lower.starts_with("unins") || lower.contains("uninstall")
}

fn collect_lnk_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 || out.len() > 3000 {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if name.eq_ignore_ascii_case("Startup") {
                continue;
            }
            collect_lnk_files(&path, depth + 1, out);
        } else {
            let lower = name.to_lowercase();
            if lower.ends_with(".lnk") || lower.ends_with(".url") {
                out.push(path);
            }
        }
    }
}

fn clean_display_name(raw: &str) -> String {
    let mut name = raw.trim().to_string();
    for suffix in [" - Shortcut", " (x64)", " (x86)", " (64-bit)", " (32-bit)"] {
        if name.to_lowercase().ends_with(&suffix.to_lowercase()) {
            let cut = name.len() - suffix.len();
            name = name[..cut].trim().to_string();
        }
    }
    name
}

fn push_alias(aliases: &mut Vec<String>, alias: &str, name: &str) {
    let alias = clean_display_name(alias);
    if alias.is_empty() || alias.len() > 80 {
        return;
    }
    let lower = alias.to_lowercase();
    if lower == name.to_lowercase() {
        return;
    }
    if !aliases.iter().any(|a| a.eq_ignore_ascii_case(&alias)) {
        aliases.push(alias);
    }
}

fn add_name_variants(aliases: &mut Vec<String>, name: &str) {
    let name = clean_display_name(name);
    for prefix in ["Microsoft ", "Windows "] {
        if name.len() > prefix.len() && name.to_lowercase().starts_with(&prefix.to_lowercase()) {
            push_alias(aliases, &name[prefix.len()..], &name);
        }
    }
}

fn file_stem(path: &Path) -> Option<String> {
    path.file_stem()
        .map(|s| s.to_string_lossy().trim().to_string())
        .filter(|s| !s.is_empty())
}

fn normalize_path_key(path: &str) -> String {
    path.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .to_lowercase()
}

/// Enumerate the real machine (Windows): Start Menu `.lnk`/`.url`, registry App Paths,
/// `shell:AppsFolder` packaged apps, and well-known Windows tools.
pub fn enumerate_apps() -> Vec<AppEntry> {
    let mut entries: Vec<AppEntry> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut seen_targets: HashSet<String> = HashSet::new();
    let mut seen_aumids: HashSet<String> = HashSet::new();

    // 1) Start Menu shortcuts.
    let mut lnk_files = Vec::new();
    for dir in start_menu_dirs() {
        collect_lnk_files(&dir, 0, &mut lnk_files);
    }
    lnk_files.sort();
    for lnk in lnk_files {
        let Some(stem) = file_stem(&lnk) else {
            continue;
        };
        let name = clean_display_name(&stem);
        if should_skip_name(&name) {
            continue;
        }
        let lnk_str = lnk.to_string_lossy().to_string();
        let lower_ext = lnk_str.to_lowercase();
        if lower_ext.ends_with(".url") {
            // Internet shortcuts are links, not applications; skip.
            continue;
        }
        let info = sift_platform::shell::resolve_shortcut(&lnk).unwrap_or_default();
        if let Some(aumid) = info.aumid.clone() {
            let aumid_key = aumid.to_lowercase();
            if !seen_aumids.insert(aumid_key) || !seen_names.insert(name.to_lowercase()) {
                continue;
            }
            let mut aliases = Vec::new();
            add_name_variants(&mut aliases, &name);
            entries.push(AppEntry {
                item_id: format!("app:aumid:{}", encode_payload(&aumid)),
                name,
                launch_target: aumid.clone(),
                target: None,
                shortcut_path: Some(lnk_str),
                aumid: Some(aumid),
                aliases,
                icon_path: Some(lnk.to_string_lossy().to_string()),
                broken: false,
                source: AppSource::StartMenu,
            });
            continue;
        }
        let target = info.target.clone();
        let broken = match &target {
            Some(path) => !Path::new(path).exists(),
            None => false,
        };
        let target_key = target
            .as_deref()
            .map(normalize_path_key)
            .unwrap_or_else(|| normalize_path_key(&lnk_str));
        if !seen_targets.insert(target_key) {
            continue;
        }
        if !seen_names.insert(name.to_lowercase()) {
            continue;
        }
        let mut aliases = Vec::new();
        add_name_variants(&mut aliases, &name);
        if let Some(target) = &target {
            if let Some(stem) = file_stem(Path::new(target)) {
                push_alias(&mut aliases, &stem, &name);
            }
        }
        if let Some(desc) = &info.description {
            if desc.len() <= 60 && !desc.contains('\n') {
                push_alias(&mut aliases, desc, &name);
            }
        }
        entries.push(AppEntry {
            item_id: format!("app:file:{}", encode_payload(&lnk_str)),
            name,
            launch_target: lnk_str.clone(),
            target,
            shortcut_path: Some(lnk_str),
            aumid: None,
            aliases,
            icon_path: info
                .icon_path
                .clone()
                .or_else(|| Some(lnk.to_string_lossy().to_string())),
            broken,
            source: AppSource::StartMenu,
        });
    }

    // 2) Registry App Paths (HKLM + HKCU).
    for (exe_name, exe_path) in sift_platform::shell::registry_app_paths() {
        let name = clean_display_name(&exe_name.trim_end_matches(".exe").trim_end_matches(".EXE"));
        if name.is_empty() || should_skip_name(&name) {
            continue;
        }
        let target_key = normalize_path_key(&exe_path);
        if seen_targets.contains(&target_key) {
            continue;
        }
        if seen_names.contains(&name.to_lowercase()) {
            continue;
        }
        seen_targets.insert(target_key);
        seen_names.insert(name.to_lowercase());
        let mut aliases = Vec::new();
        add_name_variants(&mut aliases, &name);
        entries.push(AppEntry {
            item_id: format!("app:file:{}", encode_payload(&exe_path)),
            name,
            launch_target: exe_path.clone(),
            target: Some(exe_path.clone()),
            shortcut_path: None,
            aumid: None,
            aliases,
            icon_path: Some(exe_path),
            broken: false,
            source: AppSource::AppPath,
        });
    }

    // 3) Packaged / UWP apps from shell:AppsFolder.
    for app in sift_platform::shell::enumerate_apps_folder() {
        let name = clean_display_name(&app.name);
        if name.is_empty() || should_skip_name(&name) {
            continue;
        }
        let aumid_key = app.aumid.to_lowercase();
        if !seen_aumids.insert(aumid_key) {
            continue;
        }
        if seen_names.contains(&name.to_lowercase()) {
            continue;
        }
        seen_names.insert(name.to_lowercase());
        let mut aliases = Vec::new();
        add_name_variants(&mut aliases, &name);
        if !app.aumid.is_empty() {
            push_alias(&mut aliases, &app.aumid, &name);
        }
        let icon_path = app
            .install_path
            .as_ref()
            .filter(|p| !p.trim().is_empty())
            .cloned()
            .or_else(|| Some(format!("shell:AppsFolder\\{}", app.aumid)));
        entries.push(AppEntry {
            item_id: format!("app:aumid:{}", encode_payload(&app.aumid)),
            name,
            launch_target: app.aumid.clone(),
            target: app.install_path,
            shortcut_path: None,
            aumid: Some(app.aumid),
            aliases,
            icon_path,
            broken: false,
            source: AppSource::Uwp,
        });
    }

    // 4) Well-known Windows tools (only when not already represented).
    let windir = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    for (name, exe) in [
        ("Notepad", "notepad.exe"),
        ("Paint", "mspaint.exe"),
        ("Calculator", "calc.exe"),
    ] {
        if seen_names.contains(&name.to_lowercase()) {
            continue;
        }
        let path = windir.join("System32").join(exe);
        if !path.exists() {
            continue;
        }
        let path_str = path.to_string_lossy().to_string();
        if !seen_targets.insert(normalize_path_key(&path_str)) {
            continue;
        }
        seen_names.insert(name.to_lowercase());
        let mut aliases = Vec::new();
        push_alias(&mut aliases, exe.trim_end_matches(".exe"), name);
        entries.push(AppEntry {
            item_id: format!("app:file:{}", encode_payload(&path_str)),
            name: name.to_string(),
            launch_target: path_str.clone(),
            target: Some(path_str.clone()),
            shortcut_path: None,
            aumid: None,
            aliases,
            icon_path: Some(path_str),
            broken: false,
            source: AppSource::System,
        });
    }

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    entries
}

pub struct ApplicationsProvider {
    catalog: Arc<RwLock<Vec<AppEntry>>>,
    refreshing: Arc<AtomicBool>,
    allow_refresh: bool,
}

impl Default for ApplicationsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ApplicationsProvider {
    /// Production constructor: reads the on-disk catalog and refreshes it on a background thread
    /// when missing or stale (never blocks the search path).
    pub fn new() -> Self {
        let path = cache_path();
        let (entries, built_at) = load_catalog_from(&path).unwrap_or((Vec::new(), 0));
        let stale = built_at == 0
            || now_unix().saturating_sub(built_at) > CACHE_TTL_SECS
            || entries.is_empty();
        let provider = Self {
            catalog: Arc::new(RwLock::new(entries)),
            refreshing: Arc::new(AtomicBool::new(false)),
            allow_refresh: true,
        };
        if stale {
            provider.refresh_background();
        }
        provider
    }

    /// Deterministic constructor with injected entries (tests, tools).
    pub fn with_entries(entries: Vec<AppEntry>) -> Self {
        Self {
            catalog: Arc::new(RwLock::new(entries)),
            refreshing: Arc::new(AtomicBool::new(false)),
            allow_refresh: false,
        }
    }

    /// Refresh the catalog synchronously and persist it to the cache (device tooling/tests).
    pub fn refresh_now(&self) -> usize {
        let entries = enumerate_apps();
        let count = entries.len();
        save_catalog_to(&cache_path(), &entries);
        *self.catalog.write().unwrap_or_else(|p| p.into_inner()) = entries;
        count
    }

    fn refresh_background(&self) {
        if !self.allow_refresh || self.refreshing.swap(true, Ordering::SeqCst) {
            return;
        }
        let catalog = Arc::clone(&self.catalog);
        let refreshing = Arc::clone(&self.refreshing);
        let spawned = std::thread::Builder::new()
            .name("sift-apps-refresh".into())
            .spawn(move || {
                let entries = enumerate_apps();
                let count = entries.len();
                save_catalog_to(&cache_path(), &entries);
                *catalog.write().unwrap_or_else(|p| p.into_inner()) = entries;
                log::debug!("apps catalog refreshed: {count} entries");
                refreshing.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.refreshing.store(false, Ordering::SeqCst);
        }
    }

    pub fn catalog_len(&self) -> usize {
        self.catalog.read().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// Force a background refresh when stale (called from `warm_up`).
    pub fn ensure_fresh(&self) {
        if !self.allow_refresh {
            return;
        }
        self.refresh_background();
    }
}

fn action(id: &str, title: &str, primary: bool, shortcut: Option<&str>) -> ResultAction {
    ResultAction {
        id: id.to_string(),
        title: title.to_string(),
        kind: ActionKind::Custom {
            handler: id.to_string(),
        },
        shortcut: shortcut.map(|s| s.to_string()),
        is_primary: primary,
    }
}

fn build_item(entry: &AppEntry, score: f32, live_broken: bool) -> ResultItem {
    let broken = entry.broken || live_broken;
    let uwp = entry.is_uwp();
    let mut subtitle_parts = vec![entry.source.label().to_string()];
    if uwp {
        if let Some(aumid) = &entry.aumid {
            subtitle_parts.push(aumid.clone());
        }
    } else if let Some(target) = &entry.target {
        subtitle_parts.push(target.clone());
    } else if let Some(shortcut) = &entry.shortcut_path {
        subtitle_parts.push(shortcut.clone());
    }
    if broken {
        subtitle_parts.push("target missing (stale shortcut)".into());
    }
    if entry.console_hint() {
        subtitle_parts.push("console".into());
    }
    let icon = if uwp {
        IconRef::App {
            path: format!(
                "shell:AppsFolder\\{}",
                entry.aumid.clone().unwrap_or_default()
            ),
        }
    } else if let Some(shortcut) = entry
        .shortcut_path
        .clone()
        .filter(|s| !s.trim().is_empty())
    {
        // Start Menu / desktop shortcuts: resolve the `.lnk` so its IconLocation (custom icon
        // path + icon index) wins over the target executable's default icon, like Explorer.
        IconRef::App { path: shortcut }
    } else if let Some(path) = entry
        .target
        .clone()
        .or_else(|| entry.icon_path.clone())
    {
        IconRef::App { path }
    } else {
        IconRef::Symbol { name: "app".into() }
    };
    let mut item = ResultItem::new(
        entry.item_id.clone(),
        entry.name.clone(),
        ResultCategory::Application,
        icon,
        score,
        PROVIDER_ID,
    )
    .with_subtitle(subtitle_parts.join(" · "))
    .with_metadata("kind", "app")
    .with_metadata("appId", entry.item_id.clone())
    .with_metadata(
        "source",
        match entry.source {
            AppSource::StartMenu => "startMenu",
            AppSource::AppPath => "appPaths",
            AppSource::Uwp => "uwp",
            AppSource::System => "system",
        },
    );
    if let Some(aumid) = &entry.aumid {
        item.metadata.insert("aumid".into(), aumid.clone());
    }
    if let Some(target) = &entry.target {
        item.metadata.insert("target".into(), target.clone());
    }
    if let Some(shortcut) = &entry.shortcut_path {
        item.metadata.insert("path".into(), shortcut.clone());
    }
    if broken {
        item.metadata.insert("broken".into(), "true".into());
    }
    let copy_value = if uwp {
        entry.aumid.clone().unwrap_or_default()
    } else {
        entry
            .shortcut_path
            .clone()
            .or_else(|| entry.target.clone())
            .unwrap_or_else(|| entry.launch_target.clone())
    };
    item.actions
        .push(action(ACTION_OPEN, "Open", true, Some("Enter")));
    item.actions.push(action(
        ACTION_REVEAL,
        if uwp {
            "Show in Apps Folder"
        } else {
            "Show in Explorer"
        },
        false,
        None,
    ));
    if !uwp {
        item.actions.push(action(
            ACTION_RUN_AS_ADMIN,
            "Run as Administrator",
            false,
            Some("Ctrl+Shift+Enter"),
        ));
    }
    item.actions.push(ResultAction {
        id: format!("sp.copy:{}", encode_payload(&copy_value)),
        title: if uwp { "Copy AUMID" } else { "Copy Path" }.into(),
        kind: ActionKind::CopyText { text: copy_value },
        shortcut: None,
        is_primary: false,
    });
    item.badge = Some(if broken { "Missing" } else { "Application" }.into());
    let mut body = format!("{}\n\n{}", entry.name, entry.source.label());
    if let Some(target) = &entry.target {
        body.push_str(&format!("\nTarget: {target}"));
    }
    if let Some(shortcut) = &entry.shortcut_path {
        body.push_str(&format!("\nShortcut: {shortcut}"));
    }
    if let Some(aumid) = &entry.aumid {
        body.push_str(&format!("\nAUMID: {aumid}"));
    }
    if let Some(icon) = &entry.icon_path {
        body.push_str(&format!("\nIcon: {icon}"));
    }
    if broken {
        body.push_str("\n\nThis shortcut points at a missing target. It can still be opened through the shell, but it may fail.");
    }
    item.preview = PreviewData::Text {
        title: entry.name.clone(),
        body,
        language: None,
    };
    item
}

impl ResultProvider for ApplicationsProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Applications"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::Application]
    }

    fn warm_up(&self) -> sift_core::CoreResult<()> {
        self.ensure_fresh();
        let _ = Duration::from_secs(0);
        Ok(())
    }

    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let text = query.text.trim();
        if text.is_empty() && query.filters.is_empty() {
            return Vec::new();
        }
        // A filter-only query has no textual match; don't return the whole catalog.
        if text.is_empty() {
            return Vec::new();
        }
        let normalized = normalize(text);
        if normalized.is_empty() {
            return Vec::new();
        }
        let fuzzy = ctx.config.search.fuzzy_matching;
        let catalog = self.catalog.read().unwrap_or_else(|p| p.into_inner());
        let mut items: Vec<ResultItem> = Vec::new();
        for entry in catalog.iter() {
            let alias_refs: Vec<&str> = entry.aliases.iter().map(String::as_str).collect();
            let quality = scoring::best_name_score(text, &entry.name, &alias_refs, fuzzy);
            if quality <= 0.0 {
                continue;
            }
            let mut score = 0.96 * quality;
            if score >= 0.94 {
                // Exact/alias-exact app names are the strongest Top Hit candidates.
                score = 0.96 + 0.02 * (quality - 0.94) / 0.06;
            }
            score += store::boost(&entry.item_id);
            let live_broken = entry
                .target
                .as_ref()
                .is_some_and(|target| !Path::new(target).exists());
            if (entry.broken || live_broken) && entry.aumid.is_none() {
                score *= 0.55;
            }
            items.push(build_item(entry, score.min(0.98), live_broken));
        }
        items.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
        items.truncate(30);
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    fn entry(
        name: &str,
        target: Option<&str>,
        aumid: Option<&str>,
        aliases: &[&str],
        broken: bool,
    ) -> AppEntry {
        let item_id = if let Some(aumid) = aumid {
            format!("app:aumid:{}", encode_payload(aumid))
        } else {
            format!("app:file:{}", encode_payload(target.unwrap_or(name)))
        };
        AppEntry {
            item_id,
            name: name.to_string(),
            launch_target: aumid
                .map(|s| s.to_string())
                .or_else(|| target.map(|s| s.to_string()))
                .unwrap_or_else(|| name.to_string()),
            target: target.map(|s| s.to_string()),
            shortcut_path: None,
            aumid: aumid.map(|s| s.to_string()),
            aliases: aliases.iter().map(|s| s.to_string()).collect(),
            icon_path: target.map(|s| s.to_string()),
            broken,
            source: if aumid.is_some() {
                AppSource::Uwp
            } else {
                AppSource::StartMenu
            },
        }
    }

    fn fixture_exe(name: &str) -> String {
        let dir = std::env::temp_dir().join("sift-apps-test-fixtures");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(&path, b"");
        }
        path.to_string_lossy().to_string()
    }

    fn sample_provider() -> ApplicationsProvider {
        let code = fixture_exe("Code.exe");
        let notepad = fixture_exe("notepad.exe");
        let edge = fixture_exe("msedge.exe");
        let installer = fixture_exe("vs_installer.exe");
        ApplicationsProvider::with_entries(vec![
            entry("Visual Studio Code", Some(&code), None, &["Code", "vscode"], false),
            entry("Notepad", Some(&notepad), None, &["notepad"], false),
            entry("Settings", None, Some("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"), &["settings"], false),
            entry("Microsoft Edge", Some(&edge), None, &["Edge"], false),
            entry("Broken App", Some(r"C:\definitely\missing\broken.exe"), None, &[], true),
            entry("Visual Studio Installer", Some(&installer), None, &["Visual Studio Installer"], false),
        ])
    }

    fn search(provider: &ApplicationsProvider, text: &str) -> Vec<ResultItem> {
        let config = AppConfig::default();
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let parsed = sift_core::ParsedQuery::parse(text);
        let query = SearchQuery {
            raw: parsed.raw,
            text: parsed.text,
            terms: parsed.terms,
            phrases: parsed.phrases,
            filters: parsed.filters,
            exclusions: parsed.exclusions,
            expr: parsed.expr,
            limit: 12,
        };
        provider.query(&ctx, &query)
    }

    #[test]
    fn exact_and_prefix_app_names_rank_first() {
        let provider = sample_provider();
        let items = search(&provider, "notepad");
        assert_eq!(items[0].title, "Notepad");
        assert!(items[0].score >= 0.95, "exact app score {}", items[0].score);
        let items = search(&provider, "code");
        assert_eq!(items[0].title, "Visual Studio Code");
        assert!(items[0].score > 0.8);
        let items = search(&provider, "vscode");
        assert_eq!(items[0].title, "Visual Studio Code");
        let items = search(&provider, "edge");
        assert_eq!(items[0].title, "Microsoft Edge");
        // Fuzzy typo tolerance is on by default.
        let items = search(&provider, "notepd");
        assert_eq!(items[0].title, "Notepad");
        assert!(items[0].score < 0.7);
    }

    #[test]
    fn fuzzy_can_be_disabled_by_config() {
        let provider = sample_provider();
        let mut config = AppConfig::default();
        config.search.fuzzy_matching = false;
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let parsed = sift_core::ParsedQuery::parse("notepd");
        let query = SearchQuery {
            raw: parsed.raw,
            text: parsed.text,
            terms: parsed.terms,
            phrases: parsed.phrases,
            filters: parsed.filters,
            exclusions: parsed.exclusions,
            expr: parsed.expr,
            limit: 12,
        };
        assert!(provider.query(&ctx, &query).is_empty());
    }

    #[test]
    fn uwp_entries_use_aumid_actions_and_icons() {
        let provider = sample_provider();
        let items = search(&provider, "settings");
        assert_eq!(items[0].title, "Settings");
        let item = &items[0];
        assert_eq!(item.category, ResultCategory::Application);
        assert_eq!(item.actions[0].id, ACTION_OPEN);
        assert_eq!(item.actions[0].title, "Open");
        assert!(item.actions[0].is_primary);
        assert_eq!(item.actions[1].title, "Show in Apps Folder");
        assert!(item.actions.iter().all(|a| a.id != ACTION_RUN_AS_ADMIN));
        assert!(item.actions.iter().any(|a| a.title == "Copy AUMID"));
        match &item.icon {
            IconRef::App { path } => {
                assert!(path.starts_with("shell:AppsFolder\\windows.immersivecontrolpanel"))
            }
            other => panic!("unexpected icon {other:?}"),
        }
        assert!(item.metadata.get("aumid").is_some());
        assert_eq!(item.metadata.get("source").map(String::as_str), Some("uwp"));

        let desktop = &search(&provider, "notepad")[0];
        assert_eq!(desktop.actions[1].title, "Show in Explorer");
        assert!(desktop
            .actions
            .iter()
            .any(|a| a.id == ACTION_RUN_AS_ADMIN && a.title == "Run as Administrator"));
        assert!(desktop.actions.iter().any(|a| a.title == "Copy Path"));
        match &desktop.icon {
            IconRef::App { path } => assert!(path.ends_with("notepad.exe")),
            other => panic!("unexpected icon {other:?}"),
        }
        assert!(matches!(desktop.preview, PreviewData::Text { .. }));
    }

    #[test]
    fn shortcut_entries_prefer_the_lnk_so_custom_icon_locations_apply() {
        let mut shortcut_entry = entry(
            "Custom Icon App",
            Some(r"C:\Program Files\Vendor\app.exe"),
            None,
            &[],
            false,
        );
        shortcut_entry.shortcut_path = Some(
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Custom Icon App.lnk".into(),
        );
        let provider = ApplicationsProvider::with_entries(vec![shortcut_entry]);
        let items = search(&provider, "custom icon");
        assert_eq!(items[0].title, "Custom Icon App");
        match &items[0].icon {
            IconRef::App { path } => {
                assert!(path.ends_with("Custom Icon App.lnk"), "unexpected icon path {path}");
            }
            other => panic!("unexpected icon {other:?}"),
        }
        // App Paths / system entries without a shortcut keep pointing at the executable.
        let exe = fixture_exe("NoShortcut.exe");
        let provider = ApplicationsProvider::with_entries(vec![entry(
            "No Shortcut",
            Some(&exe),
            None,
            &[],
            false,
        )]);
        let items = search(&provider, "no shortcut");
        match &items[0].icon {
            IconRef::App { path } => assert_eq!(path, &exe),
            other => panic!("unexpected icon {other:?}"),
        }
    }

    #[test]
    fn broken_entries_are_penalized_and_labelled() {
        let provider = sample_provider();
        let items = search(&provider, "broken app");
        assert_eq!(items[0].title, "Broken App");
        assert_eq!(
            items[0].metadata.get("broken").map(String::as_str),
            Some("true")
        );
        assert!(items[0]
            .subtitle
            .as_ref()
            .unwrap()
            .contains("target missing"));
        assert_eq!(items[0].badge.as_deref(), Some("Missing"));
        assert!(items[0].score < 0.55);
    }

    #[test]
    fn cache_roundtrip_and_enrichment_rules() {
        let dir = std::env::temp_dir().join(format!("sift-apps-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("apps-catalog.json");
        let entries = sample_provider().catalog.read().unwrap().clone();
        assert!(save_catalog_to(&path, &entries));
        let (loaded, built_at) = load_catalog_from(&path).expect("cache reload");
        assert_eq!(loaded.len(), entries.len());
        assert!(built_at > 0);
        std::fs::write(&path, "{bad json").unwrap();
        assert!(load_catalog_from(&path).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skip_rules_filter_uninstallers_and_help() {
        assert!(should_skip_name("Uninstall Foo"));
        assert!(should_skip_name("Foo Help"));
        assert!(should_skip_name("ReadMe"));
        assert!(should_skip_name("Foo Release Notes"));
        assert!(!should_skip_name("Visual Studio Code"));
        assert!(!should_skip_name("Notepad"));
        assert_eq!(clean_display_name("Firefox (x64)"), "Firefox");
        assert_eq!(clean_display_name("App - Shortcut"), "App");
    }

    #[test]
    fn real_enumeration_finds_system_and_packaged_apps() {
        // Integration-ish check on the build device; tolerant on minimal CI images.
        let entries = enumerate_apps();
        assert!(
            !entries.is_empty(),
            "expected at least a few apps on Windows"
        );
        let names: Vec<String> = entries.iter().map(|e| e.name.to_lowercase()).collect();
        // Every entry must have a stable encoded id and a launch target.
        for entry in &entries {
            assert!(
                entry.item_id.starts_with("app:file:") || entry.item_id.starts_with("app:aumid:")
            );
            assert!(!entry.launch_target.is_empty());
            assert!(!entry.name.is_empty());
        }
        // No duplicate names (case-insensitive).
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "duplicate app names in catalog");
        // At least one well-known tool or packaged app should exist on a normal Windows install.
        let has_known = names.iter().any(|n| {
            matches!(
                n.as_str(),
                "notepad" | "settings" | "calculator" | "paint" | "file explorer"
            )
        }) || entries.iter().any(|e| e.aumid.is_some());
        assert!(
            has_known,
            "no well-known apps found in enumeration (found {names:?})"
        );
    }
}
