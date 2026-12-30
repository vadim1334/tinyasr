use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_SZ,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::RegisterHotKey;
use windows::Win32::UI::Shell::{
    SetCurrentProcessExplicitAppUserModelID, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow,
    DispatchMessageW, FindWindowW, GetCursorPos, GetForegroundWindow, GetMessageW, LoadImageW,
    LoadCursorW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW,
    GetWindowLongPtrW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, EVENT_SYSTEM_FOREGROUND,
    GWL_EXSTYLE, ICON_BIG, ICON_SMALL, IDC_ARROW, IMAGE_ICON, LR_DEFAULTCOLOR, MB_ICONERROR,
    MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SC_MAXIMIZE,
    SC_RESTORE, SIZE_MINIMIZED, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWMINNOACTIVE, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_ACTIVATE, WM_APP, WM_COMMAND, WM_DESTROY,
    WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP, WM_SIZE, WM_SYSCOMMAND, WM_TIMER, WNDCLASSW,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MINIMIZE, WS_OVERLAPPEDWINDOW,
};

use crate::asr::Engine;
use crate::audio::Recorder;
use crate::chime::{play, Chime};
use crate::config::{config_path, Config};
use crate::diag;
use crate::hotkey::parse_hotkey;
use crate::insert::{self, Target};
use crate::overlay::{self, Mode};

const WM_TRAY: u32 = WM_APP + 1;
const WM_ASR_DONE: u32 = WM_APP + 2;
const WM_ASR_FAIL: u32 = WM_APP + 3;
pub const WM_SHOW_WIDGET: u32 = WM_APP + 4;
const HOTKEY_ID: i32 = 1;
const TIMER_CAP: usize = 1;
const TIMER_MIC: usize = 2;
const ID_LANG_RU: usize = 1001;
const ID_LANG_EN: usize = 1002;
const ID_AUTOSTART: usize = 1003;
const ID_SETTINGS: usize = 1004;
const ID_EXIT: usize = 1005;
const ID_SHOW: usize = 1006;
const ID_TASKBAR: usize = 1007;
const ID_TRAY: usize = 1008;

static RECORDING: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
static JOB: AtomicU64 = AtomicU64::new(1);
static TRAY_IDLE: AtomicIsize = AtomicIsize::new(0);
static TRAY_REC: AtomicIsize = AtomicIsize::new(0);
static TRAY_PROC: AtomicIsize = AtomicIsize::new(0);
static MENU_OPEN: AtomicBool = AtomicBool::new(false);

struct App {
    hwnd: HWND,
    overlay: HWND,
    cfg: Config,
    engine: Arc<Engine>,
    recorder: Option<Recorder>,
    last_text: Arc<Mutex<Option<(u64, Result<String, String>)>>>,
    target: Option<Target>,
    pending_copy: Option<String>,
    started_by_hotkey: bool,
    hide_after: bool,
    discard: bool,
    hook: HWINEVENTHOOK,
}

thread_local! {
    static APP: RefCell<Option<App>> = RefCell::new(None);
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|slot| slot.borrow_mut().as_mut().map(f))
}

