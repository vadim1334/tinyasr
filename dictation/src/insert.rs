use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    IsWindow, IsWindowVisible, SetForegroundWindow, GA_ROOT, GUITHREADINFO,
};

static LAST_FOREIGN: AtomicIsize = AtomicIsize::new(0);

const MENU_MASK_VK: u16 = 0xE8;
const INJECT_TAG: usize = 0x4449_4354;

#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub root: isize,
    pub focus: isize,
}

impl Target {
    pub fn root_hwnd(self) -> HWND {
        HWND(self.root as *mut _)
    }
}

pub fn remember_foreground(hwnd: HWND) {
    if let Some(target) = target_from_hwnd(hwnd) {
        LAST_FOREIGN.store(target.root, Ordering::SeqCst);
    }
}

pub fn capture_target() -> Option<Target> {
    unsafe {
        if let Some(target) = target_from_hwnd(GetForegroundWindow()) {
            LAST_FOREIGN.store(target.root, Ordering::SeqCst);
            return Some(target);
        }
        let last = LAST_FOREIGN.load(Ordering::SeqCst);
        if last == 0 {
            return None;
        }
        target_from_hwnd(HWND(last as *mut _))
    }
}

pub fn target_alive(target: Target) -> bool {
    unsafe {
        let root = target.root_hwnd();
        !root.0.is_null() && IsWindow(root).as_bool() && target_from_hwnd(root).is_some()
    }
}

fn target_from_hwnd(hwnd: HWND) -> Option<Target> {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
            return None;
        }
        let root = {
            let ancestor = GetAncestor(hwnd, GA_ROOT);
            if ancestor.0.is_null() {
                hwnd
            } else {
                ancestor
            }
        };
        if !IsWindowVisible(root).as_bool() || is_shell_surface(root) {
            return None;
        }
        let mut pid = 0u32;
        let thread = GetWindowThreadProcessId(root, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let focus = if thread != 0 && GetGUIThreadInfo(thread, &mut info).is_ok() && !info.hwndFocus.0.is_null()
        {
            info.hwndFocus
        } else {
            root
        };
        Some(Target {
            root: root.0 as isize,
            focus: focus.0 as isize,
        })
    }
}

unsafe fn is_shell_surface(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut buf);
    if n <= 0 {
        return false;
    }
    let class = String::from_utf16_lossy(&buf[..n as usize]);
    matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

pub fn copy_text(text: &str) -> Result<(), String> {
    unsafe {
        OpenClipboard(HWND::default()).map_err(|_| "Не удалось открыть буфер обмена.".to_string())?;
        let result = (|| {
            EmptyClipboard().map_err(|_| "Не удалось очистить буфер обмена.".to_string())?;
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            wide.push(0);
            let bytes = wide.len() * 2;
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes)
                .map_err(|_| "Не удалось выделить память для буфера обмена.".to_string())?;
            let ptr = GlobalLock(mem) as *mut u16;
            if ptr.is_null() {
                let _ = GlobalFree(mem);
                return Err("Не удалось записать текст в буфер обмена.".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(13, HANDLE(mem.0)).is_err() {
                let _ = GlobalFree(mem);
                return Err("Не удалось положить текст в буфер обмена.".into());
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

pub fn mask_alt_menu() {
    unsafe {
        if key_down(VK_MENU) {
            let _ = send_vk(MENU_MASK_VK, false);
            let _ = send_vk(MENU_MASK_VK, true);
        }
    }
}

pub fn flatten_line_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if ch == '\n' || ch == '\u{2028}' || ch == '\u{2029}' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn insert_text(text: &str, target: Target) -> Result<(), String> {
    let text = flatten_line_breaks(text);
    if text.is_empty() {
        return Ok(());
    }
    let text = text.as_str();
    if !restore_target(target) {
        return Err("Не удалось вернуть фокус в исходное окно.".into());
    }
    wait_modifiers_released();
    unsafe {
        if modifiers_down() {
            release_modifiers();
        }
    }
    thread::sleep(Duration::from_millis(40));
    if !same_target(target) {
        if !restore_target(target) {
            return Err("Исходное окно больше не активно.".into());
        }
        thread::sleep(Duration::from_millis(30));
    }
    unsafe {
        if modifiers_down() {
            return Err("Не удалось вставить текст: служебные клавиши ещё нажаты.".into());
        }
        send_unicode(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_become_spaces() {
        assert_eq!(flatten_line_breaks("привет\nмир"), "привет мир");
        assert_eq!(flatten_line_breaks("а\r\nб\rв"), "а б в");
        assert!(!flatten_line_breaks("строка\nещё").contains('\n'));
    }
}

fn restore_target(target: Target) -> bool {
    unsafe {
        let root = target.root_hwnd();
        if root.0.is_null() || !IsWindow(root).as_bool() {
            return false;
        }
        let foreground = GetForegroundWindow();
        if foreground == root {
            return true;
        }
        let current = GetCurrentThreadId();
        let fg_thread = if foreground.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(foreground, None)
        };
        let target_thread = GetWindowThreadProcessId(root, None);
        if fg_thread != 0 && fg_thread != current {
            let _ = AttachThreadInput(current, fg_thread, true);
        }
        if target_thread != 0 && target_thread != current {
            let _ = AttachThreadInput(current, target_thread, true);
        }
        let _ = SetForegroundWindow(root);
        let focus = HWND(target.focus as *mut _);
        if !focus.0.is_null() && IsWindow(focus).as_bool() {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(focus);
        }
        if fg_thread != 0 && fg_thread != current {
            let _ = AttachThreadInput(current, fg_thread, false);
        }
        if target_thread != 0 && target_thread != current {
            let _ = AttachThreadInput(current, target_thread, false);
        }
        thread::sleep(Duration::from_millis(30));
        GetForegroundWindow() == root
    }
}

fn same_target(target: Target) -> bool {
    unsafe { GetForegroundWindow() == target.root_hwnd() }
}

fn wait_modifiers_released() {
    for _ in 0..150 {
        unsafe {
            if !modifiers_down() {
                return;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}

unsafe fn modifiers_down() -> bool {
    key_down(VK_CONTROL)
        || key_down(VK_MENU)
        || key_down(VK_SHIFT)
        || key_down(VK_LWIN)
        || key_down(VK_RWIN)
}

unsafe fn release_modifiers() {
    if key_down(VK_MENU) {
        let _ = send_vk(MENU_MASK_VK, false);
        let _ = send_vk(MENU_MASK_VK, true);
    }
    for vk in [
        VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN,
    ] {
        if key_down(vk) {
            let _ = send_vk(vk.0, true);
        }
    }
}

unsafe fn key_down(vk: VIRTUAL_KEY) -> bool {
    GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0
}

unsafe fn send_vk(vk: u16, up: bool) -> bool {
    let mut flags = Default::default();
    if up {
        flags = KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECT_TAG,
            },
        },
    };
    SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1
}

unsafe fn send_unicode(text: &str) -> Result<(), String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut inputs = Vec::with_capacity(units.len() * 2);
    for unit in units {
        inputs.push(unicode_event(unit, false));
        inputs.push(unicode_event(unit, true));
    }
    for chunk in inputs.chunks(64) {
        let sent = SendInput(chunk, std::mem::size_of::<INPUT>() as i32);
        if sent != chunk.len() as u32 {
            return Err("Не удалось вставить текст в исходное окно.".into());
        }
        thread::sleep(Duration::from_millis(8));
    }
    Ok(())
}

fn unicode_event(unit: u16, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECT_TAG,
            },
        },
    }
}
