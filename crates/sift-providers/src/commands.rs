//! Built-in system actions: Lock, Sleep, Restart, Shut down, Sign out, Empty Recycle Bin,
//! Task Manager, Run dialog, Terminal/PowerShell/Command Prompt, Control Panel, Settings,
//! Screenshot, File Explorer.
//!
//! Destructive commands (restart, shut down, sign out, empty Recycle Bin) use a two-step
//! confirmation handled by `crate::actions::dispatch_with`: the first invocation asks for
//! confirmation, the second within the confirmation window executes. Everything is also
//! printable via [`format_command`] for dry-run checks.

use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::scoring;
use crate::store;

pub const PROVIDER_ID: &str = "commands";

pub struct SystemCommand {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub keywords: &'static [&'static str],
    pub aliases: &'static [&'static str],
    pub icon: &'static str,
    pub destructive: bool,
    pub preview: &'static str,
}

pub static COMMANDS: &[SystemCommand] = &[
    SystemCommand {
        id: "lock",
        title: "Lock PC",
        description: "Lock the workstation immediately.",
        keywords: &[
            "lock",
            "lock pc",
            "lock screen",
            "lock workstation",
            "secure screen",
            "away",
        ],
        aliases: &["lock", "lock computer", "lock screen"],
        icon: "lock",
        destructive: false,
        preview: "LockWorkStation()",
    },
    SystemCommand {
        id: "sleep",
        title: "Sleep",
        description: "Put the computer to sleep.",
        keywords: &["sleep", "suspend", "standby", "power save"],
        aliases: &["sleep", "suspend"],
        icon: "moon",
        destructive: false,
        preview: "SetSuspendState(false, false, false)",
    },
    SystemCommand {
        id: "restart",
        title: "Restart",
        description: "Restart the computer (requires a second Enter to confirm).",
        keywords: &[
            "restart",
            "reboot",
            "restart computer",
            "restart pc",
            "reset computer",
        ],
        aliases: &["restart", "reboot"],
        icon: "restart",
        destructive: true,
        preview: "shutdown.exe /r /t 0",
    },
    SystemCommand {
        id: "shutdown",
        title: "Shut Down",
        description: "Shut down the computer (requires a second Enter to confirm).",
        keywords: &[
            "shut down",
            "shutdown",
            "power off",
            "turn off",
            "turn off pc",
            "power down",
        ],
        aliases: &["shut down", "shutdown", "power off"],
        icon: "power",
        destructive: true,
        preview: "shutdown.exe /s /t 0",
    },
    SystemCommand {
        id: "signout",
        title: "Sign Out",
        description: "Sign out of the current user account (requires a second Enter to confirm).",
        keywords: &[
            "sign out", "signout", "log off", "logoff", "logout", "log out",
        ],
        aliases: &["sign out", "log off", "logout"],
        icon: "logout",
        destructive: true,
        preview: "shutdown.exe /l",
    },
    SystemCommand {
        id: "empty-recycle-bin",
        title: "Empty Recycle Bin",
        description:
            "Permanently delete everything in the Recycle Bin (requires a second Enter to confirm).",
        keywords: &[
            "empty recycle bin",
            "empty trash",
            "clear trash",
            "recycle bin",
            "trash",
        ],
        aliases: &["empty recycle bin", "empty trash", "erb"],
        icon: "trash",
        destructive: true,
        preview: "SHEmptyRecycleBinW(NULL, NULL, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI)",
    },
    SystemCommand {
        id: "task-manager",
        title: "Task Manager",
        description: "Open Windows Task Manager.",
        keywords: &[
            "task manager",
            "taskmgr",
            "processes",
            "kill process",
            "end task",
            "cpu",
            "memory",
        ],
        aliases: &["task manager", "taskmgr"],
        icon: "activity",
        destructive: false,
        preview: "taskmgr.exe",
    },
    SystemCommand {
        id: "run-dialog",
        title: "Run Dialog",
        description: "Open the Windows Run dialog (Win+R).",
        keywords: &[
            "run",
            "run dialog",
            "execute",
            "open program",
            "run command",
        ],
        aliases: &["run", "run dialog", "win+r"],
        icon: "play",
        destructive: false,
        preview: "rundll32.exe shell32.dll,#61",
    },
    SystemCommand {
        id: "terminal",
        title: "Terminal",
        description: "Open Windows Terminal.",
        keywords: &[
            "terminal",
            "windows terminal",
            "wt",
            "shell",
            "command line",
        ],
        aliases: &["terminal", "windows terminal", "wt"],
        icon: "terminal",
        destructive: false,
        preview: "wt.exe",
    },
    SystemCommand {
        id: "powershell",
        title: "PowerShell",
        description: "Open Windows PowerShell.",
        keywords: &["powershell", "pwsh", "shell", "command shell", "script"],
        aliases: &["powershell", "pwsh"],
        icon: "terminal",
        destructive: false,
        preview: "powershell.exe",
    },
    SystemCommand {
        id: "cmd",
        title: "Command Prompt",
        description: "Open Command Prompt (cmd.exe).",
        keywords: &[
            "command prompt",
            "cmd",
            "console",
            "command line",
            "terminal",
        ],
        aliases: &["command prompt", "cmd"],
        icon: "terminal",
        destructive: false,
        preview: "cmd.exe",
    },
    SystemCommand {
        id: "control-panel",
        title: "Control Panel",
        description: "Open the classic Control Panel.",
        keywords: &[
            "control panel",
            "controlpanel",
            "classic control panel",
            "system settings",
        ],
        aliases: &["control panel"],
        icon: "sliders",
        destructive: false,
        preview: "control.exe",
    },
    SystemCommand {
        id: "windows-settings",
        title: "Windows Settings",
        description: "Open the Windows Settings app.",
        keywords: &[
            "windows settings",
            "settings app",
            "system settings",
            "preferences",
        ],
        aliases: &["windows settings", "settings app"],
        icon: "gear",
        destructive: false,
        preview: "ms-settings:",
    },
    SystemCommand {
        id: "screenshot",
        title: "Take Screenshot",
        description: "Start a screen capture with Snipping Tool.",
        keywords: &[
            "screenshot",
            "screen shot",
            "snip",
            "snip and sketch",
            "snipping tool",
            "screen capture",
            "capture screen",
        ],
        aliases: &["screenshot", "snipping tool", "snip"],
        icon: "camera",
        destructive: false,
        preview: "ms-screenclip:",
    },
    SystemCommand {
        id: "file-explorer",
        title: "File Explorer",
        description: "Open File Explorer.",
        keywords: &["file explorer", "explorer", "files", "folders", "finder"],
        aliases: &["file explorer", "explorer", "finder"],
        icon: "folder",
        destructive: false,
        preview: "explorer.exe",
    },
    SystemCommand {
        id: "calculator",
        title: "Calculator",
        description: "Open the Windows Calculator app.",
        keywords: &["calculator", "calc", "calc.exe"],
        aliases: &["calculator", "calc"],
        icon: "calculator",
        destructive: false,
        preview: "calc.exe",
    },
];

