use std::fs::{self, OpenOptions};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::config::exe_dir;

const MAX_BYTES: u64 = 64 * 1024;

pub fn log(event: &str, target: &str, foreground: &str, detail: &str) {
    let path = exe_dir().join("dictation.log");
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_BYTES {
            let _ = fs::write(&path, b"");
        }
    }
    let line = format!(
        "{} event={} target={} foreground={} {}\r\n",
        stamp(),
        sanitize(event),
        sanitize(target),
        sanitize(foreground),
        sanitize(detail)
    );
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn foreground_process() -> String {
    unsafe { process_name(GetForegroundWindow()) }
}

pub unsafe fn process_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return "none".into();
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return "unknown".into();
    }
    let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return format!("pid{pid}");
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_FORMAT(0),
        windows::core::PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok || len == 0 {
        return format!("pid{pid}");
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or("unknown")
        .to_string()
}

fn stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

fn sanitize(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '=' | ',') {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::sanitize;

    #[test]
    fn drops_text_and_paths_from_log_fields() {
        assert_eq!(sanitize("notepad.exe"), "notepad.exe");
        assert_eq!(sanitize("Привет мир"), "__________");
        assert_eq!(sanitize("C:\\Users\\name\\file"), "C__Users_name_file");
        assert_eq!(sanitize(&"a".repeat(100)).len(), 80);
    }
}
