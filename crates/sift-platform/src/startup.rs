//! Start-with-Windows via the per-user `Run` registry key:
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `Sift`.
//!
//! The pre-rename `Run` value is migrated to `Sift` once on startup.

use std::fmt;
use std::path::Path;

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

pub const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE_NAME: &str = "Sift";

fn legacy_run_value_name() -> String {
    sift_core::legacy_names::title()
}

#[derive(Debug)]
pub enum StartupError {
    Registry(std::io::Error),
}

impl fmt::Display for StartupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartupError::Registry(e) => write!(f, "startup registry error: {e}"),
        }
    }
}

impl std::error::Error for StartupError {}

impl From<std::io::Error> for StartupError {
    fn from(value: std::io::Error) -> Self {
        StartupError::Registry(value)
    }
}

/// Format the command stored in the `Run` value: quoted executable plus optional arguments.
pub fn run_command_line(exe_path: &Path, args: &str) -> String {
    let args = args.trim();
    if args.is_empty() {
        format!("\"{}\"", exe_path.display())
    } else {
        format!("\"{}\" {args}", exe_path.display())
    }
}

fn trailing_args(command: &str) -> &str {
    if let Some(rest) = command.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[end + 1..].trim();
        }
    }
    command
        .split_once(char::is_whitespace)
        .map(|(_, args)| args.trim())
        .unwrap_or("")
}

/// Rewrite a legacy `Run` command to point at the current executable while keeping its args.
pub fn migrated_command(legacy: &str, exe_path: Option<&Path>) -> String {
    match exe_path {
        Some(exe) => run_command_line(exe, trailing_args(legacy)),
        None => legacy.to_string(),
    }
}

fn read_value(key: &RegKey, name: &str) -> Result<Option<String>, StartupError> {
    match key.get_value::<String, _>(name) {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Read the command currently registered for Sift (or the pre-rename value), if any.
pub fn registered_command() -> Result<Option<String>, StartupError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hkcu.open_subkey_with_flags(RUN_KEY_PATH, KEY_READ) {
        Ok(key) => key,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if let Some(value) = read_value(&key, RUN_VALUE_NAME)? {
        return Ok(Some(value));
    }
    read_value(&key, &legacy_run_value_name())
}

/// True when the `Run` value exists.
pub fn is_enabled() -> Result<bool, StartupError> {
    Ok(registered_command()?.is_some())
}

/// Rename the pre-rename `Run` value to `Sift`, pointing it at `exe_path` when given.
/// Existing `Sift` values win; the legacy value is removed either way. Returns the migrated
/// command when a legacy value was present.
pub fn migrate_legacy_value(exe_path: Option<&Path>) -> Result<Option<String>, StartupError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hkcu.open_subkey_with_flags(RUN_KEY_PATH, KEY_READ | KEY_WRITE) {
        Ok(key) => key,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let legacy_name = legacy_run_value_name();
    let Some(legacy) = read_value(&key, &legacy_name)? else {
        return Ok(None);
    };
    let command = match read_value(&key, RUN_VALUE_NAME)? {
        Some(existing) => existing,
        None => {
            let updated = migrated_command(&legacy, exe_path);
            key.set_value(RUN_VALUE_NAME, &updated)?;
            updated
        }
    };
    match key.delete_value(&legacy_name) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(Some(command))
}

/// Enable or disable start-with-Windows. When enabling, the value points at `exe_path` with
/// `args` (the shell passes `--autostart`). Disabling deletes the value; deleting a missing value
/// is not an error.
pub fn set_enabled(exe_path: &Path, args: &str, enabled: bool) -> Result<(), StartupError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(RUN_KEY_PATH)?;
    if enabled {
        let command = run_command_line(exe_path, args);
        key.set_value(RUN_VALUE_NAME, &command)?;
        match key.delete_value(&legacy_run_value_name()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    } else {
        let legacy_name = legacy_run_value_name();
        for name in [RUN_VALUE_NAME, legacy_name.as_str()] {
            match key.delete_value(name) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_quotes_exe_and_appends_args() {
        let exe = Path::new(r"C:\Program Files\Sift\Sift.exe");
        assert_eq!(
            run_command_line(exe, ""),
            r#""C:\Program Files\Sift\Sift.exe""#
        );
        assert_eq!(
            run_command_line(exe, "--autostart"),
            r#""C:\Program Files\Sift\Sift.exe" --autostart"#
        );
        assert_eq!(run_command_line(exe, "   "), format!("\"{}\"", exe.display()));
    }

    #[test]
    fn migrated_command_rewrites_exe_and_keeps_args() {
        let legacy_name = legacy_run_value_name();
        let legacy = format!(r#""C:\Users\Alex\Desktop\{legacy_name}.exe" --autostart"#);
        let exe = Path::new(r"C:\Users\Alex\Desktop\Sift.exe");
        assert_eq!(
            migrated_command(&legacy, Some(exe)),
            r#""C:\Users\Alex\Desktop\Sift.exe" --autostart"#
        );
        assert_eq!(
            migrated_command(&format!(r#""C:\old\{legacy_name}.exe""#), Some(exe)),
            r#""C:\Users\Alex\Desktop\Sift.exe""#
        );
        assert_eq!(migrated_command(&legacy, None), legacy);
    }
}
