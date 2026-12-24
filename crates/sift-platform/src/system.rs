//! Session/power helpers and locale lookup (new file added by the providers thread).
//!
//! Destructive helpers are only invoked by provider actions after an explicit second-step
//! confirmation; tests use the providers' dry-run mode instead of calling these.

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::WindowsProgramming::GetUserNameW;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI};

/// Whether the default audio output endpoint (speakers/headphones) is currently muted. Returns
/// `None` when Windows cannot report it (no output device, endpoint unavailable, or COM failure).
/// Read-only and safe to call from any thread; the COM apartment is initialized per call.
pub fn audio_muted() -> Option<bool> {
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            Some(volume.GetMute().ok()?.as_bool())
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

pub fn lock_workstation() -> Result<(), String> {
    unsafe { LockWorkStation().map_err(|e| format!("LockWorkStation failed: {e}")) }
}

pub fn sleep() -> Result<(), String> {
    let ok = unsafe { SetSuspendState(false, false, false) };
    if ok {
        Ok(())
    } else {
        Err("the system refused the sleep request".into())
    }
}

fn run_shutdown_tool(args: &[&str]) -> Result<(), String> {
    let status = std::process::Command::new("shutdown.exe")
        .args(args)
        .status()
        .map_err(|e| format!("could not start shutdown.exe: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("shutdown.exe exited with {status}"))
    }
}

pub fn sign_out() -> Result<(), String> {
    run_shutdown_tool(&["/l"])
}

pub fn shutdown(restart: bool) -> Result<(), String> {
    if restart {
        run_shutdown_tool(&["/r", "/t", "0"])
    } else {
        run_shutdown_tool(&["/s", "/t", "0"])
    }
}

pub fn empty_recycle_bin() -> Result<(), String> {
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI;
    unsafe {
        SHEmptyRecycleBinW(None, PCWSTR::null(), flags)
            .map_err(|e| format!("could not empty the Recycle Bin: {e}"))
    }
}

/// BCP-47 locale name of the current user (e.g. `en-US`), when Windows reports one.
pub fn system_locale() -> Option<String> {
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len <= 1 {
        return None;
    }
    let end = (len as usize).saturating_sub(1).min(buf.len());
    String::from_utf16(&buf[..end])
        .ok()
        .filter(|s| !s.is_empty())
}

/// The signed-in Windows account, as reported by Win32 (`GetUserNameExW` display name,
/// `GetUserNameW` account name) with environment fallbacks. Never contains an email address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CurrentUser {
    pub display_name: Option<String>,
    pub user_name: Option<String>,
    pub domain: Option<String>,
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn account_display_name() -> Option<String> {
    let mut buf = [0u16; 257];
    let mut size = buf.len() as u32;
    let ok = unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut size) };
    if !ok {
        return None;
    }
    let name = wide_to_string(&buf);
    (!name.is_empty()).then_some(name)
}

fn account_user_name() -> Option<String> {
    let mut buf = [0u16; 257];
    let mut size = buf.len() as u32;
    if unsafe { GetUserNameW(Some(PWSTR(buf.as_mut_ptr())), &mut size) }.is_err() {
        return None;
    }
    let name = wide_to_string(&buf);
    (!name.is_empty()).then_some(name)
}

/// Display name, account user name and domain for the signed-in Windows user.
pub fn current_user() -> CurrentUser {
    let display_name = account_display_name();
    let user_name = account_user_name()
        .or_else(|| std::env::var("USERNAME").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()));
    let domain = std::env::var("USERDOMAIN")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    CurrentUser { display_name, user_name, domain }
}
