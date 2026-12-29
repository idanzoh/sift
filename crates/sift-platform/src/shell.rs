//! Shell/COM helpers for application discovery, .lnk resolution and launching
//! (new file added by the providers thread; existing platform files untouched).

use std::path::Path;

use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_CANCELLED, HWND, PROPERTYKEY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx, IPersistFile,
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder,
    IApplicationActivationManager, IEnumShellItems, IShellItem, IShellItem2, IShellLinkW,
    SHCreateItemFromParsingName, SHGetKnownFolderItem, ShellExecuteExW, ShellLink, AO_NONE,
    KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, SIGDN_FILESYSPATH,
    SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

struct ComScope {
    uninit: bool,
}

impl ComScope {
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self { uninit: hr.is_ok() }
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn pwstr_to_string(pw: PWSTR) -> String {
    if pw.0.is_null() {
        return String::new();
    }
    let value = unsafe { pw.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(pw.0 as *const _)) };
    value
}

fn property_key(name: PCWSTR) -> Option<PROPERTYKEY> {
    let mut key = PROPERTYKEY::default();
    unsafe { PSGetPropertyKeyFromName(name, &mut key).ok()? };
    Some(key)
}

fn get_prop_string(item: &IShellItem2, name: PCWSTR) -> Option<String> {
    let key = property_key(name)?;
    let pw = unsafe { item.GetString(&key).ok()? };
    let value = pwstr_to_string(pw);
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Parsed `.lnk` shortcut details.
#[derive(Debug, Clone, Default)]
pub struct LnkInfo {
    pub target: Option<String>,
    pub arguments: String,
    pub working_dir: Option<String>,
    pub icon_path: Option<String>,
    /// Icon index returned by `IShellLinkW::GetIconLocation` (negative values are resource IDs).
    pub icon_index: i32,
    pub description: Option<String>,
    pub aumid: Option<String>,
}

/// Resolve a `.lnk` shortcut through `IShellLinkW` + `IPersistFile` (COM STA on this thread).
pub fn resolve_shortcut(path: &Path) -> Option<LnkInfo> {
    let _com = ComScope::init();
    let wide_path = wide(&path.to_string_lossy());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        if file.Load(PCWSTR(wide_path.as_ptr()), STGM_READ).is_err() {
            return None;
        }
        let mut info = LnkInfo::default();

        let mut buf = [0u16; 1024];
        if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() {
            let target = from_wide(&buf);
            if !target.trim().is_empty() {
                info.target = Some(target);
            }
        }
        let mut buf = [0u16; 2048];
        if link.GetArguments(&mut buf).is_ok() {
            let args = from_wide(&buf);
            if !args.trim().is_empty() {
                info.arguments = args;
            }
        }
        let mut buf = [0u16; 1024];
        if link.GetWorkingDirectory(&mut buf).is_ok() {
            let dir = from_wide(&buf);
            if !dir.trim().is_empty() {
                info.working_dir = Some(dir);
            }
        }
        let mut buf = [0u16; 1024];
        if link.GetDescription(&mut buf).is_ok() {
            let desc = from_wide(&buf);
            if !desc.trim().is_empty() {
                info.description = Some(desc);
            }
        }
        let mut buf = [0u16; 1024];
        let mut icon_index = 0i32;
        if link.GetIconLocation(&mut buf, &mut icon_index).is_ok() {
            let icon = from_wide(&buf);
            if !icon.trim().is_empty() {
                info.icon_path = Some(icon);
                info.icon_index = icon_index;
            }
        }

        // Packaged/UWP shortcuts have no filesystem target; the AUMID lives on the shell item.
        if info.target.is_none() {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem2>(
                PCWSTR(wide_path.as_ptr()),
                None::<&IBindCtx>,
            ) {
                info.aumid = get_prop_string(&item, w!("System.AppUserModel.ID"));
            }
        }
        Some(info)
    }
}

/// One entry from `shell:AppsFolder` that carries an AppUserModelID (packaged apps).
#[derive(Debug, Clone)]
pub struct ShellAppEntry {
    pub aumid: String,
    pub name: String,
    pub install_path: Option<String>,
}