pub fn find_command(id: &str) -> Option<&'static SystemCommand> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// Printable form of a command, used by dry-run dispatch, previews and tests.
pub fn format_command(id: &str) -> Option<&'static str> {
    find_command(id).map(|c| c.preview)
}

pub fn is_destructive(id: &str) -> bool {
    find_command(id).map(|c| c.destructive).unwrap_or(false)
}

pub struct CommandsProvider;

impl Default for CommandsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandsProvider {
    pub fn new() -> Self {
        Self
    }
}

fn item_for(command: &SystemCommand, score: f32) -> ResultItem {
    let action_id = format!("sp.command:{}", command.id);
    let id = format!("command:{}", command.id);
    let subtitle = if command.destructive {
        format!("{} · Press Enter twice to confirm", command.description)
    } else {
        command.description.to_string()
    };
    let mut item = ResultItem::new(
        id,
        command.title,
        ResultCategory::Command,
        IconRef::Symbol {
            name: command.icon.to_string(),
        },
        score,
        PROVIDER_ID,
    )
    .with_subtitle(subtitle)
    .with_metadata("kind", "command")
    .with_metadata("command", command.id)
    .with_metadata("scope", "system");
    if command.destructive {
        item.metadata.insert("destructive".into(), "true".into());
    }
    item.badge = Some(if command.destructive {
        "Confirm".into()
    } else {
        "System".into()
    });
    item.actions.push(ResultAction {
        id: action_id.clone(),
        title: command.title.to_string(),
        kind: ActionKind::Custom { handler: action_id },
        shortcut: Some("Enter".into()),
        is_primary: true,
    });
    let mut body = format!(
        "{}\n\nCommand: {}\n\nShortcut: Enter",
        command.description, command.preview
    );
    if command.destructive {
        body.push_str("\n\nThis action is destructive: the first Enter asks for confirmation, the second Enter (within 15 seconds) runs it.");
    }
    item.preview = PreviewData::Text {
        title: command.title.to_string(),
        body,
        language: None,
    };
    item
}

