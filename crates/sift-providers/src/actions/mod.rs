//! Action dispatch for all built-in providers. The shell calls [`dispatch_opt`] (or
//! [`dispatch`]) with the ids returned by `perform_action`; `None` means "not a providers action"
//! and the shell handles it (e.g. `app.open-settings` opens the Settings window).
//!
//! Item id grammar:
//! - `app:file:<b64url path>` / `app:aumid:<b64url aumid>` — applications
//! - `setting:<b64url target>` — `ms-settings:` pane, control applet, `.msc`/`.exe`, shell folder
//! - `command:<id>` — system actions (`lock`, `sleep`, `restart`, `shutdown`, `signout`,
//!   `empty-recycle-bin`, `task-manager`, `run-dialog`, `terminal`, `powershell`, `cmd`,
//!   `control-panel`, `windows-settings`, `screenshot`, `file-explorer`, `calculator`)
//! - `calc:<b64url result>`, `unit:<b64url result>`, `currency:<b64url result>`,
//!   `tz:<b64url time>`, `dict:<b64url word>`, `web:*:<b64url url>`
//!
//! Action ids:
//! - `sp.copy:<b64url text>` — put text on the clipboard (Copy Result / Copy Definition …)
//! - `sp.open-url` or `sp.open-url:<b64url url>` — open an allowed URI with the shell
//! - `sp.open-target:<b64url target>` — open a settings/control/shell target
//! - `sp.app.open`, `sp.app.reveal`, `sp.app.run-as-admin` — application actions
//! - `sp.command:<id>` — system command (destructive ones require a second invocation within
//!   15 seconds; the first returns `Stub` with a confirmation prompt)
//! - `sp.calc.open` — launch `calc.exe`
//!
//! `DispatchMode::DryRun` (or `SIFT_ACTIONS_DRY_RUN=1`, with the pre-rename variable name as an
//! accepted alias) never touches the OS: it returns the
//! formatted command / description instead, keeping the same confirmation semantics.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use sift_core::model::{ActionOutcome, ActionStatus};

use crate::commands;
use crate::util::{decode_payload, encode_payload};

pub const ACTION_COPY_PREFIX: &str = "sp.copy:";
pub const ACTION_OPEN_URL: &str = "sp.open-url";
pub const ACTION_OPEN_TARGET_PREFIX: &str = "sp.open-target:";
pub const ACTION_APP_OPEN: &str = "sp.app.open";
pub const ACTION_APP_REVEAL: &str = "sp.app.reveal";
pub const ACTION_APP_RUN_AS_ADMIN: &str = "sp.app.run-as-admin";
pub const ACTION_COMMAND_PREFIX: &str = "sp.command:";
pub const ACTION_CALC_OPEN: &str = "sp.calc.open";

const CONFIRM_WINDOW: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchMode {
    Live,
    DryRun,
}

impl DispatchMode {
    pub fn from_env() -> Self {
        match sift_core::env::var("ACTIONS_DRY_RUN") {
            Some(value)
                if matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                ) =>
            {
                DispatchMode::DryRun
            }
            _ => DispatchMode::Live,
        }
    }
}

fn confirmations() -> &'static Mutex<HashMap<String, Instant>> {
    static PENDING: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_confirmations() -> std::sync::MutexGuard<'static, HashMap<String, Instant>> {
    confirmations().lock().unwrap_or_else(|p| p.into_inner())
}

/// Returns true when this invocation is the confirmed second step for `key`.
fn take_confirmation(key: &str) -> bool {
    let mut guard = lock_confirmations();
    let now = Instant::now();
    guard.retain(|_, at| now.duration_since(*at) <= CONFIRM_WINDOW);
    match guard.remove(key) {
        Some(at) if now.duration_since(at) <= CONFIRM_WINDOW => true,
        _ => {
            guard.insert(key.to_string(), now);
            false
        }
    }
}