/// Enumerate `shell:AppsFolder` and keep entries that expose a `System.AppUserModel.ID`.
pub fn enumerate_apps_folder() -> Vec<ShellAppEntry> {
    let _com = ComScope::init();
    let mut out = Vec::new();
    unsafe {
        let folder: IShellItem =
            match SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) {
                Ok(item) => item,
                Err(err) => {
                    log::debug!("AppsFolder unavailable: {err}");
                    return out;
                }
            };
        let enumerator: IEnumShellItems =
            match folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems) {
                Ok(e) => e,
                Err(err) => {
                    log::debug!("AppsFolder enumeration failed: {err}");
                    return out;
                }
            };
        let mut buffer: [Option<IShellItem>; 1] = [None];
        loop {
            let mut fetched = 0u32;
            if enumerator.Next(&mut buffer, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = buffer[0].take() else { break };
            let Ok(item2) = item.cast::<IShellItem2>() else {
                continue;
            };
            let Some(aumid) = get_prop_string(&item2, w!("System.AppUserModel.ID")) else {
                continue;
            };
            let name = get_prop_string(&item2, w!("System.ItemNameDisplay"))
                .or_else(|| {
                    item.GetDisplayName(SIGDN_NORMALDISPLAY)
                        .ok()
                        .map(pwstr_to_string)
                })
                .unwrap_or_else(|| aumid.clone());
            let install_path = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .ok()
                .map(pwstr_to_string)
                .filter(|s| !s.trim().is_empty());
            out.push(ShellAppEntry {
                aumid,
                name,
                install_path,
            });
        }
    }
    out
}

/// `HKLM`/`HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths` entries.
pub fn registry_app_paths() -> Vec<(String, String)> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
    use winreg::RegKey;

    let mut out = Vec::new();
    let subkey = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let Ok(root_key) = RegKey::predef(root).open_subkey_with_flags(subkey, KEY_READ) else {
            continue;
        };
        for name in root_key.enum_keys().flatten() {
            let Ok(key) = root_key.open_subkey_with_flags(&name, KEY_READ) else {
                continue;
            };
            let exe: String = match key.get_value("") {
                Ok(v) => v,
                Err(_) => continue,
            };
            if !exe.trim().is_empty() && Path::new(&exe).exists() {
                out.push((name, exe));
            }
        }
    }
    out
}

/// `ShellExecuteExW` wrapper. `verb` defaults to `open`.
pub fn shell_execute(file: &str, params: Option<&str>, verb: Option<&str>) -> Result<(), String> {
    let verb_w = wide(verb.unwrap_or("open"));
    let file_w = wide(file);
    let params_w = params.map(wide);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        hwnd: HWND(std::ptr::null_mut()),
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: match params_w.as_ref() {
            Some(p) => PCWSTR(p.as_ptr()),
            None => PCWSTR::null(),
        },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        match ShellExecuteExW(&mut info) {
            Ok(()) => Ok(()),
            Err(err) => {
                let code = GetLastError();
                if code == ERROR_CANCELLED {
                    return Err("cancelled: the elevation prompt was declined".into());
                }
                Err(format!(
                    "ShellExecuteExW failed for '{file}': {err} ({code:?})"
                ))
            }
        }
    }
}

/// Open a file, `.lnk`, URI (`ms-settings:`, `shell:`, `https:`…) with the shell.
pub fn shell_open(target: &str) -> Result<(), String> {
    shell_execute(target, None, None)
}

/// Activate a packaged app by AUMID through `IApplicationActivationManager`, with an
/// `explorer.exe shell:AppsFolder\…` fallback.
pub fn activate_aumid(aumid: &str) -> Result<(), String> {
    let _com = ComScope::init();
    let wide_aumid = wide(aumid);
    let empty = [0u16; 1];
    let result = unsafe {
        let manager: Result<IApplicationActivationManager, _> =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER);
        match manager {
            Ok(manager) => manager
                .ActivateApplication(PCWSTR(wide_aumid.as_ptr()), PCWSTR(empty.as_ptr()), AO_NONE)
                .map(|_pid| ()),
            Err(err) => Err(err),
        }
    };
    if result.is_ok() {
        return Ok(());
    }
    let fallback = format!("shell:AppsFolder\\{aumid}");
    shell_execute("explorer.exe", Some(&fallback), None)
}

/// Reveal `path` in File Explorer with the item selected.
pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
    let cleaned = path.replace('"', "");
    shell_execute(
        "explorer.exe",
        Some(&format!("/select,\"{cleaned}\"")),
        None,
    )
}

/// Launch a file/app elevated (`runas` verb). Returns `"cancelled: …"` when UAC is declined.
pub fn run_as_admin(path: &str) -> Result<(), String> {
    shell_execute(path, None, Some("runas"))
}