pub fn request_show_existing() -> bool {
    unsafe {
        for _ in 0..20 {
            if let Ok(hwnd) = FindWindowW(w!("TinyDictationWnd"), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(hwnd, WM_SHOW_WIDGET, WPARAM(0), LPARAM(0));
                    return true;
                }
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }
}

pub fn run(cfg: Config, engine: Engine) -> Result<(), String> {
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("TinyASR.Dictation"));
        insert::remember_foreground(GetForegroundWindow());

        let instance = GetModuleHandleW(None).map_err(|_| "Не удалось получить модуль.".to_string())?;
        let icon = load_app_icon(instance.into());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("TinyDictationWnd"),
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class);
        overlay::init();
        overlay::set_saved_pos(cfg.overlay_x, cfg.overlay_y);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("TinyDictationWnd"),
            w!("Диктовка"),
            WS_OVERLAPPEDWINDOW | WS_MINIMIZE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            420,
            240,
            None,
            None,
            instance,
            None,
        )
        .map_err(|_| "Не удалось создать окно программы.".to_string())?;
        if !icon.0.is_null() {
            let _ = SendMessageW(hwnd, WM_SETICON_MSG, WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
        }
        let small = load_app_icon_sized(
            instance.into(),
            windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CXSMICON,
            )
            .max(16),
        );
        if !small.0.is_null() {
            let _ = SendMessageW(hwnd, WM_SETICON_MSG, WPARAM(ICON_SMALL as usize), LPARAM(small.0 as isize));
        }
        let _ = ShowWindow(hwnd, SW_HIDE);

        let overlay = overlay::create(instance.into(), hwnd);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );

        APP.with(|slot| {
            *slot.borrow_mut() = Some(App {
                hwnd,
                overlay,
                cfg: cfg.clone(),
                engine: Arc::new(engine),
                recorder: None,
                last_text: Arc::new(Mutex::new(None)),
                target: insert::capture_target(),
                pending_copy: None,
                started_by_hotkey: false,
                hide_after: false,
                discard: false,
                hook,
            });
        });

        apply_taskbar(hwnd, cfg.taskbar);
        if cfg.tray {
            add_tray(hwnd)?;
        }
        let hk = parse_hotkey(&cfg.hotkey).map_err(|e| e)?;
        RegisterHotKey(hwnd, HOTKEY_ID, hk.modifiers, hk.vk).map_err(|_| {
            format!(
                "Не удалось назначить горячую клавишу {}. Измените её в файле dictation.ini.",
                cfg.hotkey
            )
        })?;

        show_idle();
        diag::log(
            "launch",
            &target_name(),
            &diag::foreground_process(),
            "widget=idle",
        );

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(hook) = with_app(|app| app.hook) {
            if !hook.is_invalid() {
                let _ = UnhookWinEvent(hook);
            }
        }
        remove_tray(hwnd);
        destroy_tray_icons();
        Ok(())
    }
}

const WM_SETICON_MSG: u32 = 0x0080;

unsafe fn load_app_icon(instance: windows::Win32::Foundation::HINSTANCE) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    let side = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
        windows::Win32::UI::WindowsAndMessaging::SM_CXICON,
    )
    .max(32);
    load_app_icon_sized(instance, side)
}

unsafe fn load_app_icon_sized(
    instance: windows::Win32::Foundation::HINSTANCE,
    side: i32,
) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    let handle = LoadImageW(
        instance,
        PCWSTR(1usize as *const u16),
        IMAGE_ICON,
        side,
        side,
        LR_DEFAULTCOLOR,
    )
    .unwrap_or_default();
    windows::Win32::UI::WindowsAndMessaging::HICON(handle.0)
}

unsafe extern "system" fn foreground_hook(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    insert::remember_foreground(hwnd);
}

unsafe fn add_tray(hwnd: HWND) -> Result<(), String> {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: tray_icon(false, false),
        ..Default::default()
    };
    write_tip(&mut nid, "Диктовка");
    if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
        return Err("Не удалось поместить значок в область уведомлений.".into());
    }
    Ok(())
}

unsafe fn update_tray(hwnd: HWND, recording: bool, processing: bool, tip: &str) {
    if !with_app(|app| app.cfg.tray).unwrap_or(false) {
        return;
    }
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: tray_icon(recording, processing),
        ..Default::default()
    };
    write_tip(&mut nid, tip);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
}

unsafe fn remove_tray(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
}