#[cfg(test)]
fn reset_confirmations() {
    lock_confirmations().clear();
}

fn is_dry_run(mode: DispatchMode) -> bool {
    mode == DispatchMode::DryRun
}

fn decode_item(item_id: &str) -> Option<&str> {
    item_id.split_once(':').map(|(_, rest)| rest)
}

fn app_target(item_id: &str) -> Option<AppTarget> {
    if let Some(rest) = item_id.strip_prefix("app:file:") {
        return decode_payload(rest).map(AppTarget::File);
    }
    if let Some(rest) = item_id.strip_prefix("app:aumid:") {
        return decode_payload(rest).map(AppTarget::Aumid);
    }
    None
}

enum AppTarget {
    File(String),
    Aumid(String),
}

fn url_payload(action_id: &str) -> Option<String> {
    action_id
        .strip_prefix("sp.open-url:")
        .and_then(decode_payload)
}

fn url_from_item(item_id: &str) -> Option<String> {
    for prefix in ["web:url:", "web:search:", "web:engine:", "web:wiki:", "web:suggest:"] {
        if let Some(rest) = item_id.strip_prefix(prefix) {
            return decode_payload(rest);
        }
    }
    None
}

fn allowed_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if let Some(idx) = lower.find(':') {
        let scheme = &lower[..idx];
        if matches!(
            scheme,
            "http"
                | "https"
                | "mailto"
                | "ms-settings"
                | "ms-screenclip"
                | "tel"
                | "sms"
                | "msteams"
                | "ftp"
        ) {
            return true;
        }
    }
    false
}

fn open_allowed_url(url: &str, mode: DispatchMode, item_id: &str) -> ActionOutcome {
    if !allowed_url(url) {
        return ActionOutcome::failed(format!("Refused to open URL with disallowed scheme: {url}"));
    }
    if is_dry_run(mode) {
        return ActionOutcome::executed(format!("Would open URL: {url}"), false);
    }
    let result = sift_platform::shell::shell_open(url).or_else(|err| {
        if url.starts_with("ms-settings:") || url.starts_with("ms-screenclip:") {
            sift_platform::shell::shell_execute("explorer.exe", Some(url), None)
                .map_err(|_| err)
        } else {
            Err(err)
        }
    });
    match result {
        Ok(()) => {
            crate::store::record(item_id);
            ActionOutcome::executed(format!("Opened {url}"), true)
        }
        Err(err) => ActionOutcome::failed(format!("Could not open {url}: {err}")),
    }
}

/// Human-readable command for a settings/control target (dry-run + tests).
pub fn describe_target(target: &str) -> String {
    if let Some(rest) = target.strip_prefix("control:") {
        format!("control.exe {rest}")
    } else if target.to_ascii_lowercase().ends_with(".msc") {
        format!("mmc.exe {target}")
    } else if target.to_ascii_lowercase().ends_with(".exe") {
        target.to_string()
    } else {
        format!("explorer.exe / shell open \"{target}\"")
    }
}

fn open_target(target: &str, mode: DispatchMode, item_id: &str) -> ActionOutcome {
    if is_dry_run(mode) {
        return ActionOutcome::executed(format!("Would run: {}", describe_target(target)), false);
    }
    let lower = target.to_ascii_lowercase();
    let result = if let Some(rest) = target.strip_prefix("control:") {
        sift_platform::shell::shell_execute("control.exe", Some(rest), None)
    } else if lower.ends_with(".msc") {
        sift_platform::shell::shell_execute("mmc.exe", Some(target), None)
    } else if lower.ends_with(".exe") {
        sift_platform::shell::shell_execute(target, None, None)
    } else {
        sift_platform::shell::shell_open(target).or_else(|err| {
            if lower.starts_with("ms-settings:") || lower.starts_with("shell:") {
                sift_platform::shell::shell_execute("explorer.exe", Some(target), None)
                    .map_err(|_| err)
            } else {
                Err(err)
            }
        })
    };
    match result {
        Ok(()) => {
            crate::store::record(item_id);
            ActionOutcome::executed(format!("Opened {target}"), true)
        }
        Err(err) => ActionOutcome::failed(format!("Could not open {target}: {err}")),
    }
}

