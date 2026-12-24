// All 42 design-system SVG icons (design/icons/), wired from the read-only reference folder.
// Original artwork for Sift for Windows (design/icons/icons.json).

import type { IconName } from "./iconNames";

import ic_mode_apps from "../../design/icons/mode-apps.svg?raw";
import ic_mode_files from "../../design/icons/mode-files.svg?raw";
import ic_mode_actions from "../../design/icons/mode-actions.svg?raw";
import ic_mode_clipboard from "../../design/icons/mode-clipboard.svg?raw";
import ic_glyph_search from "../../design/icons/glyph-search.svg?raw";
import ic_glyph_preview from "../../design/icons/glyph-preview.svg?raw";
import ic_glyph_quicklook from "../../design/icons/glyph-quicklook.svg?raw";
import ic_glyph_sparkle from "../../design/icons/glyph-sparkle.svg?raw";
import ic_glyph_globe from "../../design/icons/glyph-globe.svg?raw";
import ic_glyph_wiki from "../../design/icons/glyph-wiki.svg?raw";
import ic_glyph_mail from "../../design/icons/glyph-mail.svg?raw";
import ic_glyph_calendar from "../../design/icons/glyph-calendar.svg?raw";
import ic_glyph_clock from "../../design/icons/glyph-clock.svg?raw";
import ic_glyph_note from "../../design/icons/glyph-note.svg?raw";
import ic_glyph_contact from "../../design/icons/glyph-contact.svg?raw";
import ic_glyph_doc from "../../design/icons/glyph-doc.svg?raw";
import ic_glyph_image from "../../design/icons/glyph-image.svg?raw";
import ic_glyph_folder from "../../design/icons/glyph-folder.svg?raw";
import ic_glyph_command from "../../design/icons/glyph-command.svg?raw";
import ic_glyph_shield from "../../design/icons/glyph-shield.svg?raw";
import ic_glyph_keyboard from "../../design/icons/glyph-keyboard.svg?raw";
import ic_glyph_trash from "../../design/icons/glyph-trash.svg?raw";
import ic_glyph_copy from "../../design/icons/glyph-copy.svg?raw";
import ic_glyph_check from "../../design/icons/glyph-check.svg?raw";
import ic_glyph_close from "../../design/icons/glyph-close.svg?raw";
import ic_glyph_more from "../../design/icons/glyph-more.svg?raw";
import ic_glyph_chevron_left from "../../design/icons/glyph-chevron-left.svg?raw";
import ic_glyph_chevron_right from "../../design/icons/glyph-chevron-right.svg?raw";
import ic_glyph_chevron_down from "../../design/icons/glyph-chevron-down.svg?raw";
import ic_glyph_arrow_right from "../../design/icons/glyph-arrow-right.svg?raw";
import ic_glyph_lock from "../../design/icons/glyph-lock.svg?raw";
import ic_glyph_settings from "../../design/icons/glyph-settings.svg?raw";
import ic_glyph_dictionary from "../../design/icons/glyph-dictionary.svg?raw";
import ic_glyph_warning from "../../design/icons/glyph-warning.svg?raw";
import ic_glyph_info from "../../design/icons/glyph-info.svg?raw";
import ic_glyph_send from "../../design/icons/glyph-send.svg?raw";
import ic_glyph_edit from "../../design/icons/glyph-edit.svg?raw";
import ic_glyph_eye from "../../design/icons/glyph-eye.svg?raw";
import ic_glyph_star from "../../design/icons/glyph-star.svg?raw";
import ic_glyph_timer from "../../design/icons/glyph-timer.svg?raw";
import ic_sift_app from "../../design/icons/sift-app.svg?raw";
import ic_sift_tray from "../../design/icons/sift-tray.svg?raw";

const RAW: Record<string, string> = {
  "apps": ic_mode_apps,
  "files": ic_mode_files,
  "actions": ic_mode_actions,
  "clipboard": ic_mode_clipboard,
  "search": ic_glyph_search,
  "preview": ic_glyph_preview,
  "quicklook": ic_glyph_quicklook,
  "sparkle": ic_glyph_sparkle,
  "globe": ic_glyph_globe,
  "wiki": ic_glyph_wiki,
  "mail": ic_glyph_mail,
  "calendar": ic_glyph_calendar,
  "clock": ic_glyph_clock,
  "note": ic_glyph_note,
  "contact": ic_glyph_contact,
  "doc": ic_glyph_doc,
  "image": ic_glyph_image,
  "folder": ic_glyph_folder,
  "command": ic_glyph_command,
  "shield": ic_glyph_shield,
  "keyboard": ic_glyph_keyboard,
  "trash": ic_glyph_trash,
  "copy": ic_glyph_copy,
  "check": ic_glyph_check,
  "close": ic_glyph_close,
  "more": ic_glyph_more,
  "chevronLeft": ic_glyph_chevron_left,
  "chevronRight": ic_glyph_chevron_right,
  "chevronDown": ic_glyph_chevron_down,
  "arrowRight": ic_glyph_arrow_right,
  "lock": ic_glyph_lock,
  "gear": ic_glyph_settings,
  "dictionary": ic_glyph_dictionary,
  "warning": ic_glyph_warning,
  "info": ic_glyph_info,
  "send": ic_glyph_send,
  "edit": ic_glyph_edit,
  "eye": ic_glyph_eye,
  "star": ic_glyph_star,
  "timer": ic_glyph_timer,
  "sift-app": ic_sift_app,
  "sift-tray": ic_sift_tray,
};

function innerOf(raw: string): string {
  const trimmed = raw.trim();
  const open = trimmed.indexOf(">");
  const close = trimmed.lastIndexOf("</svg>");
  return open >= 0 && close > open ? trimmed.slice(open + 1, close).trim() : trimmed;
}

export const DESIGN_ICON_INNER: Record<string, string> = Object.fromEntries(
  Object.entries(RAW).map(([name, raw]) => [name, innerOf(raw)]),
);

export const DESIGN_ICON_NAMES: IconName[] = ["apps", "files", "actions", "clipboard", "search", "preview", "quicklook", "sparkle", "globe", "wiki", "mail", "calendar", "clock", "note", "contact", "doc", "image", "folder", "command", "shield", "keyboard", "trash", "copy", "check", "close", "more", "chevronLeft", "chevronRight", "chevronDown", "arrowRight", "lock", "gear", "dictionary", "warning", "info", "send", "edit", "eye", "star", "timer", "sift-app", "sift-tray"];
