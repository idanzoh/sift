// Real actions registered by the backend providers (`crates/sift-providers/src/commands.rs`,
// `settings.rs` Sift entry) plus Sift's local composer. Item ids and action ids match the
// Rust side exactly so `perform_action` executes them without translation.

import type { ResultAction } from "./types";
import type { SpotItem } from "./mock/data";

export interface ActionDef {
  id: string;
  actionId: string;
  title: string;
  app: string;
  appName: string;
  desc: string;
  keywords: string[];
  defaultKey: string;
  suggested: boolean;
}

function command(id: string, title: string, app: string, desc: string, keywords: string[], extra: Partial<ActionDef> = {}): ActionDef {
  return {
    id: "command:" + id,
    actionId: "sp.command:" + id,
    title,
    app,
    appName: "System",
    desc,
    keywords,
    defaultKey: "",
    suggested: false,
    ...extra,
  };
}

export const REAL_ACTIONS: ActionDef[] = [
  {
    id: "setting:sift",
    actionId: "app.open-settings",
    title: "Open Sift Settings",
    app: "sift",
    appName: "Sift",
    desc: "Open the Sift Settings window.",
    keywords: ["sift", "settings", "preferences", "prefs", "glass", "shortcut"],
    defaultKey: "sp",
    suggested: true,
  },
  command("task-manager", "Task Manager", "task-manager", "Open Windows Task Manager.", ["task manager", "taskmgr", "processes", "cpu", "memory"], { defaultKey: "tm", suggested: true }),
  command("screenshot", "Take Screenshot", "snipping", "Start a screen capture with Snipping Tool.", ["screenshot", "screen shot", "snip", "snipping tool", "screen capture", "capture screen"], { defaultKey: "ss", suggested: true }),
  command("file-explorer", "File Explorer", "explorer", "Open File Explorer.", ["file explorer", "explorer", "files", "folders", "finder"], { defaultKey: "fe", suggested: true }),
  {
    id: "local:compose-email",
    actionId: "local.compose-email",
    title: "Compose Email",
    app: "mail",
    appName: "Mail",
    desc: "Draft a message in Sift's composer and copy it to the clipboard.",
    keywords: ["send", "email", "mail", "message", "compose", "write", "draft"],
    defaultKey: "se",
    suggested: false,
  },
  command("lock", "Lock PC", "lock", "Lock the workstation immediately.", ["lock", "lock pc", "lock screen", "lock workstation", "secure screen", "away"]),
  command("sleep", "Sleep", "sleep", "Put the computer to sleep.", ["sleep", "suspend", "standby", "power save"]),
  command("restart", "Restart", "restart", "Restart the computer (requires a second Enter to confirm).", ["restart", "reboot", "restart computer", "restart pc", "reset computer"]),
  command("shutdown", "Shut Down", "shutdown", "Shut down the computer (requires a second Enter to confirm).", ["shut down", "shutdown", "power off", "turn off", "turn off pc", "power down"]),
  command("signout", "Sign Out", "signout", "Sign out of the current user account (requires a second Enter to confirm).", ["sign out", "signout", "log off", "logoff", "logout", "log out"]),
  command("empty-recycle-bin", "Empty Recycle Bin", "recycle-bin", "Permanently delete everything in the Recycle Bin (requires a second Enter to confirm).", ["empty recycle bin", "empty trash", "clear trash", "recycle bin", "trash"]),
  command("run-dialog", "Run Dialog", "run", "Open the Windows Run dialog (Win+R).", ["run", "run dialog", "execute", "open program", "run command"]),
  command("terminal", "Terminal", "terminal", "Open Windows Terminal.", ["terminal", "windows terminal", "wt", "shell", "command line"]),
  command("powershell", "PowerShell", "terminal", "Open Windows PowerShell.", ["powershell", "pwsh", "shell", "command shell", "script"]),
  command("cmd", "Command Prompt", "terminal", "Open Command Prompt (cmd.exe).", ["command prompt", "cmd", "console", "command line", "terminal"]),
  command("control-panel", "Control Panel", "control-panel", "Open the classic Control Panel.", ["control panel", "controlpanel", "classic control panel", "system settings"]),
  command("windows-settings", "Windows Settings", "settings", "Open the Windows Settings app.", ["windows settings", "settings app", "system settings", "preferences"]),
  command("calculator", "Calculator", "calculator", "Open the Windows Calculator app.", ["calculator", "calc", "calc.exe"]),
];

export const REAL_ACTION_MAP: Record<string, ActionDef> = Object.fromEntries(REAL_ACTIONS.map((a) => [a.id, a]));

export const DEFAULT_QUICK_KEYS: Record<string, string> = Object.fromEntries(
  REAL_ACTIONS.filter((a) => a.defaultKey).map((a) => [a.id, a.defaultKey]),
);

export const SUGGESTED_ACTIONS: ActionDef[] = REAL_ACTIONS.filter((a) => a.suggested);

export function actionResultActions(a: ActionDef): ResultAction[] {
  return [
    {
      id: a.actionId,
      title: a.title,
      kind: { type: "custom", handler: a.actionId },
      shortcut: "Enter",
      isPrimary: true,
    },
  ];
}

export function actionToItem(a: ActionDef): SpotItem {
  return {
    id: a.id,
    kind: "action",
    group: "Actions",
    title: a.title,
    sub: a.appName,
    desc: a.desc,
    keywords: a.keywords,
    appId: a.app,
    actionId: a.actionId,
    appName: a.appName,
    real: true,
    provider: "actions",
    quickLookable: false,
    realActions: actionResultActions(a),
    preview: { type: "none" },
  };
}
