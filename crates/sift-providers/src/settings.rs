//! System settings, Control Panel applets and special folders (`ms-settings:` catalog).

use sift_core::model::{
    ActionKind, IconRef, IconState, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::scoring;
use crate::store;
use crate::util::{encode_payload, normalize};

pub const PROVIDER_ID: &str = "settings";

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    Settings,
    ControlPanel,
    Folder,
    Sift,
}

struct SettingEntry {
    name: &'static str,
    target: &'static str,
    breadcrumb: &'static str,
    keywords: &'static [&'static str],
    aliases: &'static [&'static str],
    kind: EntryKind,
}

const fn s(
    name: &'static str,
    uri: &'static str,
    breadcrumb: &'static str,
    keywords: &'static [&'static str],
    aliases: &'static [&'static str],
) -> SettingEntry {
    SettingEntry {
        name,
        target: uri,
        breadcrumb,
        keywords,
        aliases,
        kind: EntryKind::Settings,
    }
}

const fn c(
    name: &'static str,
    target: &'static str,
    breadcrumb: &'static str,
    keywords: &'static [&'static str],
    aliases: &'static [&'static str],
) -> SettingEntry {
    SettingEntry {
        name,
        target,
        breadcrumb,
        keywords,
        aliases,
        kind: EntryKind::ControlPanel,
    }
}

const fn f(
    name: &'static str,
    target: &'static str,
    keywords: &'static [&'static str],
    aliases: &'static [&'static str],
) -> SettingEntry {
    SettingEntry {
        name,
        target,
        breadcrumb: "Special folders",
        keywords,
        aliases,
        kind: EntryKind::Folder,
    }
}