fn write_tip(nid: &mut NOTIFYICONDATAW, tip: &str) {
    let wide: Vec<u16> = tip.encode_utf16().chain(std::iter::once(0)).collect();
    let n = wide.len().min(nid.szTip.len());
    nid.szTip[..n].copy_from_slice(&wide[..n]);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            insert::mask_alt_menu();
            diag::log("hotkey", &target_name(), &diag::foreground_process(), "toggle");
            toggle_record(true);
            LRESULT(0)
        }
        WM_SHOW_WIDGET => {
            show_widget();
            LRESULT(0)
        }
        overlay::WM_OVERLAY_MENU => {
            show_menu(hwnd);
            LRESULT(0)
        }
        overlay::WM_OVERLAY_START => {
            start_from_widget();
            LRESULT(0)
        }
        overlay::WM_OVERLAY_STOP => {
            if RECORDING.load(Ordering::SeqCst) {
                diag::log("stop", &target_name(), &diag::foreground_process(), "widget");
                stop_record();
            }
            LRESULT(0)
        }
        overlay::WM_OVERLAY_CANCEL => {
            cancel_dictation();
            LRESULT(0)
        }
        overlay::WM_OVERLAY_CLOSE => {
            hide_widget();
            LRESULT(0)
        }
        overlay::WM_OVERLAY_COPY => {
            copy_pending();
            LRESULT(0)
        }
        overlay::WM_OVERLAY_MOVED => {
            save_overlay_pos();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_CAP && RECORDING.load(Ordering::SeqCst) {
                diag::log("stop", &target_name(), &diag::foreground_process(), "timer");
                stop_record();
            } else if wparam.0 == TIMER_MIC {
                poll_mic_error();
            }
            LRESULT(0)
        }
        WM_TRAY => {
            let ev = lparam.0 as u32;
            if ev == WM_LBUTTONUP {
                toggle_widget();
            } else if ev == WM_RBUTTONUP {
                show_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            handle_command(wparam.0 & 0xFFFF);
            LRESULT(0)
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_RESTORE || cmd == SC_MAXIMIZE {
                show_widget();
                restore_foreign_focus();
                if with_app(|app| app.cfg.taskbar).unwrap_or(false) {
                    let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
                } else {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            if with_app(|app| app.cfg.taskbar).unwrap_or(false) && wparam.0 as u32 != SIZE_MINIMIZED {
                let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if wparam.0 & 0xFFFF != 0 && !MENU_OPEN.load(Ordering::SeqCst) {
                restore_foreign_focus();
            }
            LRESULT(0)
        }
        WM_ASR_DONE => {
            finish_asr(wparam.0 as u64, true);
            LRESULT(0)
        }
        WM_ASR_FAIL => {
            finish_asr(wparam.0 as u64, false);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let language = with_app(|app| app.cfg.language.clone()).unwrap_or_else(|| "ru".into());
    let menu = CreatePopupMenu().unwrap_or_default();
    let ru_flag = if language == "ru" { MF_CHECKED } else { MF_UNCHECKED };
    let en_flag = if language == "en" { MF_CHECKED } else { MF_UNCHECKED };
    let auto_flag = if autostart_enabled() { MF_CHECKED } else { MF_UNCHECKED };
    let taskbar_flag = if with_app(|app| app.cfg.taskbar).unwrap_or(false) {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let tray_flag = if with_app(|app| app.cfg.tray).unwrap_or(false) {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let _ = AppendMenuW(menu, MF_STRING, ID_SHOW, w!("Показать"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING | ru_flag, ID_LANG_RU, w!("Русский"));
    let _ = AppendMenuW(menu, MF_STRING | en_flag, ID_LANG_EN, w!("English"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING | auto_flag, ID_AUTOSTART, w!("Автозапуск"));
    let _ = AppendMenuW(menu, MF_STRING | taskbar_flag, ID_TASKBAR, w!("Кнопка на панели задач"));
    let _ = AppendMenuW(menu, MF_STRING | tray_flag, ID_TRAY, w!("Значок в трее"));
    let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("Открыть настройки"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("Выход"));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    MENU_OPEN.store(true, Ordering::SeqCst);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = DestroyMenu(menu);
    MENU_OPEN.store(false, Ordering::SeqCst);
    restore_foreign_focus();
}

unsafe fn handle_command(id: usize) {
    match id {
        ID_SHOW => show_widget(),
        ID_TASKBAR => toggle_taskbar(),
        ID_TRAY => toggle_tray(),
        ID_LANG_RU => {
            with_app(|app| {
                app.cfg.language = "ru".into();
                let _ = app.cfg.save(&config_path());
            });
        }
        ID_LANG_EN => {
            with_app(|app| {
                app.cfg.language = "en".into();
                let _ = app.cfg.save(&config_path());
            });
        }
        ID_AUTOSTART => {
            let enable = !autostart_enabled();
            if let Err(e) = set_autostart(enable) {
                message(&e, true);
            }
        }
        ID_SETTINGS => {
            let path = config_path();
            let _ = std::process::Command::new(notepad_path()).arg(path).spawn();
        }
        ID_EXIT => {
            if let Some(hwnd) = with_app(|app| app.hwnd) {
                let _ = DestroyWindow(hwnd);
            }
        }
        _ => {}
    }
}

unsafe fn toggle_record(from_hotkey: bool) {
    if BUSY.load(Ordering::SeqCst) {
        return;
    }
    if RECORDING.load(Ordering::SeqCst) {
        stop_record();
    } else {
        start_record(from_hotkey);
    }
}

unsafe fn start_from_widget() {
    if BUSY.load(Ordering::SeqCst) || RECORDING.load(Ordering::SeqCst) {
        return;
    }
    start_record(false);
}

unsafe fn start_record(from_hotkey: bool) {
    let Some((max_seconds, overlay_on, beep_on, hwnd, overlay, visible)) = with_app(|app| {
        (
            app.cfg.max_seconds,
            app.cfg.overlay,
            app.cfg.beep,
            app.hwnd,
            app.overlay,
            overlay::is_visible(),
        )
    }) else {
        return;
    };
    let target = insert::capture_target();
    let job = next_job();
    with_app(|app| {
        app.target = target;
        app.pending_copy = None;
        app.started_by_hotkey = from_hotkey;
        app.hide_after = from_hotkey && !visible;
        app.discard = false;
        *app.last_text.lock().unwrap() = None;
        let _ = job;
    });
    diag::log(
        if from_hotkey { "start_hotkey" } else { "start_widget" },
        &target_name(),
        &diag::foreground_process(),
        if target.is_some() { "target=ok" } else { "target=none" },
    );
    match Recorder::start(max_seconds) {
        Ok(rec) => {
            with_app(|app| app.recorder = Some(rec));
            RECORDING.store(true, Ordering::SeqCst);
            update_tray(hwnd, true, false, "Диктовка: идёт запись");
            if overlay_on || !from_hotkey || visible {
                overlay::show(overlay, Mode::Recording, false);
            }
            if beep_on {
                play(Chime::Start);
            }
            let _ = SetTimer(hwnd, TIMER_CAP, max_seconds * 1000, None);
            let _ = SetTimer(hwnd, TIMER_MIC, 300, None);
        }
        Err(e) => {
            diag::log("mic_error", &target_name(), &diag::foreground_process(), "start_failed");
            message(&e, true);
        }
    }
}

unsafe fn stop_record() {
    if !RECORDING.load(Ordering::SeqCst) {
        return;
    }
    let Some((hwnd, overlay, overlay_on, beep_on, rec, engine, lang, slot)) = with_app(|app| {
        (
            app.hwnd,
            app.overlay,
            app.cfg.overlay,
            app.cfg.beep,
            app.recorder.take(),
            app.engine.clone(),
            app.cfg.language.clone(),
            app.last_text.clone(),
        )
    }) else {
        return;
    };
    RECORDING.store(false, Ordering::SeqCst);
    let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_CAP);
    let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_MIC);
    let Some(rec) = rec else {
        if !BUSY.load(Ordering::SeqCst) {
            update_tray(hwnd, false, false, "Диктовка");
            if overlay::is_visible() {
                show_idle();
            }
        }
        return;
    };
    if overlay_on || overlay::is_visible() {
        overlay::show(overlay, Mode::Processing, false);
    }
    update_tray(hwnd, false, true, "Диктовка: распознавание…");
    if beep_on {
        play(Chime::Stop);
    }
    BUSY.store(true, Ordering::SeqCst);
    let job = current_job();
    let hwnd_bits = hwnd.0 as isize;
    thread::spawn(move || {
        let result = rec.stop().and_then(|pcm| engine.transcribe(&pcm, &lang));
        let ok = result.is_ok();
        {
            let mut slot = slot.lock().unwrap();
            if job == current_job() {
                *slot = Some((job, result));
            }
        }
        let hwnd = HWND(hwnd_bits as *mut _);
        let _ = PostMessageW(
            hwnd,
            if ok { WM_ASR_DONE } else { WM_ASR_FAIL },
            WPARAM(job as usize),
            LPARAM(0),
        );
    });
}

unsafe fn cancel_dictation() {
    diag::log("cancel", &target_name(), &diag::foreground_process(), "no_insert");
    next_job();
    with_app(|app| {
        app.discard = true;
        *app.last_text.lock().unwrap() = None;
    });
    if RECORDING.load(Ordering::SeqCst) {
        let rec = with_app(|app| app.recorder.take()).flatten();
        RECORDING.store(false, Ordering::SeqCst);
        if let Some(hwnd) = with_app(|app| app.hwnd) {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_CAP);
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_MIC);
            update_tray(hwnd, false, false, "Диктовка");
        }
        if let Some(rec) = rec {
            thread::spawn(move || {
                let _ = rec.stop();
            });
        }
    }
    BUSY.store(false, Ordering::SeqCst);
    settle_widget();
}

unsafe fn finish_asr(job: u64, ok: bool) {
    if !asr_result_is_current(job, current_job()) {
        return;
    }
    let Some((hwnd, slot, discard, target, hide_after)) = with_app(|app| {
        (
            app.hwnd,
            app.last_text.clone(),
            app.discard,
            app.target,
            app.hide_after,
        )
    }) else {
        return;
    };
    BUSY.store(false, Ordering::SeqCst);
    update_tray(hwnd, false, false, "Диктовка");
    let result = slot.lock().unwrap().take().and_then(|(done, result)| {
        if done == job {
            Some(result)
        } else {
            None
        }
    });
    if discard {
        settle_widget();
        return;
    }
    match result {
        Some(Ok(text)) if !text.is_empty() => deliver_text(&text, target, hide_after),
        Some(Ok(_)) => {
            diag::log("insert", &target_name(), &diag::foreground_process(), "empty");
            settle_widget();
        }
        Some(Err(e)) => {
            diag::log("asr", &target_name(), &diag::foreground_process(), "fail");
            settle_widget();
            message(&e, true);
        }
        None if !ok => {
            diag::log("asr", &target_name(), &diag::foreground_process(), "fail");
            settle_widget();
            message("Не удалось распознать речь.", true);
        }
        None => settle_widget(),
    }
}

fn next_job() -> u64 {
    JOB.fetch_add(1, Ordering::SeqCst) + 1
}

fn current_job() -> u64 {
    JOB.load(Ordering::SeqCst)
}

pub(crate) fn asr_result_is_current(posted: u64, current: u64) -> bool {
    posted != 0 && posted == current
}

unsafe fn tray_icon(recording: bool, processing: bool) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    let slot = if recording {
        &TRAY_REC
    } else if processing {
        &TRAY_PROC
    } else {
        &TRAY_IDLE
    };
    let bits = slot.load(Ordering::SeqCst);
    if bits != 0 {
        return windows::Win32::UI::WindowsAndMessaging::HICON(bits as *mut _);
    }
    let icon = overlay::make_tray_icon(recording, processing);
    slot.store(icon.0 as isize, Ordering::SeqCst);
    icon
}

unsafe fn destroy_tray_icons() {
    for slot in [&TRAY_IDLE, &TRAY_REC, &TRAY_PROC] {
        let bits = slot.swap(0, Ordering::SeqCst);
        if bits != 0 {
            let _ = DestroyIcon(windows::Win32::UI::WindowsAndMessaging::HICON(bits as *mut _));
        }
    }
}

pub(crate) fn autostart_command(exe: &str) -> String {
    format!("\"{}\"", exe.replace('"', ""))
}

fn notepad_path() -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    std::path::PathBuf::from(root).join("System32").join("notepad.exe")
}

unsafe fn poll_mic_error() {
    if !RECORDING.load(Ordering::SeqCst) {
        return;
    }
    let err = with_app(|app| app.recorder.as_ref().and_then(|rec| rec.error_message())).flatten();
    if let Some(err) = err {
        diag::log("mic_error", &target_name(), &diag::foreground_process(), "late");
        cancel_dictation();
        message(&err, true);
    }
}

unsafe fn deliver_text(text: &str, target: Option<Target>, hide_after: bool) {
    let target_proc = target
        .map(|t| unsafe { diag::process_name(t.root_hwnd()) })
        .unwrap_or_else(|| "none".into());
    let fg = diag::foreground_process();
    let can_insert = target.filter(|t| insert::target_alive(*t));
    if let Some(target) = can_insert {
        match insert::insert_text(text, target) {
            Ok(()) => {
                diag::log("insert", &target_proc, &fg, "ok");
                if hide_after {
                    hide_widget();
                } else {
                    show_idle();
                }
                return;
            }
            Err(_) => {
                diag::log("insert", &target_proc, &fg, "fail_keep_copy");
            }
        }
    } else {
        diag::log("insert", &target_proc, &fg, "no_target_keep_copy");
    }
    with_app(|app| app.pending_copy = Some(text.to_string()));
    if let Some(overlay) = with_app(|app| app.overlay) {
        overlay::set_result_text(text);
        overlay::show(overlay, Mode::Result, false);
    }
}

unsafe fn copy_pending() {
    let text = with_app(|app| app.pending_copy.clone()).flatten();
    let Some(text) = text else { return };
    match insert::copy_text(&text) {
        Ok(()) => {
            diag::log("copy", &target_name(), &diag::foreground_process(), "ok");
            with_app(|app| app.pending_copy = None);
            show_idle();
        }
        Err(e) => {
            diag::log("copy", &target_name(), &diag::foreground_process(), "fail");
            message(&e, true);
        }
    }
}

unsafe fn toggle_widget() {
    if overlay::is_visible() {
        if let Some(overlay) = with_app(|app| app.overlay) {
            overlay::hide(overlay);
        }
    } else {
        show_widget();
    }
}

unsafe fn show_widget() {
    if RECORDING.load(Ordering::SeqCst) {
        if let Some(overlay) = with_app(|app| app.overlay) {
            overlay::show(overlay, Mode::Recording, false);
        }
        return;
    }
    if BUSY.load(Ordering::SeqCst) {
        if let Some(overlay) = with_app(|app| app.overlay) {
            overlay::show(overlay, Mode::Processing, false);
        }
        return;
    }
    show_idle();
}

unsafe fn toggle_taskbar() {
    let Some(hwnd) = with_app(|app| {
        app.cfg.taskbar = !app.cfg.taskbar;
        let _ = app.cfg.save(&config_path());
        (app.hwnd, app.cfg.taskbar)
    })
    .map(|(hwnd, taskbar)| {
        apply_taskbar(hwnd, taskbar);
        hwnd
    }) else {
        return;
    };
    let _ = hwnd;
}

unsafe fn toggle_tray() {
    let Some((hwnd, tray)) = with_app(|app| {
        app.cfg.tray = !app.cfg.tray;
        let _ = app.cfg.save(&config_path());
        (app.hwnd, app.cfg.tray)
    }) else {
        return;
    };
    if tray {
        let _ = add_tray(hwnd);
    } else {
        remove_tray(hwnd);
    }
}

unsafe fn apply_taskbar(hwnd: HWND, enabled: bool) {
    let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if enabled {
        ex |= WS_EX_APPWINDOW.0;
        ex &= !WS_EX_TOOLWINDOW.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
    } else {
        let _ = ShowWindow(hwnd, SW_HIDE);
        ex &= !WS_EX_APPWINDOW.0;
        ex |= WS_EX_TOOLWINDOW.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

unsafe fn show_idle() {
    if RECORDING.load(Ordering::SeqCst) || BUSY.load(Ordering::SeqCst) {
        return;
    }
    if with_app(|app| app.pending_copy.is_some()).unwrap_or(false) {
        if let Some((overlay, text)) = with_app(|app| (app.overlay, app.pending_copy.clone())) {
            if let Some(text) = text {
                overlay::set_result_text(&text);
                overlay::show(overlay, Mode::Result, false);
                return;
            }
        }
    }
    if let Some(overlay) = with_app(|app| app.overlay) {
        overlay::show(overlay, Mode::Idle, false);
    }
}

unsafe fn hide_widget() {
    if RECORDING.load(Ordering::SeqCst) || BUSY.load(Ordering::SeqCst) {
        cancel_dictation();
    }
    if let Some(overlay) = with_app(|app| app.overlay) {
        overlay::hide(overlay);
    }
}

unsafe fn settle_widget() {
    let hide_after = with_app(|app| app.hide_after).unwrap_or(false);
    if hide_after {
        hide_widget();
    } else {
        show_idle();
    }
}

unsafe fn restore_foreign_focus() {
    if let Some(target) = insert::capture_target() {
        let _ = SetForegroundWindow(target.root_hwnd());
    }
}

unsafe fn save_overlay_pos() {
    let Some((hwnd, overlay)) = with_app(|app| (app.hwnd, app.overlay)) else {
        return;
    };
    let _ = hwnd;
    if let Some((x, y)) = overlay::current_pos(overlay) {
        with_app(|app| {
            app.cfg.overlay_x = Some(x);
            app.cfg.overlay_y = Some(y);
            let _ = app.cfg.save(&config_path());
        });
    }
}

fn target_name() -> String {
    with_app(|app| app.target)
        .flatten()
        .map(|t| unsafe { diag::process_name(t.root_hwnd()) })
        .unwrap_or_else(|| "none".into())
}

pub fn message(text: &str, error: bool) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(wide.as_ptr()),
            w!("Диктовка"),
            MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION },
        );
    }
}

