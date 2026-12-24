//! Global hotkey registration via `RegisterHotKey` on a dedicated message-pump thread.
//!
//! Using our own thread (instead of a window procedure) gives a summon path with no window
//! creation on the critical path: the hotkey thread wakes, invokes the callback, and the shell
//! shows the pre-warmed overlay. Conflicts are reported as [`HotkeyError::AlreadyRegistered`]
//! (Win32 error 1409) so the shell can fall back to an alternate binding gracefully.

use std::fmt;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use sift_core::{HotkeyBinding, Key, Modifiers};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_HOTKEY_ALREADY_REGISTERED};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, PostThreadMessageW, MSG, WM_HOTKEY};

const HOTKEY_ID: i32 = 0x5350; // 'SP'
const WM_APP_QUIT: u32 = 0x8000 + 0x51;

const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;
const MOD_NOREPEAT: u32 = 0x4000;

/// Why a hotkey could not be registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    /// Another application already owns this key combination (Win32 error 1409).
    AlreadyRegistered { binding: String },
    /// `RegisterHotKey` failed for another reason.
    RegisterFailed { binding: String, code: u32 },
    /// The key cannot be mapped to a Win32 virtual-key code.
    UnsupportedKey { binding: String },
    /// Spawning the hotkey thread failed.
    ThreadSpawn(String),
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HotkeyError::AlreadyRegistered { binding } => {
                write!(f, "hotkey {binding} is already registered by another application")
            }
            HotkeyError::RegisterFailed { binding, code } => {
                write!(f, "RegisterHotKey failed for {binding} (Win32 error {code})")
            }
            HotkeyError::UnsupportedKey { binding } => {
                write!(f, "key in {binding} has no Win32 virtual-key mapping")
            }
            HotkeyError::ThreadSpawn(message) => write!(f, "hotkey thread failed to start: {message}"),
        }
    }
}

impl std::error::Error for HotkeyError {}

/// Live registration. Dropping it posts a quit message to the hotkey thread, unregisters the key
/// and joins the thread; the hotkey stops firing before `drop` returns.
pub struct HotkeyRegistration {
    binding: HotkeyBinding,
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HotkeyRegistration {
    pub fn binding(&self) -> HotkeyBinding {
        self.binding
    }

    /// Register `binding` globally. `on_pressed` runs on the hotkey thread — keep it tiny and
    /// non-blocking (the shell dispatches window work from it).
    pub fn register<F>(binding: HotkeyBinding, on_pressed: F) -> Result<Self, HotkeyError>
    where
        F: Fn() + Send + 'static,
    {
        let modifiers = to_win32_modifiers(binding.modifiers) | MOD_NOREPEAT;
        let vk = virtual_key_for(&binding.key).ok_or_else(|| HotkeyError::UnsupportedKey {
            binding: binding.to_string(),
        })?;
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, HotkeyError>>();
        let binding_text = binding.to_string();
        let binding_for_thread = binding;

        let join = thread::Builder::new()
            .name("sift-hotkey".into())
            .spawn(move || unsafe {
                // Registering before the first GetMessage creates the thread's message queue.
                if RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, modifiers as HOT_KEY_MODIFIERS, vk)
                    == 0
                {
                    let code = GetLastError();
                    let err = if code == ERROR_HOTKEY_ALREADY_REGISTERED {
                        HotkeyError::AlreadyRegistered {
                            binding: binding_text.clone(),
                        }
                    } else {
                        HotkeyError::RegisterFailed {
                            binding: binding_text.clone(),
                            code,
                        }
                    };
                    let _ = ready_tx.send(Err(err));
                    return;
                }

                let thread_id = GetCurrentThreadId();
                if ready_tx.send(Ok(thread_id)).is_err() {
                    UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
                    return;
                }

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_HOTKEY && msg.wParam == HOTKEY_ID as usize {
                        on_pressed();
                    } else if msg.message == WM_APP_QUIT {
                        break;
                    }
                }
                UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
                let _ = binding_for_thread;
            })
            .map_err(|e| HotkeyError::ThreadSpawn(e.to_string()))?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                binding,
                thread_id,
                join: Some(join),
            }),
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                let _ = join.join();
                Err(HotkeyError::ThreadSpawn(
                    "hotkey thread exited before confirming registration".into(),
                ))
            }
        }
    }
}

impl Drop for HotkeyRegistration {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.thread_id, WM_APP_QUIT, 0, 0);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn to_win32_modifiers(modifiers: Modifiers) -> u32 {
    let mut bits = 0u32;
    if modifiers.alt {
        bits |= MOD_ALT;
    }
    if modifiers.ctrl {
        bits |= MOD_CONTROL;
    }
    if modifiers.shift {
        bits |= MOD_SHIFT;
    }
    if modifiers.win {
        bits |= MOD_WIN;
    }
    bits
}

/// Map a parsed [`Key`] to a Win32 virtual-key code.
pub fn virtual_key_for(key: &Key) -> Option<u32> {
    let vk = match key {
        Key::Space => 0x20,
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Backspace => 0x08,
        Key::Escape => 0x1B,
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::End => 0x23,
        Key::Home => 0x24,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::F(n) if (1..=24).contains(n) => 0x70 + u32::from(*n - 1),
        Key::Digit(d) if *d <= 9 => 0x30 + u32::from(*d),
        Key::Letter(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase() as u32,
        Key::Punctuation(c) => match c {
            ';' => 0xBA,
            '=' => 0xBB,
            ',' => 0xBC,
            '-' => 0xBD,
            '.' => 0xBE,
            '/' => 0xBF,
            '`' => 0xC0,
            '[' => 0xDB,
            '\\' => 0xDC,
            ']' => 0xDD,
            '\'' => 0xDE,
            _ => return None,
        },
        _ => return None,
    };
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_keys_follow_win32_codes() {
        assert_eq!(virtual_key_for(&Key::Space), Some(0x20));
        assert_eq!(virtual_key_for(&Key::Letter('k')), Some(0x4B));
        assert_eq!(virtual_key_for(&Key::Digit(7)), Some(0x37));
        assert_eq!(virtual_key_for(&Key::F(1)), Some(0x70));
        assert_eq!(virtual_key_for(&Key::F(24)), Some(0x87));
        assert_eq!(virtual_key_for(&Key::Punctuation('-')), Some(0xBD));
    }

    #[test]
    fn modifiers_map_to_register_hot_key_flags() {
        let binding: HotkeyBinding = "Ctrl+Alt+Shift+Win+K".parse().unwrap();
        assert_eq!(to_win32_modifiers(binding.modifiers), MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN);
        assert_eq!(to_win32_modifiers(Modifiers::ALT), MOD_ALT);
    }
}