impl ResultProvider for CommandsProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "System Actions"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::Command]
    }

    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let text = query.text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        let fuzzy = ctx.config.search.fuzzy_matching;
        let mut items = Vec::new();
        for command in COMMANDS {
            let name_quality =
                scoring::best_name_score(text, command.title, command.aliases, fuzzy);
            let keyword_quality = scoring::keyword_match_score(text, command.keywords, fuzzy);
            let quality = name_quality.max(keyword_quality * 0.92);
            if quality <= 0.0 {
                continue;
            }
            let id = format!("command:{}", command.id);
            let score = (0.92 * quality + store::boost(&id)).min(0.96);
            items.push(item_for(command, score));
        }
        items.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.title.cmp(&b.title))
        });
        items.truncate(15);
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    fn search(text: &str) -> Vec<ResultItem> {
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
        CommandsProvider::new().query(&ctx, &query)
    }

    #[test]
    fn exact_command_names_match_and_aliases_resolve() {
        assert_eq!(search("lock")[0].title, "Lock PC");
        assert_eq!(search("reboot")[0].title, "Restart");
        assert_eq!(search("log off")[0].title, "Sign Out");
        assert_eq!(search("task manager")[0].title, "Task Manager");
        assert_eq!(search("empty trash")[0].title, "Empty Recycle Bin");
        assert_eq!(search("powershell")[0].title, "PowerShell");
    }

    #[test]
    fn commands_have_actions_previews_and_dry_run_formatting() {
        for command in COMMANDS {
            let id = format!("command:{}", command.id);
            let action_id = format!("sp.command:{}", command.id);
            let score = 0.9;
            let item = item_for(command, score);
            assert_eq!(item.id, id);
            assert_eq!(item.actions[0].id, action_id);
            assert!(matches!(item.preview, PreviewData::Text { .. }));
            assert!(format_command(command.id).is_some());
        }
        assert!(is_destructive("shutdown"));
        assert!(!is_destructive("lock"));
        assert!(format_command("restart").unwrap().contains("/r"));
        assert!(format_command("shutdown").unwrap().contains("/s"));
        assert!(format_command("does-not-exist").is_none());
    }

    #[test]
    fn destructive_commands_are_labelled() {
        let items = search("shut down");
        assert_eq!(items[0].title, "Shut Down");
        assert_eq!(
            items[0].metadata.get("destructive").map(String::as_str),
            Some("true")
        );
        assert!(matches!(items[0].preview, PreviewData::Text { .. }));
    }

    #[test]
    fn screenshot_and_control_panel_match() {
        assert_eq!(search("screenshot")[0].title, "Take Screenshot");
        assert_eq!(search("control panel")[0].title, "Control Panel");
    }
}