fn autostart_enabled() -> bool {
    unsafe {
        let mut key = Default::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            windows::Win32::System::Registry::KEY_QUERY_VALUE,
            &mut key,
        )
        .is_err()
        {
            return false;
        }
        let mut buf = [0u8; 1024];
        let mut len = buf.len() as u32;
        let mut ty = REG_SZ;
        let ok = windows::Win32::System::Registry::RegQueryValueExW(
            key,
            w!("TinyDictation"),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
        .is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}

fn set_autostart(enable: bool) -> Result<(), String> {
    unsafe {
        let mut key = Default::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
        .ok()
        .map_err(|_| "Не удалось изменить автозапуск.".to_string())?;
        let result = if enable {
            let exe = std::env::current_exe().map_err(|_| "Не найден путь программы.".to_string())?;
            let command = autostart_command(&exe.to_string_lossy());
            let mut wide: Vec<u16> = command.encode_utf16().collect();
            wide.push(0);
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(key, w!("TinyDictation"), 0, REG_SZ, Some(bytes))
                .ok()
                .map_err(|_| "Не удалось включить автозапуск.".to_string())
        } else {
            let _ = RegDeleteValueW(key, w!("TinyDictation"));
            Ok(())
        };
        let _ = RegCloseKey(key);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_recognition_is_rejected() {
        assert!(asr_result_is_current(4, 4));
        assert!(!asr_result_is_current(3, 4));
        assert!(!asr_result_is_current(0, 0));
    }

    #[test]
    fn autostart_path_is_quoted() {
        assert_eq!(
            autostart_command(r"C:\Program Files\Dictation\dictation.exe"),
            r#""C:\Program Files\Dictation\dictation.exe""#
        );
    }

    #[test]
    fn notepad_comes_from_system32() {
        let path = notepad_path();
        assert!(path.ends_with(r"System32\notepad.exe"));
        assert!(path.is_absolute());
    }
}