static CATALOG: &[SettingEntry] = &[
    // ── System ────────────────────────────────────────────────────────────────────────────
    s(
        "Display",
        "ms-settings:display",
        "Settings ▸ System ▸ Display",
        &[
            "display",
            "screen",
            "resolution",
            "scale",
            "scaling",
            "brightness",
            "hdr",
            "orientation",
            "multiple displays",
            "monitor",
            "night light",
            "night shift",
            "blue light",
        ],
        &["displays", "screen settings"],
    ),
    s(
        "Night Light",
        "ms-settings:display",
        "Settings ▸ System ▸ Display ▸ Night light",
        &[
            "night light",
            "night shift",
            "blue light",
            "warm colors",
            "eye comfort",
        ],
        &["nightlight", "night shift"],
    ),
    s(
        "Graphics",
        "ms-settings:display-advancedgraphics",
        "Settings ▸ System ▸ Display ▸ Graphics",
        &[
            "graphics",
            "gpu",
            "graphics settings",
            "refresh rate",
            "variable refresh",
        ],
        &["gpu settings"],
    ),
    s(
        "Sound",
        "ms-settings:sound",
        "Settings ▸ System ▸ Sound",
        &[
            "sound",
            "audio",
            "volume",
            "speakers",
            "output",
            "input",
            "microphone",
            "headphones",
            "headset",
            "mute",
        ],
        &["speaker", "audio settings"],
    ),
    s(
        "Volume Mixer",
        "ms-settings:appsvolume",
        "Settings ▸ System ▸ Sound ▸ Volume mixer",
        &[
            "volume mixer",
            "app volume",
            "per-app volume",
            "audio mixer",
        ],
        &["mixer"],
    ),
    s(
        "Notifications",
        "ms-settings:notifications",
        "Settings ▸ System ▸ Notifications",
        &[
            "notifications",
            "alerts",
            "banners",
            "notification center",
            "do not disturb",
            "focus",
            "focus assist",
            "quiet hours",
        ],
        &["dnd", "notifications & actions"],
    ),
    s(
        "Focus",
        "ms-settings:quiethours",
        "Settings ▸ System ▸ Focus",
        &[
            "focus",
            "focus assist",
            "do not disturb",
            "dnd",
            "quiet hours",
            "priority only",
            "alarms only",
        ],
        &["do not disturb"],
    ),
    s(
        "Power & Battery",
        "ms-settings:powersleep",
        "Settings ▸ System ▸ Power & battery",
        &[
            "power",
            "battery",
            "sleep",
            "hibernate",
            "power mode",
            "energy saver",
            "screen timeout",
            "lid",
            "power plan",
        ],
        &["power options", "battery saver"],
    ),
    s(
        "Storage",
        "ms-settings:storagesense",
        "Settings ▸ System ▸ Storage",
        &[
            "storage",
            "disk space",
            "storage sense",
            "cleanup",
            "temporary files",
            "drives",
            "disk usage",
            "free space",
        ],
        &["disk", "storage sense"],
    ),
    s(
        "About",
        "ms-settings:about",
        "Settings ▸ System ▸ About",
        &[
            "about",
            "system info",
            "system information",
            "version",
            "device specifications",
            "rename pc",
            "product key",
            "windows edition",
            "winver",
        ],
        &["about this pc", "system"],
    ),
    s(
        "Multitasking",
        "ms-settings:multitasking",
        "Settings ▸ System ▸ Multitasking",
        &[
            "multitasking",
            "snap windows",
            "snap layouts",
            "virtual desktops",
            "mission control",
            "task view",
            "alt tab",
        ],
        &["mission control", "snap"],
    ),
    s(
        "Clipboard",
        "ms-settings:clipboard",
        "Settings ▸ System ▸ Clipboard",
        &[
            "clipboard",
            "clipboard history",
            "copy paste",
            "paste",
            "sync clipboard",
        ],
        &["clipboard settings"],
    ),
    s(
        "Windows Update",
        "ms-settings:windowsupdate",
        "Settings ▸ Windows Update",
        &[
            "windows update",
            "update",
            "updates",
            "patch",
            "security update",
            "upgrade",
            "check for updates",
        ],
        &["update", "software update"],
    ),
    s(
        "Update History",
        "ms-settings:windowsupdate-history",
        "Settings ▸ Windows Update ▸ Update history",
        &["update history", "installed updates", "update log"],
        &["windows update history"],
    ),
    s(
        "Recovery",
        "ms-settings:recovery",
        "Settings ▸ System ▸ Recovery",
        &[
            "recovery",
            "reset this pc",
            "factory reset",
            "advanced startup",
            "restore",
            "refresh pc",
        ],
        &["reset pc"],
    ),
    s(
        "Activation",
        "ms-settings:activation",
        "Settings ▸ System ▸ Activation",
        &[
            "activation",
            "product key",
            "license",
            "activate windows",
            "windows license",
        ],
        &["activate"],
    ),
    s(
        "Optional Features",
        "ms-settings:optionalfeatures",
        "Settings ▸ System ▸ Optional features",
        &[
            "optional features",
            "windows features",
            "add features",
            "turn windows features on or off",
            "optionalfeatures",
        ],
        &["windows features"],
    ),
    s(
        "Remote Desktop",
        "ms-settings:remotedesktop",
        "Settings ▸ System ▸ Remote Desktop",
        &["remote desktop", "rdp", "remote access", "terminal server"],
        &["rdp"],
    ),
    s(
        "Nearby Sharing",
        "ms-settings:nearbysharing",
        "Settings ▸ System ▸ Nearby sharing",
        &["nearby sharing", "share files", "airdrop", "file sharing"],
        &["airdrop", "sharing"],
    ),
    s(
        "Mobile Devices",
        "ms-settings:mobile-devices",
        "Settings ▸ Bluetooth & devices ▸ Mobile devices",
        &[
            "phone",
            "phones",
            "mobile devices",
            "phone link",
            "your phone",
            "android",
            "iphone",
        ],
        &["phone link", "phone"],
    ),
    s(
        "Developer Settings",
        "ms-settings:developers",
        "Settings ▸ System ▸ For developers",
        &[
            "developer",
            "developer mode",
            "developers",
            "sideload apps",
            "dev mode",
        ],
        &["developer mode"],
    ),
    s(
        "Shared Experiences",
        "ms-settings:crossdevice",
        "Settings ▸ System ▸ Experience sharing",
        &[
            "shared experiences",
            "cross device",
            "experience sharing",
            "continue on pc",
        ],
        &["cross device"],
    ),
    s(
        "Windows Insider Program",
        "ms-settings:windowsinsider",
        "Settings ▸ Windows Update ▸ Windows Insider Program",
        &[
            "insider",
            "windows insider",
            "preview build",
            "beta channel",
            "dev channel",
        ],
        &["insider"],
    ),
    // ── Network & internet ────────────────────────────────────────────────────────────────
    s(
        "Network & Internet",
        "ms-settings:network-status",
        "Settings ▸ Network & internet",
        &[
            "network",
            "internet",
            "network status",
            "connection",
            "connectivity",
            "ethernet",
            "wifi",
            "wi-fi",
        ],
        &[
            "network and internet",
            "network & internet",
            "network settings",
        ],
    ),
    s(
        "Wi-Fi",
        "ms-settings:network-wifi",
        "Settings ▸ Network & internet ▸ Wi-Fi",
        &[
            "wifi",
            "wi-fi",
            "wireless",
            "wlan",
            "wireless network",
            "wifi settings",
            "connect to network",
        ],
        &["wi-fi", "wifi settings", "wireless"],
    ),
    s(
        "Ethernet",
        "ms-settings:network-ethernet",
        "Settings ▸ Network & internet ▸ Ethernet",
        &["ethernet", "lan", "wired", "wired network", "network cable"],
        &["lan"],
    ),
    s(
        "VPN",
        "ms-settings:network-vpn",
        "Settings ▸ Network & internet ▸ VPN",
        &["vpn", "virtual private network", "vpn connection", "tunnel"],
        &["vpn settings"],
    ),
    s(
        "Proxy",
        "ms-settings:network-proxy",
        "Settings ▸ Network & internet ▸ Proxy",
        &[
            "proxy",
            "proxy server",
            "http proxy",
            "socks",
            "automatic proxy",
        ],
        &["proxy settings"],
    ),
    s(
        "Airplane Mode",
        "ms-settings:network-airplanemode",
        "Settings ▸ Network & internet ▸ Airplane mode",
        &[
            "airplane mode",
            "flight mode",
            "aeroplane mode",
            "radio off",
        ],
        &["flight mode"],
    ),
    s(
        "Mobile Hotspot",
        "ms-settings:network-mobilehotspot",
        "Settings ▸ Network & internet ▸ Mobile hotspot",
        &[
            "mobile hotspot",
            "hotspot",
            "tethering",
            "share internet",
            "wifi hotspot",
        ],
        &["hotspot", "tethering"],
    ),
    s(
        "Data Usage",
        "ms-settings:datausage",
        "Settings ▸ Network & internet ▸ Data usage",
        &[
            "data usage",
            "bandwidth",
            "metered connection",
            "data limit",
        ],
        &["data limit"],
    ),
    s(
        "Advanced Network Settings",
        "ms-settings:network-advancedsettings",
        "Settings ▸ Network & internet ▸ Advanced network settings",
        &[
            "network adapters",
            "network reset",
            "advanced network",
            "network troubleshooting",
            "adapter settings",
        ],
        &["network adapters", "network reset"],
    ),
    // ── Bluetooth & devices ───────────────────────────────────────────────────────────────
    s(
        "Bluetooth & Devices",
        "ms-settings:bluetooth",
        "Settings ▸ Bluetooth & devices",
        &[
            "bluetooth",
            "devices",
            "pair device",
            "bluetooth devices",
            "wireless devices",
        ],
        &["bluetooth", "devices"],
    ),
    s(
        "Printers & Scanners",
        "ms-settings:printers",
        "Settings ▸ Bluetooth & devices ▸ Printers & scanners",
        &[
            "printer", "printers", "scanner", "scanners", "print", "printing", "scan",
        ],
        &["printer", "scanner"],
    ),
    s(
        "Mouse",
        "ms-settings:mousetouchpad",
        "Settings ▸ Bluetooth & devices ▸ Mouse",
        &[
            "mouse",
            "pointer",
            "cursor",
            "pointer speed",
            "scroll",
            "primary button",
            "mouse settings",
        ],
        &["mouse settings"],
    ),
    s(
        "Touchpad",
        "ms-settings:devices-touchpad",
        "Settings ▸ Bluetooth & devices ▸ Touchpad",
        &["touchpad", "trackpad", "tap to click", "two finger scroll"],
        &["trackpad"],
    ),
    s(
        "Typing",
        "ms-settings:typing",
        "Settings ▸ Time & language ▸ Typing",
        &[
            "typing",
            "autocorrect",
            "autocomplete",
            "touch keyboard",
            "text suggestions",
            "spellcheck",
        ],
        &["keyboard settings", "typing settings"],
    ),
    s(
        "Pen & Windows Ink",
        "ms-settings:pen",
        "Settings ▸ Bluetooth & devices ▸ Pen & Windows Ink",
        &[
            "pen",
            "stylus",
            "windows ink",
            "handwriting",
            "pen settings",
        ],
        &["stylus", "windows ink"],
    ),
    s(
        "USB",
        "ms-settings:usb",
        "Settings ▸ Bluetooth & devices ▸ USB",
        &["usb", "usb settings", "notification usb", "usb devices"],
        &["usb settings"],
    ),
    s(
        "Cameras",
        "ms-settings:camera",
        "Settings ▸ Bluetooth & devices ▸ Cameras",
        &["camera", "cameras", "webcam", "video camera"],
        &["webcam"],
    ),
    s(
        "AutoPlay",
        "ms-settings:autoplay",
        "Settings ▸ Bluetooth & devices ▸ AutoPlay",
        &["autoplay", "removable drives", "memory card", "open with"],
        &["auto play"],
    ),
    s(
        "Dynamic Lighting",
        "ms-settings:personalization-lighting",
        "Settings ▸ Personalization ▸ Dynamic Lighting",
        &[
            "dynamic lighting",
            "rgb",
            "lighting",
            "razer",
            "keyboard lighting",
        ],
        &["rgb"],
    ),
    // ── Personalization ───────────────────────────────────────────────────────────────────
    s(
        "Background",
        "ms-settings:personalization-background",
        "Settings ▸ Personalization ▸ Background",
        &[
            "background",
            "wallpaper",
            "desktop background",
            "desktop picture",
            "bing wallpaper",
        ],
        &["wallpaper", "desktop background"],
    ),
    s(
        "Colors",
        "ms-settings:personalization-colors",
        "Settings ▸ Personalization ▸ Colors",
        &[
            "colors",
            "colour",
            "accent color",
            "dark mode",
            "light mode",
            "dark theme",
            "light theme",
            "transparency effects",
        ],
        &["dark mode", "accent color", "theme color"],
    ),
    s(
        "Themes",
        "ms-settings:themes",
        "Settings ▸ Personalization ▸ Themes",
        &[
            "themes",
            "theme",
            "dark theme",
            "light theme",
            "wallpaper theme",
            "desktop theme",
        ],
        &["theme"],
    ),
    s(
        "Lock Screen",
        "ms-settings:lockscreen",
        "Settings ▸ Personalization ▸ Lock screen",
        &[
            "lock screen",
            "lockscreen",
            "screen saver",
            "screensaver",
            "login screen",
            "lock screen pictures",
        ],
        &["lockscreen", "screen saver"],
    ),
    s(
        "Taskbar",
        "ms-settings:taskbar",
        "Settings ▸ Personalization ▸ Taskbar",
        &[
            "taskbar",
            "dock",
            "system tray",
            "taskbar behaviors",
            "auto hide taskbar",
            "start aligned",
        ],
        &["dock", "taskbar settings"],
    ),
    s(
        "Start",
        "ms-settings:personalization-start",
        "Settings ▸ Personalization ▸ Start",
        &[
            "start",
            "start menu",
            "start menu layout",
            "launchpad",
            "pinned apps",
            "recommendations",
        ],
        &["start menu", "launchpad"],
    ),
    s(
        "Fonts",
        "ms-settings:fonts",
        "Settings ▸ Personalization ▸ Fonts",
        &[
            "fonts",
            "font",
            "font settings",
            "install font",
            "text size",
        ],
        &["font settings"],
    ),
    // ── Apps ──────────────────────────────────────────────────────────────────────────────
    s(
        "Installed Apps",
        "ms-settings:appsfeatures",
        "Settings ▸ Apps ▸ Installed apps",
        &[
            "apps",
            "installed apps",
            "apps & features",
            "programs",
            "uninstall",
            "uninstall app",
            "remove program",
            "app size",
        ],
        &[
            "apps & features",
            "programs and features",
            "installed programs",
        ],
    ),
    s(
        "Default Apps",
        "ms-settings:defaultapps",
        "Settings ▸ Apps ▸ Default apps",
        &[
            "default apps",
            "default browser",
            "default programs",
            "default mail",
            "file associations",
            "open with",
            "default app",
        ],
        &["default apps", "default programs", "default browser"],
    ),
    s(
        "Startup Apps",
        "ms-settings:startupapps",
        "Settings ▸ Apps ▸ Startup",
        &[
            "startup",
            "startup apps",
            "startup programs",
            "boot",
            "autorun",
            "logon",
            "launch at startup",
        ],
        &["startup"],
    ),
    s(
        "Offline Maps",
        "ms-settings:maps",
        "Settings ▸ Apps ▸ Offline maps",
        &["offline maps", "maps", "map downloads", "navigation"],
        &["maps"],
    ),
    s(
        "Video Playback",
        "ms-settings:videoplayback",
        "Settings ▸ Apps ▸ Video playback",
        &[
            "video playback",
            "hdr video",
            "streaming video",
            "battery video",
        ],
        &["video settings"],
    ),
    s(
        "Apps for Websites",
        "ms-settings:appsforwebsites",
        "Settings ▸ Apps ▸ Apps for websites",
        &["apps for websites", "website apps", "open links in app"],
        &["apps for websites"],
    ),
    // ── Accounts ──────────────────────────────────────────────────────────────────────────
    s(
        "Your Info",
        "ms-settings:yourinfo",
        "Settings ▸ Accounts ▸ Your info",
        &[
            "your info",
            "account",
            "user account",
            "profile",
            "profile picture",
            "microsoft account",
            "user",
        ],
        &["user info", "my account"],
    ),
    s(
        "Email & Accounts",
        "ms-settings:emailandaccounts",
        "Settings ▸ Accounts ▸ Email & accounts",
        &[
            "email accounts",
            "email & accounts",
            "work account",
            "school account",
            "add account",
            "mail account",
        ],
        &["email accounts", "accounts"],
    ),
    s(
        "Sign-in Options",
        "ms-settings:signinoptions",
        "Settings ▸ Accounts ▸ Sign-in options",
        &[
            "sign in options",
            "sign-in options",
            "password",
            "pin",
            "windows hello",
            "fingerprint",
            "face recognition",
            "security key",
            "login options",
        ],
        &["login options", "windows hello", "pin"],
    ),
    s(
        "Family & Other Users",
        "ms-settings:otherusers",
        "Settings ▸ Accounts ▸ Family & other users",
        &[
            "family",
            "other users",
            "add user",
            "family safety",
            "parental controls",
            "users",
        ],
        &["users", "family"],
    ),
    s(
        "Access Work or School",
        "ms-settings:workplace",
        "Settings ▸ Accounts ▸ Access work or school",
        &[
            "work or school",
            "workplace",
            "work account",
            "join domain",
            "mdm",
        ],
        &["workplace"],
    ),
    s(
        "Windows Backup",
        "ms-settings:backup",
        "Settings ▸ Accounts ▸ Windows backup",
        &[
            "backup",
            "windows backup",
            "sync settings",
            "restore settings",
            "remember my apps",
        ],
        &["backup"],
    ),
    // ── Time & language ───────────────────────────────────────────────────────────────────
    s(
        "Date & Time",
        "ms-settings:dateandtime",
        "Settings ▸ Time & language ▸ Date & time",
        &[
            "date",
            "time",
            "date and time",
            "time zone",
            "clock",
            "set time",
            "automatic time",
            "24 hour",
        ],
        &["date and time", "clock", "time zone"],
    ),
    s(
        "Language & Region",
        "ms-settings:regionlanguage",
        "Settings ▸ Time & language ▸ Language & region",
        &[
            "language",
            "region",
            "locale",
            "country",
            "language pack",
            "display language",
            "keyboard language",
            "region format",
        ],
        &["language", "region", "locale"],
    ),
    s(
        "Speech",
        "ms-settings:speech",
        "Settings ▸ Time & language ▸ Speech",
        &[
            "speech",
            "voice",
            "text to speech",
            "speech recognition",
            "microphone language",
            "tts",
        ],
        &["voice"],
    ),
    // ── Gaming ────────────────────────────────────────────────────────────────────────────
    s(
        "Xbox Game Bar",
        "ms-settings:gaming-gamebar",
        "Settings ▸ Gaming ▸ Xbox Game Bar",
        &["xbox game bar", "game bar", "game overlay", "captures"],
        &["game bar"],
    ),
    s(
        "Game Mode",
        "ms-settings:gaming-gamemode",
        "Settings ▸ Gaming ▸ Game Mode",
        &["game mode", "gaming", "gaming performance"],
        &["game mode"],
    ),
    s(
        "Captures",
        "ms-settings:gaming-gamedvr",
        "Settings ▸ Gaming ▸ Captures",
        &[
            "captures",
            "game captures",
            "game dvr",
            "screen recording",
            "background recording",
        ],
        &["game dvr"],
    ),
    // ── Accessibility ─────────────────────────────────────────────────────────────────────
    s(
        "Accessibility",
        "ms-settings:easeofaccess",
        "Settings ▸ Accessibility",
        &[
            "accessibility",
            "ease of access",
            "ease of access center",
            "disability",
            "access",
        ],
        &["ease of access", "accessibility settings"],
    ),
    s(
        "Narrator",
        "ms-settings:easeofaccess-narrator",
        "Settings ▸ Accessibility ▸ Narrator",
        &["narrator", "screen reader", "voiceover", "read aloud"],
        &["screen reader"],
    ),
    s(
        "Magnifier",
        "ms-settings:easeofaccess-magnifier",
        "Settings ▸ Accessibility ▸ Magnifier",
        &["magnifier", "zoom", "magnify", "screen magnifier"],
        &["zoom"],
    ),
    s(
        "Color Filters",
        "ms-settings:easeofaccess-colorfilter",
        "Settings ▸ Accessibility ▸ Color filters",
        &[
            "color filters",
            "colour filters",
            "colorblind",
            "grayscale",
            "invert colors",
        ],
        &["colorblind"],
    ),
    s(
        "High Contrast",
        "ms-settings:easeofaccess-highcontrast",
        "Settings ▸ Accessibility ▸ Contrast themes",
        &[
            "high contrast",
            "contrast themes",
            "contrast",
            "increase contrast",
        ],
        &["contrast themes"],
    ),
    s(
        "Closed Captions",
        "ms-settings:easeofaccess-closedcaption",
        "Settings ▸ Accessibility ▸ Captions",
        &["closed captions", "captions", "subtitles", "live captions"],
        &["captions", "subtitles"],
    ),
    s(
        "Keyboard Accessibility",
        "ms-settings:easeofaccess-keyboard",
        "Settings ▸ Accessibility ▸ Keyboard",
        &[
            "sticky keys",
            "filter keys",
            "toggle keys",
            "on-screen keyboard",
            "accessibility keyboard",
            "screen keyboard",
        ],
        &["sticky keys", "on screen keyboard"],
    ),
    s(
        "Mouse Accessibility",
        "ms-settings:easeofaccess-mouse",
        "Settings ▸ Accessibility ▸ Mouse",
        &["mouse keys", "accessibility mouse", "pointer size"],
        &["mouse keys"],
    ),
    s(
        "Text Size",
        "ms-settings:easeofaccess-display",
        "Settings ▸ Accessibility ▸ Text size",
        &[
            "text size",
            "make text bigger",
            "font size",
            "display accessibility",
        ],
        &["text size"],
    ),
    s(
        "Visual Effects",
        "ms-settings:easeofaccess-visualeffects",
        "Settings ▸ Accessibility ▸ Visual effects",
        &[
            "animation effects",
            "transparency effects",
            "visual effects",
            "reduce motion",
            "scrollbars",
        ],
        &["animation effects", "reduce motion"],
    ),
    s(
        "Cursor & Pointer",
        "ms-settings:easeofaccess-cursorandpointer",
        "Settings ▸ Accessibility ▸ Mouse pointer and touch",
        &[
            "cursor",
            "pointer",
            "cursor size",
            "mouse pointer",
            "pointer color",
            "text cursor",
            "touch indicator",
        ],
        &["pointer size", "cursor size"],
    ),
    // ── Privacy & security ────────────────────────────────────────────────────────────────
    s(
        "Privacy & Security",
        "ms-settings:privacy",
        "Settings ▸ Privacy & security",
        &["privacy", "privacy settings", "security", "permissions"],
        &["privacy", "security"],
    ),
    s(
        "Windows Security",
        "ms-settings:windowsdefender",
        "Settings ▸ Privacy & security ▸ Windows Security",
        &[
            "windows security",
            "security center",
            "antivirus",
            "defender",
            "virus protection",
            "threat protection",
            "firewall",
        ],
        &["windows defender", "antivirus", "defender"],
    ),
    s(
        "Firewall & Network Protection",
        "ms-settings:windowsdefender-firewall",
        "Settings ▸ Privacy & security ▸ Windows Security ▸ Firewall",
        &[
            "firewall",
            "network protection",
            "inbound rules",
            "port blocked",
        ],
        &["firewall"],
    ),
    s(
        "Device Security",
        "ms-settings:windowsdefender-devicesecurity",
        "Settings ▸ Privacy & security ▸ Windows Security ▸ Device security",
        &[
            "core isolation",
            "memory integrity",
            "device security",
            "secure boot",
            "tpm",
        ],
        &["core isolation", "memory integrity"],
    ),
    s(
        "App & Browser Control",
        "ms-settings:windowsdefender-appbrowser",
        "Settings ▸ Privacy & security ▸ Windows Security ▸ App & browser control",
        &[
            "smart screen",
            "smartscreen",
            "reputation-based protection",
            "exploit protection",
        ],
        &["smartscreen"],
    ),
    s(
        "Find My Device",
        "ms-settings:findmydevice",
        "Settings ▸ Privacy & security ▸ Find my device",
        &["find my device", "locate device", "lost device"],
        &["find my device"],
    ),
    s(
        "Device Encryption",
        "ms-settings:deviceencryption",
        "Settings ▸ Privacy & security ▸ Device encryption",
        &[
            "device encryption",
            "bitlocker",
            "encryption",
            "encrypt drive",
        ],
        &["bitlocker", "encryption"],
    ),
    s(
        "General Privacy",
        "ms-settings:privacy-general",
        "Settings ▸ Privacy & security ▸ General",
        &[
            "privacy general",
            "advertising id",
            "tracking",
            "show suggestions",
            "privacy options",
        ],
        &["advertising id"],
    ),
    s(
        "Diagnostics & Feedback",
        "ms-settings:privacy-feedback",
        "Settings ▸ Privacy & security ▸ Diagnostics & feedback",
        &[
            "diagnostics",
            "feedback",
            "telemetry",
            "optional diagnostic data",
            "error reports",
        ],
        &["telemetry", "diagnostics"],
    ),
    s(
        "Activity History",
        "ms-settings:privacy-activityhistory",
        "Settings ▸ Privacy & security ▸ Activity history",
        &["activity history", "timeline", "my activity"],
        &["timeline"],
    ),
    s(
        "Search Permissions",
        "ms-settings:search-permissions",
        "Settings ▸ Privacy & security ▸ Search permissions",
        &[
            "search permissions",
            "safe search",
            "search history",
            "cloud content search",
            "indexing options",
            "search windows",
        ],
        &["search settings", "indexing options"],
    ),
    s(
        "Location",
        "ms-settings:privacy-location",
        "Settings ▸ Privacy & security ▸ Location",
        &["location", "gps", "location services", "location access"],
        &["gps", "location services"],
    ),
    s(
        "Camera Privacy",
        "ms-settings:privacy-webcam",
        "Settings ▸ Privacy & security ▸ Camera",
        &["camera privacy", "camera permission", "webcam permission"],
        &["camera permission"],
    ),
    s(
        "Microphone Privacy",
        "ms-settings:privacy-microphone",
        "Settings ▸ Privacy & security ▸ Microphone",
        &[
            "microphone privacy",
            "mic permission",
            "microphone permission",
        ],
        &["mic permission"],
    ),
    s(
        "Speech Privacy",
        "ms-settings:privacy-speech",
        "Settings ▸ Privacy & security ▸ Speech",
        &["speech privacy", "online speech recognition", "voice data"],
        &["speech recognition privacy"],
    ),
    s(
        "Inking & Typing Personalization",
        "ms-settings:privacy-inkstyping",
        "Settings ▸ Privacy & security ▸ Inking & typing personalization",
        &[
            "inking",
            "typing personalization",
            "personal dictionary",
            "learned words",
        ],
        &["typing personalization"],
    ),
    s(
        "Account Info Privacy",
        "ms-settings:privacy-accountinfo",
        "Settings ▸ Privacy & security ▸ Account info",
        &["account info privacy", "account information access"],
        &["account privacy"],
    ),
    s(
        "Contacts Privacy",
        "ms-settings:privacy-contacts",
        "Settings ▸ Privacy & security ▸ Contacts",
        &["contacts privacy", "contacts access"],
        &["contacts permission"],
    ),
    s(
        "Calendar Privacy",
        "ms-settings:privacy-calendar",
        "Settings ▸ Privacy & security ▸ Calendar",
        &["calendar privacy", "calendar access"],
        &["calendar permission"],
    ),
    s(
        "Email Privacy",
        "ms-settings:privacy-email",
        "Settings ▸ Privacy & security ▸ Email",
        &["email privacy", "email access"],
        &["email permission"],
    ),
    s(
        "Messaging Privacy",
        "ms-settings:privacy-messaging",
        "Settings ▸ Privacy & security ▸ Messaging",
        &["messaging privacy", "sms access"],
        &["messaging permission"],
    ),
    s(
        "Phone Calls Privacy",
        "ms-settings:privacy-phonecalls",
        "Settings ▸ Privacy & security ▸ Phone calls",
        &["phone calls privacy", "call access"],
        &["phone permission"],
    ),
    s(
        "File System Privacy",
        "ms-settings:privacy-broadfilesystemaccess",
        "Settings ▸ Privacy & security ▸ File system",
        &[
            "file system access",
            "filesystem privacy",
            "broad file system",
        ],
        &["file system permission"],
    ),
    s(
        "Documents Privacy",
        "ms-settings:privacy-documents",
        "Settings ▸ Privacy & security ▸ Documents library",
        &["documents privacy", "documents access"],
        &["documents permission"],
    ),
    s(
        "Downloads Folder Privacy",
        "ms-settings:privacy-downloadsfolder",
        "Settings ▸ Privacy & security ▸ Downloads folder",
        &["downloads privacy", "downloads folder access"],
        &["downloads permission"],
    ),
    s(
        "Pictures Privacy",
        "ms-settings:privacy-pictureslibrary",
        "Settings ▸ Privacy & security ▸ Pictures library",
        &["pictures privacy", "photos access"],
        &["pictures permission"],
    ),
    s(
        "Videos Privacy",
        "ms-settings:privacy-videoslibrary",
        "Settings ▸ Privacy & security ▸ Videos library",
        &["videos privacy", "video access"],
        &["videos permission"],
    ),
    // ── Sift ─────────────────────────────────────────────────────────────────────────
    SettingEntry {
        name: "Sift Settings",
        target: "sift",
        breadcrumb: "Sift ▸ Settings",
        keywords: &[
            "sift",
            "sift settings",
            "sift preferences",
            "hotkey",
            "appearance",
            "search settings",
            "providers",
        ],
        aliases: &["settings", "preferences", "prefs", "sift"],
        kind: EntryKind::Sift,
    },
    // ── Control Panel applets & classic tools ─────────────────────────────────────────────
    c(
        "Programs and Features",
        "control:appwiz.cpl",
        "Control Panel ▸ Programs and Features",
        &[
            "programs and features",
            "uninstall a program",
            "add remove programs",
            "uninstall",
            "installed programs",
            "classic uninstall",
        ],
        &["add or remove programs", "appwiz"],
    ),
    c(
        "Power Options",
        "control:powercfg.cpl",
        "Control Panel ▸ Power Options",
        &[
            "power options",
            "power plan",
            "power plans",
            "sleep settings",
            "hibernate",
            "choose what the power buttons do",
        ],
        &["powercfg", "power plans"],
    ),
    c(
        "System Properties",
        "control:sysdm.cpl",
        "Control Panel ▸ System Properties",
        &[
            "system properties",
            "environment variables",
            "computer name",
            "advanced system settings",
            "performance settings",
            "virtual memory",
            "sysdm",
        ],
        &["environment variables", "advanced system settings"],
    ),
    c(
        "Network Connections",
        "control:ncpa.cpl",
        "Control Panel ▸ Network and Sharing Center ▸ Network Connections",
        &[
            "network connections",
            "network adapters",
            "adapter settings",
            "change adapter settings",
            "ncpa",
        ],
        &["adapters", "ncpa"],
    ),
    c(
        "Mouse Properties",
        "control:main.cpl",
        "Control Panel ▸ Mouse Properties",
        &[
            "mouse properties",
            "mouse settings",
            "pointer speed",
            "double click speed",
            "mouse buttons",
        ],
        &["main.cpl"],
    ),
    c(
        "Keyboard Properties",
        "control:main.cpl keyboard",
        "Control Panel ▸ Keyboard Properties",
        &[
            "keyboard properties",
            "keyboard settings",
            "key repeat",
            "repeat delay",
            "keyboard speed",
            "keyboard",
        ],
        &["keyboard"],
    ),
    c(
        "Date and Time",
        "control:timedate.cpl",
        "Control Panel ▸ Date and Time",
        &[
            "date and time properties",
            "classic date and time",
            "time zone",
            "internet time",
            "clock",
        ],
        &["timedate"],
    ),
    c(
        "Sound Properties",
        "control:mmsys.cpl",
        "Control Panel ▸ Sound",
        &[
            "sound properties",
            "playback devices",
            "recording devices",
            "sounds",
            "audio devices",
            "default audio device",
        ],
        &["mmsys", "audio devices"],
    ),
    c(
        "Region",
        "control:intl.cpl",
        "Control Panel ▸ Region",
        &[
            "region",
            "region and language",
            "date format",
            "currency format",
            "number format",
            "locale",
            "administrative language",
        ],
        &["intl", "regional settings"],
    ),
    c(
        "Display Settings (Control Panel)",
        "control:desk.cpl",
        "Control Panel ▸ Display",
        &["display properties", "screen resolution", "classic display"],
        &["desk.cpl"],
    ),
    c(
        "Windows Firewall",
        "control:firewall.cpl",
        "Control Panel ▸ Windows Defender Firewall",
        &[
            "windows firewall",
            "firewall settings",
            "allow an app through firewall",
        ],
        &["firewall"],
    ),
    c(
        "User Accounts",
        "control:netplwiz",
        "Control Panel ▸ User Accounts",
        &[
            "user accounts",
            "netplwiz",
            "require password",
            "password reset",
            "manage accounts",
        ],
        &["netplwiz"],
    ),
    c(
        "Credential Manager",
        "control:keymgr.dll",
        "Control Panel ▸ Credential Manager",
        &[
            "credential manager",
            "stored passwords",
            "windows credentials",
            "web credentials",
        ],
        &["keymgr"],
    ),
    c(
        "Device Manager",
        "devmgmt.msc",
        "Control Panel ▸ Device Manager",
        &[
            "device manager",
            "drivers",
            "hardware",
            "update driver",
            "devices",
            "devmgmt",
        ],
        &["devmgmt"],
    ),
    c(
        "Services",
        "services.msc",
        "Control Panel ▸ Administrative Tools ▸ Services",
        &[
            "services",
            "windows services",
            "start service",
            "stop service",
            "service manager",
        ],
        &["services.msc"],
    ),
    c(
        "Disk Management",
        "diskmgmt.msc",
        "Control Panel ▸ Administrative Tools ▸ Disk Management",
        &[
            "disk management",
            "partition",
            "format disk",
            "volumes",
            "drives",
            "diskmgmt",
        ],
        &["diskmgmt", "partitions"],
    ),
    c(
        "Task Scheduler",
        "taskschd.msc",
        "Control Panel ▸ Administrative Tools ▸ Task Scheduler",
        &[
            "task scheduler",
            "scheduled tasks",
            "scheduled tasks",
            "automation",
            "taskschd",
        ],
        &["taskschd", "scheduled tasks"],
    ),
    c(
        "System Information",
        "msinfo32.exe",
        "Control Panel ▸ Administrative Tools ▸ System Information",
        &[
            "system information",
            "msinfo32",
            "hardware info",
            "system summary",
            "msinfo",
        ],
        &["msinfo32", "system info"],
    ),
    c(
        "Resource Monitor",
        "resmon.exe",
        "Control Panel ▸ Administrative Tools ▸ Resource Monitor",
        &[
            "resource monitor",
            "resmon",
            "cpu usage",
            "memory usage",
            "disk usage",
            "network usage",
        ],
        &["resmon"],
    ),
    c(
        "Registry Editor",
        "regedit.exe",
        "Control Panel ▸ Administrative Tools ▸ Registry Editor",
        &[
            "registry editor",
            "registry",
            "regedit",
            "hkey",
            "registry keys",
        ],
        &["regedit"],
    ),
    c(
        "Event Viewer",
        "eventvwr.msc",
        "Control Panel ▸ Administrative Tools ▸ Event Viewer",
        &[
            "event viewer",
            "event log",
            "eventvwr",
            "system log",
            "application log",
            "windows logs",
        ],
        &["eventvwr", "event logs"],
    ),
    c(
        "Computer Management",
        "compmgmt.msc",
        "Control Panel ▸ Administrative Tools ▸ Computer Management",
        &["computer management", "compmgmt", "management console"],
        &["compmgmt"],
    ),
    c(
        "Performance Monitor",
        "perfmon.msc",
        "Control Panel ▸ Administrative Tools ▸ Performance Monitor",
        &["performance monitor", "perfmon", "performance counters"],
        &["perfmon"],
    ),
    c(
        "System Configuration",
        "msconfig.exe",
        "Control Panel ▸ Administrative Tools ▸ System Configuration",
        &[
            "system configuration",
            "msconfig",
            "boot options",
            "safe mode",
            "startup selection",
        ],
        &["msconfig", "safe mode"],
    ),
    c(
        "Local Group Policy Editor",
        "gpedit.msc",
        "Control Panel ▸ Administrative Tools ▸ Local Group Policy Editor",
        &[
            "group policy",
            "gpedit",
            "local group policy",
            "policy editor",
        ],
        &["gpedit", "group policy"],
    ),
    c(
        "Windows Update (Control Panel)",
        "control:wuaucpl.cpl",
        "Control Panel ▸ Windows Update",
        &["windows update classic", "update settings"],
        &["wuaucpl"],
    ),
    // ── Special folders ───────────────────────────────────────────────────────────────────
    f(
        "Recycle Bin",
        "shell:RecycleBinFolder",
        &[
            "recycle bin",
            "trash",
            "trash can",
            "deleted files",
            "wastebasket",
        ],
        &["trash"],
    ),
    f(
        "This PC",
        "shell:MyComputerFolder",
        &["this pc", "my computer", "computer", "drives", "my pc"],
        &["my computer", "computer"],
    ),
    f(
        "Network",
        "shell:NetworkPlacesFolder",
        &[
            "network",
            "network places",
            "network computers",
            "shared folders",
            "workgroup",
        ],
        &["network places"],
    ),
    f(
        "Printers",
        "shell:PrintersFolder",
        &["printers", "printers and faxes", "print queue"],
        &["printers folder"],
    ),
    f(
        "Fonts Folder",
        "shell:Fonts",
        &[
            "fonts folder",
            "installed fonts",
            "font library",
            "font viewer",
        ],
        &["font library"],
    ),
    f(
        "Downloads Folder",
        "shell:Downloads",
        &["downloads", "downloads folder"],
        &["downloads"],
    ),
    f(
        "Documents Folder",
        "shell:Documents",
        &["documents", "documents folder", "my documents"],
        &["my documents"],
    ),
    f(
        "Desktop Folder",
        "shell:Desktop",
        &["desktop", "desktop folder"],
        &["desktop"],
    ),
];