fn launch_program(program: &str, args: Option<&str>, mode: DispatchMode) -> Result<(), String> {
    if is_dry_run(mode) {
        return Ok(());
    }
    sift_platform::shell::shell_execute(program, args, None)
}

fn run_system_command(
    command_id: &str,
    title: &str,
    preview: &str,
    mode: DispatchMode,
    item_id: &str,
) -> ActionOutcome {
    if is_dry_run(mode) {
        return ActionOutcome::executed(format!("Would run: {preview}"), false);
    }
    let result: Result<(), String> = match command_id {
        "lock" => sift_platform::system::lock_workstation(),
        "sleep" => sift_platform::system::sleep(),
        "restart" => sift_platform::system::shutdown(true),
        "shutdown" => sift_platform::system::shutdown(false),
        "signout" => sift_platform::system::sign_out(),
        "empty-recycle-bin" => sift_platform::system::empty_recycle_bin(),
        "task-manager" => launch_program("taskmgr.exe", None, mode),
        "run-dialog" => launch_program("rundll32.exe", Some("shell32.dll,#61"), mode),
        "terminal" => launch_program("wt.exe", None, mode)
            .or_else(|_| launch_program("powershell.exe", None, mode)),
        "powershell" => launch_program("powershell.exe", None, mode),
        "cmd" => launch_program("cmd.exe", None, mode),
        "control-panel" => launch_program("control.exe", None, mode),
        "windows-settings" => sift_platform::shell::shell_open("ms-settings:"),
        "screenshot" => sift_platform::shell::shell_open("ms-screenclip:").or_else(|err| {
            sift_platform::shell::shell_execute("explorer.exe", Some("ms-screenclip:"), None)
                .map_err(|_| err)
        }),
        "file-explorer" => launch_program("explorer.exe", None, mode),
        "calculator" => launch_program("calc.exe", None, mode),
        other => return ActionOutcome::failed(format!("Unknown system command '{other}'")),
    };
    match result {
        Ok(()) => {
            crate::store::record(item_id);
            ActionOutcome::executed(format!("{title} requested"), true)
        }
        Err(err) => ActionOutcome::failed(format!("{title} failed: {err}")),
    }
}

/// Execute a providers action. Returns `None` when the action is not owned by the providers
/// crate (the shell should handle it, e.g. `app.open-settings`).
pub fn dispatch_opt(item_id: &str, action_id: &str) -> Option<ActionOutcome> {
    dispatch_with_opt(item_id, action_id, DispatchMode::from_env())
}