pub struct SettingsProvider;

impl Default for SettingsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsProvider {
    pub fn new() -> Self {
        Self
    }

    pub fn catalog_len() -> usize {
        CATALOG.len()
    }
}

/// Settings panes whose tile reflects a real, live Windows state. Currently only audio mute:
/// when the default output is muted, the Sound / Volume Mixer tiles show the `warning` tone with
/// a "Muted" label; unmuted (or unreadable) leaves the static icon untouched.
const AUDIO_TARGETS: &[&str] = &["ms-settings:sound", "ms-settings:appsvolume"];

fn live_icon_state(target: &str, muted: Option<bool>) -> Option<IconState> {
    if muted == Some(true) && AUDIO_TARGETS.contains(&target) {
        Some(IconState::warning().with_label("Muted"))
    } else {
        None
    }
}

fn item_for(entry: &SettingEntry, score: f32) -> ResultItem {
    let muted = if AUDIO_TARGETS.contains(&entry.target) {
        sift_platform::system::audio_muted()
    } else {
        None
    };
    item_for_with_mute(entry, score, muted)
}

fn item_for_with_mute(entry: &SettingEntry, score: f32, muted: Option<bool>) -> ResultItem {
    let (action_id, action_title, icon, badge, kind) = match entry.kind {
        EntryKind::Sift => (
            crate::placeholder::ACTION_OPEN_SETTINGS.to_string(),
            "Open Sift Settings".to_string(),
            "sparkle",
            "Sift",
            "sift",
        ),
        EntryKind::Settings => (
            format!("sp.open-target:{}", encode_payload(entry.target)),
            "Open".to_string(),
            "gear",
            "System Settings",
            "settings",
        ),
        EntryKind::ControlPanel => (
            format!("sp.open-target:{}", encode_payload(entry.target)),
            "Open".to_string(),
            "sliders",
            "Control Panel",
            "controlPanel",
        ),
        EntryKind::Folder => (
            format!("sp.open-target:{}", encode_payload(entry.target)),
            "Open".to_string(),
            "folder",
            "Folder",
            "folder",
        ),
    };
    let id = match entry.kind {
        EntryKind::Sift => "setting:sift".to_string(),
        _ => format!("setting:{}", encode_payload(entry.target)),
    };
    let mut item = ResultItem::new(
        id,
        entry.name,
        ResultCategory::SystemSetting,
        IconRef::Symbol {
            name: icon.to_string(),
        },
        score,
        PROVIDER_ID,
    )
    .with_subtitle(entry.breadcrumb)
    .with_metadata("kind", kind)
    .with_metadata("target", entry.target)
    .with_metadata("scope", "settings");
    item.badge = Some(badge.to_string());
    if entry.kind != EntryKind::Sift {
        item.metadata.insert("uri".into(), entry.target.into());
    }
    item.actions.push(ResultAction {
        id: action_id.clone(),
        title: action_title,
        kind: ActionKind::Custom { handler: action_id },
        shortcut: Some("Enter".into()),
        is_primary: true,
    });
    item.preview = PreviewData::Text {
        title: entry.name.to_string(),
        body: format!(
            "{}\n\nOpens: {}\n\nMatched keywords: {}",
            entry.breadcrumb,
            entry.target,
            entry.keywords.join(", ")
        ),
        language: None,
    };
    item.icon_state = live_icon_state(entry.target, muted);
    item
}

impl ResultProvider for SettingsProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "System Settings"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::SystemSetting]
    }

    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let text = query.text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        let normalized = normalize(text);
        if normalized.is_empty() {
            return Vec::new();
        }
        let fuzzy = ctx.config.search.fuzzy_matching;
        let mut items: Vec<ResultItem> = Vec::new();
        for entry in CATALOG {
            let name_quality = scoring::best_name_score(text, entry.name, entry.aliases, fuzzy);
            let keyword_quality = scoring::keyword_match_score(text, entry.keywords, fuzzy);
            let combined = name_quality.max(keyword_quality * 0.94);
            if combined <= 0.0 {
                continue;
            }
            let mut score = (0.93 * combined).min(0.95);
            let id = match entry.kind {
                EntryKind::Sift => "setting:sift".to_string(),
                _ => format!("setting:{}", encode_payload(entry.target)),
            };
            score += store::boost(&id);
            items.push(item_for(entry, score.min(0.98)));
        }
        items.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.title.cmp(&b.title))
        });
        items.truncate(25);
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
        SettingsProvider::new().query(&ctx, &query)
    }

    #[test]
    fn catalog_is_substantial_and_unique_by_name() {
        assert!(CATALOG.len() >= 120, "catalog size {}", CATALOG.len());
        let mut names: Vec<&str> = CATALOG.iter().map(|e| e.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len(), "duplicate setting names");
    }

    #[test]
    fn exact_and_keyword_matches_rank_first() {
        let items = search("display");
        assert_eq!(items[0].title, "Display");
        assert!(items[0].score > 0.9);
        assert_eq!(
            items[0].metadata.get("target").map(String::as_str),
            Some("ms-settings:display")
        );

        let items = search("night light");
        assert_eq!(items[0].title, "Night Light");
        assert_eq!(
            items[0].metadata.get("target").map(String::as_str),
            Some("ms-settings:display")
        );
    }

    #[test]
    fn macos_aliases_and_keywords_resolve() {
        let items = search("night shift");
        assert_eq!(items[0].title, "Night Light");
        let items = search("dark mode");
        assert!(items.iter().any(|i| i.title == "Colors"));
        let items = search("wifi");
        assert!(items
            .iter()
            .any(|i| i.metadata.get("target").map(String::as_str)
                == Some("ms-settings:network-wifi")));
        let items = search("trash");
        assert_eq!(items[0].title, "Recycle Bin");
    }

    #[test]
    fn sift_settings_quick_key_uses_shell_action() {
        let items = search("settings");
        let sift = items
            .iter()
            .find(|i| i.id == "setting:sift")
            .expect("Sift Settings entry present for 'settings'");
        assert_eq!(sift.category, ResultCategory::SystemSetting);
        assert_eq!(
            sift.actions[0].id,
            crate::placeholder::ACTION_OPEN_SETTINGS
        );
        assert!(items.iter().any(|i| i.title == "Sift Settings"));
    }

    #[test]
    fn control_panel_and_folders_have_expected_targets() {
        let items = search("device manager");
        assert_eq!(
            items[0].metadata.get("target").map(String::as_str),
            Some("devmgmt.msc")
        );
        let items = search("programs and features");
        assert_eq!(
            items[0].metadata.get("target").map(String::as_str),
            Some("control:appwiz.cpl")
        );
        let items = search("this pc");
        assert_eq!(items[0].title, "This PC");
        assert_eq!(
            items[0].metadata.get("target").map(String::as_str),
            Some("shell:MyComputerFolder")
        );
    }

    #[test]
    fn live_mute_state_marks_audio_panes_with_warning_tone() {
        assert_eq!(
            live_icon_state("ms-settings:sound", Some(true)),
            Some(IconState::warning().with_label("Muted"))
        );
        assert_eq!(
            live_icon_state("ms-settings:appsvolume", Some(true)),
            Some(IconState::warning().with_label("Muted"))
        );
        // Unmuted or unreadable leaves the static icon; non-audio panes never pick up mute state.
        assert_eq!(live_icon_state("ms-settings:sound", Some(false)), None);
        assert_eq!(live_icon_state("ms-settings:sound", None), None);
        assert_eq!(live_icon_state("ms-settings:display", Some(true)), None);
        assert_eq!(live_icon_state("ms-settings:network-wifi", Some(true)), None);

        let sound = CATALOG
            .iter()
            .find(|entry| entry.target == "ms-settings:sound")
            .expect("Sound entry present in catalog");
        let muted = item_for_with_mute(sound, 0.9, Some(true));
        assert_eq!(muted.icon_state, Some(IconState::warning().with_label("Muted")));
        assert_eq!(muted.title, "Sound");
        assert_eq!(muted.category, ResultCategory::SystemSetting);
        let unmuted = item_for_with_mute(sound, 0.9, Some(false));
        assert_eq!(unmuted.icon_state, None);

        let mixer = CATALOG
            .iter()
            .find(|entry| entry.target == "ms-settings:appsvolume")
            .expect("Volume Mixer entry present in catalog");
        assert_eq!(
            item_for_with_mute(mixer, 0.8, Some(true)).icon_state,
            Some(IconState::warning().with_label("Muted"))
        );
    }
}