/// Execute a providers action with an explicit mode; `None` when not a providers action.
pub fn dispatch_with_opt(
    item_id: &str,
    action_id: &str,
    mode: DispatchMode,
) -> Option<ActionOutcome> {
    // Shell-owned quick keys.
    if action_id == crate::placeholder::ACTION_OPEN_SETTINGS {
        return None;
    }
    if action_id == crate::placeholder::ACTION_WEB_SEARCH {
        return None;
    }

    // Copy text (payload embedded in the action id).
    if let Some(encoded) = action_id.strip_prefix(ACTION_COPY_PREFIX) {
        let Some(text) = decode_payload(encoded) else {
            return Some(ActionOutcome::failed("Malformed copy action payload"));
        };
        if is_dry_run(mode) {
            return Some(ActionOutcome::executed(
                format!("Would copy to clipboard: {}", truncate_for_message(&text)),
                false,
            ));
        }
        return Some(match sift_platform::clipboard::set_text(&text) {
            Ok(()) => ActionOutcome::executed("Copied to clipboard", false),
            Err(err) => ActionOutcome::failed(format!("Could not copy to clipboard: {err}")),
        });
    }

    // Open URL.
    if action_id == ACTION_OPEN_URL || action_id.starts_with("sp.open-url:") {
        let url = url_payload(action_id)
            .or_else(|| url_from_item(item_id))
            .or_else(|| {
                if item_id.contains("://") || item_id.starts_with("ms-settings:") {
                    Some(item_id.to_string())
                } else {
                    None
                }
            });
        let Some(url) = url else {
            return Some(ActionOutcome::failed("No URL found for open-url action"));
        };
        return Some(open_allowed_url(&url, mode, item_id));
    }

    // Open settings/control/shell target (payload embedded in the action id).
    if let Some(encoded) = action_id.strip_prefix(ACTION_OPEN_TARGET_PREFIX) {
        let Some(target) = decode_payload(encoded) else {
            return Some(ActionOutcome::failed("Malformed target payload"));
        };
        return Some(open_target(&target, mode, item_id));
    }

    // Calculator app.
    if action_id == ACTION_CALC_OPEN {
        if is_dry_run(mode) {
            return Some(ActionOutcome::executed("Would open Calculator", false));
        }
        return Some(match sift_platform::shell::shell_open("calc.exe") {
            Ok(()) => ActionOutcome::executed("Opened Calculator", true),
            Err(err) => ActionOutcome::failed(format!("Could not open Calculator: {err}")),
        });
    }

    // Application actions.
    if action_id == ACTION_APP_OPEN
        || action_id == ACTION_APP_REVEAL
        || action_id == ACTION_APP_RUN_AS_ADMIN
    {
        let Some(target) = app_target(item_id) else {
            return Some(ActionOutcome::failed(format!(
                "Action '{action_id}' needs an app item id"
            )));
        };
        return Some(match (action_id, target) {
            (ACTION_APP_OPEN, AppTarget::File(path)) => {
                if is_dry_run(mode) {
                    ActionOutcome::executed(format!("Would open app: {path}"), false)
                } else {
                    match sift_platform::shell::shell_open(&path) {
                        Ok(()) => {
                            crate::store::record(item_id);
                            let label = std::path::Path::new(&path)
                                .file_stem()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.clone());
                            ActionOutcome::executed(format!("Opened {label}"), true)
                        }
                        Err(err) => ActionOutcome::failed(format!("Couldn't open {path}: {err}")),
                    }
                }
            }
            (ACTION_APP_OPEN, AppTarget::Aumid(aumid)) => {
                if is_dry_run(mode) {
                    ActionOutcome::executed(format!("Would activate packaged app: {aumid}"), false)
                } else {
                    match sift_platform::shell::activate_aumid(&aumid) {
                        Ok(()) => {
                            crate::store::record(item_id);
                            ActionOutcome::executed("Opened app", true)
                        }
                        Err(err) => ActionOutcome::failed(format!("Couldn't open {aumid}: {err}")),
                    }
                }
            }
            (ACTION_APP_REVEAL, AppTarget::File(path)) => {
                if is_dry_run(mode) {
                    ActionOutcome::executed(format!("Would reveal in Explorer: {path}"), false)
                } else {
                    match sift_platform::shell::reveal_in_explorer(&path) {
                        Ok(()) => ActionOutcome::executed("Opened file location", true),
                        Err(err) => ActionOutcome::failed(format!("Couldn't reveal {path}: {err}")),
                    }
                }
            }
            (ACTION_APP_REVEAL, AppTarget::Aumid(aumid)) => {
                if is_dry_run(mode) {
                    ActionOutcome::executed(format!("Would open Apps folder at: {aumid}"), false)
                } else {
                    let shell_target = format!("shell:AppsFolder\\{aumid}");
                    match sift_platform::shell::shell_execute(
                        "explorer.exe",
                        Some(&shell_target),
                        None,
                    ) {
                        Ok(()) => ActionOutcome::executed("Opened Apps folder", true),
                        Err(err) => {
                            ActionOutcome::failed(format!("Couldn't open Apps folder: {err}"))
                        }
                    }
                }
            }
            (ACTION_APP_RUN_AS_ADMIN, AppTarget::File(path)) => {
                if is_dry_run(mode) {
                    ActionOutcome::executed(format!("Would run as administrator: {path}"), false)
                } else {
                    match sift_platform::shell::run_as_admin(&path) {
                        Ok(()) => {
                            crate::store::record(item_id);
                            ActionOutcome::executed("Opened as administrator", true)
                        }
                        Err(err) if err.to_ascii_lowercase().contains("cancel") => {
                            ActionOutcome::stub("Elevation was cancelled — nothing was launched.")
                        }
                        Err(err) => ActionOutcome::failed(format!(
                            "Couldn't run {path} as administrator: {err}"
                        )),
                    }
                }
            }
            (ACTION_APP_RUN_AS_ADMIN, AppTarget::Aumid(_)) => {
                ActionOutcome::failed("Packaged apps cannot be run as administrator")
            }
            _ => ActionOutcome::failed(format!("Unsupported app action '{action_id}'")),
        });
    }

    // System commands.
    if let Some(command_id) = action_id.strip_prefix(ACTION_COMMAND_PREFIX) {
        let Some(command) = commands::find_command(command_id) else {
            return Some(ActionOutcome::failed(format!(
                "Unknown system command '{command_id}'"
            )));
        };
        if command.destructive && !take_confirmation(action_id) {
            return Some(ActionOutcome::stub(format!(
                "Press Enter again to confirm: {} (within 15 seconds)",
                command.title
            )));
        }
        return Some(run_system_command(
            command.id,
            command.title,
            command.preview,
            mode,
            item_id,
        ));
    }

    // Unknown / shell-owned action.
    let _ = decode_item(item_id);
    None
}

/// Execute a providers action; unknown actions return `Failed` (use [`dispatch_opt`] to let the
/// shell handle its own ids).
pub fn dispatch_with(item_id: &str, action_id: &str, mode: DispatchMode) -> ActionOutcome {
    dispatch_with_opt(item_id, action_id, mode)
        .unwrap_or_else(|| ActionOutcome::failed(format!("Unknown action '{action_id}'")))
}

/// Production entry point: live execution unless `SIFT_ACTIONS_DRY_RUN` is set.
pub fn dispatch(item_id: &str, action_id: &str) -> ActionOutcome {
    dispatch_with(item_id, action_id, DispatchMode::from_env())
}

/// Convenience helper for callers that already know the action kind: format a copy action id.
pub fn copy_action_id(text: &str) -> String {
    format!("{ACTION_COPY_PREFIX}{}", encode_payload(text))
}

fn truncate_for_message(text: &str) -> String {
    let single: String = text.chars().take(60).collect();
    if text.chars().count() > 60 {
        format!("{single}…")
    } else {
        single
    }
}

/// True when the outcome represents a successful execution.
pub fn is_executed(outcome: &ActionOutcome) -> bool {
    outcome.status == ActionStatus::Executed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calculator;
    use crate::settings;
    use crate::util::encode_payload;

    #[test]
    fn copy_action_decodes_and_formats_in_dry_run() {
        let action = copy_action_id("22886.64");
        let outcome = dispatch_with("calc:xyz", &action, DispatchMode::DryRun);
        assert_eq!(outcome.status, ActionStatus::Executed);
        assert!(outcome.message.unwrap().contains("22886.64"));
        assert!(!outcome.dismiss_overlay);
        let bad = dispatch_with("x", "sp.copy:!!!", DispatchMode::DryRun);
        assert_eq!(bad.status, ActionStatus::Failed);
    }

    #[test]
    fn settings_targets_are_formatted_and_open_action_ids_match() {
        assert_eq!(
            describe_target("ms-settings:display"),
            "explorer.exe / shell open \"ms-settings:display\""
        );
        assert_eq!(
            describe_target("control:appwiz.cpl"),
            "control.exe appwiz.cpl"
        );
        assert_eq!(
            describe_target("control:main.cpl keyboard"),
            "control.exe main.cpl keyboard"
        );
        assert_eq!(describe_target("devmgmt.msc"), "mmc.exe devmgmt.msc");
        assert_eq!(describe_target("msinfo32.exe"), "msinfo32.exe");

        let action = format!("sp.open-target:{}", encode_payload("ms-settings:display"));
        let outcome = dispatch_with("setting:x", &action, DispatchMode::DryRun);
        assert_eq!(outcome.status, ActionStatus::Executed);
        assert!(outcome.message.unwrap().contains("ms-settings:display"));
    }

    #[test]
    fn app_actions_format_and_honour_dry_run() {
        let item = format!("app:file:{}", encode_payload(r"C:\Windows\notepad.exe"));
        let open = dispatch_with(&item, ACTION_APP_OPEN, DispatchMode::DryRun);
        assert_eq!(open.status, ActionStatus::Executed);
        assert!(open.message.unwrap().contains("notepad.exe"));
        let reveal = dispatch_with(&item, ACTION_APP_REVEAL, DispatchMode::DryRun);
        assert!(reveal.message.unwrap().contains("reveal"));
        let admin = dispatch_with(&item, ACTION_APP_RUN_AS_ADMIN, DispatchMode::DryRun);
        assert!(admin.message.unwrap().contains("administrator"));

        let uwp_item = format!(
            "app:aumid:{}",
            encode_payload("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
        );
        let open = dispatch_with(&uwp_item, ACTION_APP_OPEN, DispatchMode::DryRun);
        assert!(open
            .message
            .unwrap()
            .contains("Microsoft.WindowsCalculator"));
        let admin = dispatch_with(&uwp_item, ACTION_APP_RUN_AS_ADMIN, DispatchMode::DryRun);
        assert_eq!(admin.status, ActionStatus::Failed);
        let reveal = dispatch_with(&uwp_item, ACTION_APP_REVEAL, DispatchMode::DryRun);
        assert!(reveal.message.unwrap().contains("Apps folder"));
    }

    #[test]
    fn url_actions_allow_safe_schemes_and_block_dangerous_ones() {
        let url = "https://example.com/search?q=rust";
        let action = format!("sp.open-url:{}", encode_payload(url));
        let outcome = dispatch_with("web:search:x", &action, DispatchMode::DryRun);
        assert_eq!(outcome.status, ActionStatus::Executed);
        assert!(outcome.message.unwrap().contains(url));

        let item_url = format!("web:url:{}", encode_payload("https://rust-lang.org"));
        let outcome = dispatch_with(&item_url, ACTION_OPEN_URL, DispatchMode::DryRun);
        assert!(outcome.message.unwrap().contains("rust-lang.org"));

        for blocked in [
            "file:///C:/Windows",
            "javascript:alert(1)",
            "cmd:calc",
            "shell:startup",
        ] {
            let action = format!("sp.open-url:{}", encode_payload(blocked));
            let outcome = dispatch_with("web:url:x", &action, DispatchMode::DryRun);
            assert_eq!(
                outcome.status,
                ActionStatus::Failed,
                "expected {blocked} blocked"
            );
        }
        let ok = dispatch_with(
            "x",
            &format!("sp.open-url:{}", encode_payload("ms-settings:display")),
            DispatchMode::DryRun,
        );
        assert_eq!(ok.status, ActionStatus::Executed);
    }

    #[test]
    fn destructive_commands_require_second_confirmation() {
        reset_confirmations();
        let action = format!("{ACTION_COMMAND_PREFIX}shutdown");
        let first = dispatch_with("command:shutdown", &action, DispatchMode::DryRun);
        assert_eq!(first.status, ActionStatus::Stub);
        assert!(first
            .message
            .unwrap()
            .contains("Press Enter again to confirm"));
        assert!(!first.dismiss_overlay);
        let second = dispatch_with("command:shutdown", &action, DispatchMode::DryRun);
        assert_eq!(second.status, ActionStatus::Executed);
        assert!(second.message.unwrap().contains("shutdown.exe /s /t 0"));
        // Confirmation state is consumed: a third call asks again.
        let third = dispatch_with("command:shutdown", &action, DispatchMode::DryRun);
        assert_eq!(third.status, ActionStatus::Stub);

        for id in ["restart", "signout", "empty-recycle-bin"] {
            reset_confirmations();
            let action = format!("{ACTION_COMMAND_PREFIX}{id}");
            let first = dispatch_with(&format!("command:{id}"), &action, DispatchMode::DryRun);
            assert_eq!(first.status, ActionStatus::Stub, "{id} must confirm first");
            let second = dispatch_with(&format!("command:{id}"), &action, DispatchMode::DryRun);
            assert_eq!(
                second.status,
                ActionStatus::Executed,
                "{id} dry-run after confirm"
            );
            assert!(second.message.unwrap().starts_with("Would run:"));
        }
        reset_confirmations();
    }

    #[test]
    fn non_destructive_commands_run_dry_and_format_expected_commands() {
        for (id, expected) in [
            ("lock", "LockWorkStation"),
            ("sleep", "SetSuspendState"),
            ("task-manager", "taskmgr.exe"),
            ("run-dialog", "rundll32.exe"),
            ("terminal", "wt.exe"),
            ("powershell", "powershell.exe"),
            ("cmd", "cmd.exe"),
            ("control-panel", "control.exe"),
            ("windows-settings", "ms-settings:"),
            ("screenshot", "ms-screenclip:"),
            ("file-explorer", "explorer.exe"),
            ("calculator", "calc.exe"),
        ] {
            let action = format!("{ACTION_COMMAND_PREFIX}{id}");
            let outcome = dispatch_with(&format!("command:{id}"), &action, DispatchMode::DryRun);
            assert_eq!(outcome.status, ActionStatus::Executed, "{id}");
            let message = outcome.message.unwrap();
            assert!(message.starts_with("Would run: "), "{id}: {message}");
            assert!(message.contains(expected), "{id}: {message}");
            assert_eq!(
                commands::format_command(id),
                Some(commands::find_command(id).unwrap().preview)
            );
        }
        let unknown = dispatch_with("command:nope", "sp.command:nope", DispatchMode::DryRun);
        assert_eq!(unknown.status, ActionStatus::Failed);
    }

    #[test]
    fn calc_open_and_shell_owned_actions() {
        let outcome = dispatch_with("calc:1", ACTION_CALC_OPEN, DispatchMode::DryRun);
        assert_eq!(outcome.status, ActionStatus::Executed);
        assert!(outcome.message.unwrap().contains("Calculator"));
        assert!(dispatch_with_opt(
            "setting:sift",
            crate::placeholder::ACTION_OPEN_SETTINGS,
            DispatchMode::DryRun
        )
        .is_none());
        assert!(dispatch_with_opt("x", "totally-unknown", DispatchMode::DryRun).is_none());
        let failed = dispatch_with("x", "totally-unknown", DispatchMode::DryRun);
        assert_eq!(failed.status, ActionStatus::Failed);
    }

    #[test]
    fn emitted_action_ids_are_dispatchable_or_shell_owned() {
        // Cross-check representative provider items against the dispatcher.
        let _ = (calculator::PROVIDER_ID, settings::PROVIDER_ID);
        let calc_copy = copy_action_id("42");
        assert!(calc_copy.starts_with("sp.copy:"));
        let outcome = dispatch_with("calc:x", &calc_copy, DispatchMode::DryRun);
        assert!(is_executed(&outcome));
    }
}
