use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GetDC,
    GetTextExtentPoint32W, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, FF_DONTCARE, FW_NORMAL, HDC, OUT_DEFAULT_PRECIS,
};
use windows::Win32::Graphics::GdiPlus::{
    GdipCreateFont, GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreateSolidFill,
    GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
    GdipDeleteGraphics, GdipDeleteStringFormat, GdipDrawString, GdipSetSmoothingMode,
    GdipSetStringFormatAlign, GdipSetStringFormatLineAlign, GdipSetTextRenderingHint, GdiplusStartup,
    GdiplusStartupInput, FontStyleRegular, GpBrush, GpFont, GpFontFamily, GpGraphics, GpSolidFill,
    GpStringFormat, RectF, SmoothingModeAntiAlias, StringAlignmentCenter,
    TextRenderingHintAntiAliasGridFit, UnitPixel,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, GetSystemMetrics, GetWindowRect, KillTimer,
    LoadCursorW, PostMessageW, RegisterClassW, SetTimer, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HTCLIENT, HWND_TOPMOST, IDC_HAND, IDC_SIZEALL,
    MA_NOACTIVATE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_DPICHANGED, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WM_OVERLAY_STOP: u32 = 0x8000 + 10;
pub const WM_OVERLAY_CANCEL: u32 = 0x8000 + 11;
pub const WM_OVERLAY_MOVED: u32 = 0x8000 + 12;
pub const WM_OVERLAY_START: u32 = 0x8000 + 13;
pub const WM_OVERLAY_CLOSE: u32 = 0x8000 + 14;
pub const WM_OVERLAY_COPY: u32 = 0x8000 + 15;
pub const WM_OVERLAY_MENU: u32 = 0x8000 + 16;

const TIMER_ANIM: usize = 21;
const HTTRANSPARENT: isize = -1;
const LOGO_PNG: &[u8] = include_bytes!("../assets/badge.png");

static LEVEL_BITS: AtomicU32 = AtomicU32::new(0);
static SAVED_X: AtomicI32 = AtomicI32::new(i32::MIN);
static SAVED_Y: AtomicI32 = AtomicI32::new(i32::MIN);
static HOST_BITS: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Hidden,
    Idle,
    Recording,
    Processing,
    Result,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    None,
    Drag,
    Start,
    Stop,
    Copy,
    Cancel,
}

struct Layout {
    width: i32,
    height: i32,
    scale: f32,
    pill_x: f32,
    pill_y: f32,
    pill_w: f32,
    pill_h: f32,
    cy: f32,
    logo: f32,
    logo_x: f32,
    label_x: f32,
    label_w: f32,
    bars_x: f32,
    bars_w: f32,
    stop_x: f32,
    stop_w: f32,
    stop_h: f32,
    cancel_x: f32,
    cancel_r: f32,
}

struct OverlayUi {
    mode: Mode,
    started: Instant,
    preview: bool,
    dragging: bool,
    drag_dx: i32,
    drag_dy: i32,
    hover: Hit,
    host: HWND,
    result: String,
}

thread_local! {
    static UI: std::cell::RefCell<OverlayUi> = std::cell::RefCell::new(OverlayUi {
        mode: Mode::Hidden,
        started: Instant::now(),
        preview: false,
        dragging: false,
        drag_dx: 0,
        drag_dy: 0,
        hover: Hit::None,
        host: HWND::default(),
        result: String::new(),
    });
}

static mut GDIPLUS: usize = 0;
static LOGO: OnceLock<(Vec<u8>, u32, u32)> = OnceLock::new();

pub fn set_level(level: f32) {
    LEVEL_BITS.store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn level() -> f32 {
    f32::from_bits(LEVEL_BITS.load(Ordering::Relaxed))
}

pub fn set_saved_pos(x: Option<i32>, y: Option<i32>) {
    SAVED_X.store(x.unwrap_or(i32::MIN), Ordering::Relaxed);
    SAVED_Y.store(y.unwrap_or(i32::MIN), Ordering::Relaxed);
}

pub fn set_result_text(text: &str) {
    UI.with(|ui| ui.borrow_mut().result = text.to_string());
}

pub fn is_visible() -> bool {
    UI.with(|ui| ui.borrow().mode != Mode::Hidden)
}

pub fn saved_pos() -> Option<(i32, i32)> {
    let x = SAVED_X.load(Ordering::Relaxed);
    let y = SAVED_Y.load(Ordering::Relaxed);
    if x == i32::MIN || y == i32::MIN {
        None
    } else {
        Some((x, y))
    }
}

pub unsafe fn init() {
    if GDIPLUS == 0 {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let mut token = 0usize;
        let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());
        GDIPLUS = token;
    }
    let _ = logo_rgba();
}

pub unsafe fn create(instance: windows::Win32::Foundation::HINSTANCE, host: HWND) -> HWND {
    init();
    UI.with(|ui| ui.borrow_mut().host = host);
    HOST_BITS.store(host.0 as i32, Ordering::Relaxed);
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(overlay_proc),
        hInstance: instance,
        lpszClassName: w!("TinyDictationOverlay"),
        hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
        ..Default::default()
    };
    RegisterClassW(&class);
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        w!("TinyDictationOverlay"),
        w!("Диктовка"),
        WS_POPUP,
        0,
        0,
        10,
        10,
        None,
        None,
        instance,
        None,
    )
    .unwrap_or_default()
}

pub unsafe fn show(hwnd: HWND, mode: Mode, preview: bool) {
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.mode = mode;
        ui.started = Instant::now();
        ui.preview = preview;
        ui.dragging = false;
        ui.hover = Hit::None;
    });
    if preview && mode == Mode::Recording {
        set_level(0.62);
    }
    if preview && mode == Mode::Result {
        set_result_text("Текст готов");
    }
    place(hwnd);
    paint(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    if mode == Mode::Recording || mode == Mode::Processing {
        let _ = SetTimer(hwnd, TIMER_ANIM, 33, None);
    } else {
        let _ = KillTimer(hwnd, TIMER_ANIM);
    }
}

pub unsafe fn hide(hwnd: HWND) {
    UI.with(|ui| {
        let mut ui = ui.borrow_mut();
        ui.mode = Mode::Hidden;
        ui.dragging = false;
    });
    let _ = KillTimer(hwnd, TIMER_ANIM);
    let _ = ShowWindow(hwnd, SW_HIDE);
    set_level(0.0);
}

pub unsafe fn current_pos(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err() {
        return None;
    }
    Some((rc.left, rc.top))
}

pub unsafe fn make_tray_icon(recording: bool, processing: bool) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    let size = 32i32;
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    blit_logo(&mut pixels, size, size, 1.0, 1.0, 30.0);
    if recording || processing {
        let (r, g, b) = if recording {
            (232.0, 72.0, 72.0)
        } else {
            (96.0, 165.0, 250.0)
        };
        fill_circle(&mut pixels, size, size, 25.5, 25.5, 5.2, r, g, b, 1.0);
        fill_circle(&mut pixels, size, size, 25.5, 25.5, 5.2, 255.0, 255.0, 255.0, 0.0);
    }
    icon_from_bgra(&pixels, size)
}

unsafe fn icon_from_bgra(pixels: &[u8], size: i32) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    use windows::Win32::Graphics::Gdi::CreateBitmap;
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    let color = CreateBitmap(size, size, 1, 32, Some(pixels.as_ptr() as *const _));
    let mask_bits = vec![0u8; ((size * size) / 8) as usize];
    let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr() as *const _));
    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = CreateIconIndirect(&info).unwrap_or_default();
    let _ = DeleteObject(color);
    let _ = DeleteObject(mask);
    icon
}

fn logo_rgba() -> &'static (Vec<u8>, u32, u32) {
    LOGO.get_or_init(|| decode_png(LOGO_PNG).unwrap_or_else(|| (vec![0; 4], 1, 1)))
}

fn decode_png(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let w = info.width;
    let h = info.height;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    match info.color_type {
        png::ColorType::Rgba => {
            let n = rgba.len();
            rgba.copy_from_slice(&buf[..n]);
        }
        png::ColorType::Rgb => {
            for i in 0..(w * h) as usize {
                rgba[i * 4] = buf[i * 3];
                rgba[i * 4 + 1] = buf[i * 3 + 1];
                rgba[i * 4 + 2] = buf[i * 3 + 2];
                rgba[i * 4 + 3] = 255;
            }
        }
        _ => return None,
    }
    Some((rgba, w, h))
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam.0 == TIMER_ANIM {
                UI.with(|ui| {
                    let ui = ui.borrow();
                    if ui.preview && ui.mode == Mode::Recording {
                        let t = ui.started.elapsed().as_secs_f32();
                        set_level(0.28 + 0.42 * (0.5 + 0.5 * (t * 6.0).sin()));
                    }
                });
                paint(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => {
            let x = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rc);
            if hit_at(hwnd, x - rc.left, y - rc.top) == Hit::None {
                LRESULT(HTTRANSPARENT)
            } else {
                LRESULT(HTCLIENT as isize)
            }
        }
        WM_SETCURSOR => {
            let hover = UI.with(|ui| ui.borrow().hover);
            let cursor = if hover == Hit::Drag {
                IDC_SIZEALL
            } else {
                IDC_HAND
            };
            if let Ok(c) = LoadCursorW(None, cursor) {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(c);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_at(hwnd, x, y);
            UI.with(|ui| ui.borrow_mut().hover = hit);
            if hit == Hit::Drag {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                UI.with(|ui| {
                    let mut ui = ui.borrow_mut();
                    ui.dragging = true;
                    ui.drag_dx = pt.x - rc.left;
                    ui.drag_dy = pt.y - rc.top;
                });
                let _ = SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            let dragging = UI.with(|ui| ui.borrow().dragging);
            if dragging {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let (dx, dy) = UI.with(|ui| {
                    let ui = ui.borrow();
                    (ui.drag_dx, ui.drag_dy)
                });
                move_to(hwnd, pt.x - dx, pt.y - dy);
            } else {
                let hit = hit_at(hwnd, x, y);
                let changed = UI.with(|ui| {
                    let mut ui = ui.borrow_mut();
                    let changed = ui.hover != hit;
                    ui.hover = hit;
                    changed
                });
                if changed {
                    paint(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            let (dragging, preview) = UI.with(|ui| {
                let ui = ui.borrow();
                (ui.dragging, ui.preview)
            });
            if dragging {
                UI.with(|ui| ui.borrow_mut().dragging = false);
                let _ = ReleaseCapture();
                remember_pos(hwnd);
                notify(WM_OVERLAY_MOVED);
            } else if !preview {
                match hit_at(hwnd, x, y) {
                    Hit::Start => notify(WM_OVERLAY_START),
                    Hit::Stop => notify(WM_OVERLAY_STOP),
                    Hit::Copy => notify(WM_OVERLAY_COPY),
                    Hit::Cancel => notify(WM_OVERLAY_CLOSE),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let preview = UI.with(|ui| ui.borrow().preview);
            let x = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
            if !preview && hit_at(hwnd, x, y) != Hit::None {
                notify(WM_OVERLAY_MENU);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            place(hwnd);
            paint(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn notify(msg: u32) {
    let host = UI.with(|ui| ui.borrow().host);
    if !host.0.is_null() {
        unsafe {
            let _ = PostMessageW(host, msg, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe fn remember_pos(hwnd: HWND) {
    if let Some((x, y)) = current_pos(hwnd) {
        set_saved_pos(Some(x), Some(y));
    }
}

unsafe fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = GetDpiForWindow(hwnd);
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

fn mode_label(mode: Mode) -> String {
    match mode {
        Mode::Recording => "Запись".into(),
        Mode::Processing => "Распознавание".into(),
        Mode::Result => {
            let text = UI.with(|ui| ui.borrow().result.clone());
            preview_text(&text)
        }
        _ => String::new(),
    }
}

fn measure_label(text: &str, scale: f32) -> f32 {
    let fallback = text.chars().count() as f32 * 8.0 * scale;
    unsafe {
        let hdc = GetDC(HWND::default());
        if hdc.0.is_null() {
            return fallback;
        }
        let height = -((14.5 * scale).round() as i32).max(1);
        let font = CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        );
        if font.0.is_null() {
            ReleaseDC(HWND::default(), hdc);
            return fallback;
        }
        let previous = SelectObject(hdc, font);
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        let ok = GetTextExtentPoint32W(hdc, &wide, &mut size).as_bool();
        SelectObject(hdc, previous);
        let _ = DeleteObject(font);
        ReleaseDC(HWND::default(), hdc);
        if ok && size.cx > 0 {
            size.cx as f32
        } else {
            fallback
        }
    }
}

fn layout(hwnd_scale: f32, mode: Mode) -> Layout {
    let scale = hwnd_scale;
    let pad = 16.0 * scale;
    let pill_h = 48.0 * scale;
    let logo = 28.0 * scale;
    let stop_h = 30.0 * scale;
    let cancel_r = 14.0 * scale;
    let inner = 12.0 * scale;
    let gap = 10.0 * scale;
    let label = mode_label(mode);
    let label_w = if label.is_empty() {
        0.0
    } else {
        (measure_label(&label, scale) + 2.0 * scale).min(168.0 * scale)
    };
    let bars_w = if mode == Mode::Recording {
        8.0 * scale * 4.0 + 3.2 * scale
    } else {
        0.0
    };
    let spinner = if mode == Mode::Processing { 18.0 * scale } else { 0.0 };
    let action_w = match mode {
        Mode::Idle => 86.0 * scale,
        Mode::Recording => 66.0 * scale,
        Mode::Result => 108.0 * scale,
        _ => 0.0,
    };
    let mut content = inner + logo;
    if spinner > 0.0 {
        content += gap + spinner;
    }
    if label_w > 0.0 {
        content += gap + label_w;
    }
    if bars_w > 0.0 {
        content += gap + bars_w;
    }
    if action_w > 0.0 {
        content += gap + action_w;
    }
    content += gap + cancel_r * 2.0 + inner;
    let pill_w = content;
    let width = (pill_w + pad * 2.0).round() as i32;
    let height = (pill_h + pad * 2.0).round() as i32;
    let pill_x = pad;
    let pill_y = pad;
    let cy = pill_y + pill_h / 2.0;
    let mut x = pill_x + inner;
    let logo_x = x;
    x += logo;
    if spinner > 0.0 {
        x += gap + spinner;
    }
    let label_x = if label_w > 0.0 {
        x += gap;
        let lx = x;
        x += label_w;
        lx
    } else {
        x
    };
    let bars_x = if bars_w > 0.0 {
        x += gap;
        let bx = x;
        x += bars_w;
        bx
    } else {
        0.0
    };
    let stop_x = if action_w > 0.0 {
        x += gap;
        let sx = x;
        x += action_w;
        sx
    } else {
        0.0
    };
    x += gap;
    let cancel_x = x + cancel_r;
    Layout {
        width: width.max(160),
        height: height.max(64),
        scale,
        pill_x,
        pill_y,
        pill_w,
        pill_h,
        cy,
        logo,
        logo_x,
        label_x,
        label_w,
        bars_x,
        bars_w,
        stop_x,
        stop_w: action_w,
        stop_h,
        cancel_x,
        cancel_r,
    }
}

unsafe fn place(hwnd: HWND) {
    let scale = dpi_scale(hwnd);
    let mode = UI.with(|ui| ui.borrow().mode);
    let lay = layout(scale, mode);
    let (x, y) = if let Some((sx, sy)) = saved_pos() {
        clamp_pos(sx, sy, lay.width, lay.height)
    } else if let Some((cx, cy)) = current_pos(hwnd).filter(|_| {
        UI.with(|ui| ui.borrow().dragging)
    }) {
        clamp_pos(cx, cy, lay.width, lay.height)
    } else {
        default_pos(lay.width, lay.height, scale)
    };
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        x,
        y,
        lay.width,
        lay.height,
        SWP_NOACTIVATE,
    );
}

fn default_pos(w: i32, h: i32, scale: f32) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let x = vx + (vw - w) / 2;
        let y = vy + vh - h - (28.0 * scale) as i32;
        clamp_pos(x, y, w, h)
    }
}

fn clamp_pos(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let max_x = vx + (vw - w).max(0);
        let max_y = vy + (vh - h).max(0);
        (x.clamp(vx, max_x), y.clamp(vy, max_y))
    }
}

unsafe fn move_to(hwnd: HWND, x: i32, y: i32) {
    let scale = dpi_scale(hwnd);
    let mode = UI.with(|ui| ui.borrow().mode);
    let lay = layout(scale, mode);
    let (x, y) = clamp_pos(x, y, lay.width, lay.height);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, lay.width, lay.height, SWP_NOACTIVATE);
    paint(hwnd);
}

fn hit_at(hwnd: HWND, x: i32, y: i32) -> Hit {
    let mode = UI.with(|ui| ui.borrow().mode);
    if mode == Mode::Hidden {
        return Hit::None;
    }
    let scale = unsafe { dpi_scale(hwnd) };
    let lay = layout(scale, mode);
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let d = sd_round_rect(px, py, lay.pill_x, lay.pill_y, lay.pill_w, lay.pill_h, lay.pill_h / 2.0);
    if d > 1.0 {
        return Hit::None;
    }
    let cdx = px - lay.cancel_x;
    let cdy = py - lay.cy;
    if cdx * cdx + cdy * cdy <= (lay.cancel_r + 2.0).powi(2) {
        return Hit::Cancel;
    }
    if lay.stop_w > 0.0
        && px >= lay.stop_x
        && px <= lay.stop_x + lay.stop_w
        && (py - lay.cy).abs() <= lay.stop_h / 2.0 + 2.0
    {
        return match mode {
            Mode::Idle => Hit::Start,
            Mode::Recording => Hit::Stop,
            Mode::Result => Hit::Copy,
            _ => Hit::Drag,
        };
    }
    Hit::Drag
}

unsafe fn paint(hwnd: HWND) {
    let mode = UI.with(|ui| ui.borrow().mode);
    if mode == Mode::Hidden {
        return;
    }
    let scale = dpi_scale(hwnd);
    let lay = layout(scale, mode);
    let t = UI.with(|ui| ui.borrow().started.elapsed().as_secs_f32());
    let hover = UI.with(|ui| ui.borrow().hover);
    let level = if mode == Mode::Recording { level() } else { 0.0 };

    let screen = GetDC(HWND::default());
    let mem = CreateCompatibleDC(screen);
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: lay.width,
            biHeight: -lay.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let dib = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
    if dib.is_invalid() || bits.is_null() {
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(HWND::default(), screen);
        return;
    }
    let old = SelectObject(mem, dib);
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (lay.width * lay.height * 4) as usize);
    pixels.fill(0);
    draw_chrome(pixels, &lay, mode, t, level, hover);
    draw_text(mem, &lay, mode);
    premultiply(pixels);

    let src = POINT { x: 0, y: 0 };
    let dst_size = SIZE {
        cx: lay.width,
        cy: lay.height,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let mut rc = RECT::default();
    let _ = GetWindowRect(hwnd, &mut rc);
    let dst = POINT {
        x: rc.left,
        y: rc.top,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        screen,
        Some(&dst),
        Some(&dst_size),
        mem,
        Some(&src),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );

    SelectObject(mem, old);
    let _ = DeleteObject(dib);
    let _ = DeleteDC(mem);
    let _ = ReleaseDC(HWND::default(), screen);
}

fn draw_chrome(pixels: &mut [u8], lay: &Layout, mode: Mode, t: f32, level: f32, hover: Hit) {
    let radius = lay.pill_h / 2.0;
    for y in 0..lay.height {
        for x in 0..lay.width {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let i = ((y * lay.width + x) * 4) as usize;
            let sd = sd_round_rect(px, py + 1.4 * lay.scale, lay.pill_x, lay.pill_y, lay.pill_w, lay.pill_h, radius);
            let shadow = ((11.0 * lay.scale - sd) / (11.0 * lay.scale)).clamp(0.0, 1.0);
            blend(pixels, i, 0.0, 0.0, 0.0, shadow * shadow * 0.30);
            let d = sd_round_rect(px, py, lay.pill_x, lay.pill_y, lay.pill_w, lay.pill_h, radius);
            let cover = (0.8 - d).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            blend(pixels, i, 28.0, 28.0, 30.0, 0.92 * cover);
            let border = (1.2 * lay.scale - d.abs()).clamp(0.0, 1.0) * cover;
            blend(pixels, i, 255.0, 255.0, 255.0, 0.16 * border);
        }
    }

    blit_logo(
        pixels,
        lay.width,
        lay.height,
        lay.logo_x,
        lay.cy - lay.logo / 2.0,
        lay.logo,
    );

    match mode {
        Mode::Idle => {
            let hover_on = hover == Hit::Start;
            fill_round_rect(
                pixels,
                lay.width,
                lay.height,
                lay.stop_x,
                lay.cy - lay.stop_h / 2.0,
                lay.stop_w,
                lay.stop_h,
                lay.stop_h / 2.0,
                if hover_on { 86.0 } else { 64.0 },
                if hover_on { 168.0 } else { 148.0 },
                if hover_on { 255.0 } else { 242.0 },
                0.96,
            );
        }
        Mode::Recording => {
            draw_bars(pixels, lay, t, level);
            let stop_hover = hover == Hit::Stop;
            fill_round_rect(
                pixels,
                lay.width,
                lay.height,
                lay.stop_x,
                lay.cy - lay.stop_h / 2.0,
                lay.stop_w,
                lay.stop_h,
                lay.stop_h / 2.0,
                if stop_hover { 255.0 } else { 232.0 },
                if stop_hover { 92.0 } else { 78.0 },
                if stop_hover { 92.0 } else { 78.0 },
                0.96,
            );
        }
        Mode::Result => {
            let hover_on = hover == Hit::Copy;
            fill_round_rect(
                pixels,
                lay.width,
                lay.height,
                lay.stop_x,
                lay.cy - lay.stop_h / 2.0,
                lay.stop_w,
                lay.stop_h,
                lay.stop_h / 2.0,
                if hover_on { 86.0 } else { 64.0 },
                if hover_on { 168.0 } else { 148.0 },
                if hover_on { 255.0 } else { 242.0 },
                0.96,
            );
        }
        Mode::Processing => draw_spinner(pixels, lay, t),
        Mode::Hidden => {}
    }

    let cancel_hover = hover == Hit::Cancel;
    fill_circle(
        pixels,
        lay.width,
        lay.height,
        lay.cancel_x,
        lay.cy,
        lay.cancel_r,
        255.0,
        255.0,
        255.0,
        if cancel_hover { 0.22 } else { 0.12 },
    );
    draw_x(pixels, lay);
}

fn draw_bars(pixels: &mut [u8], lay: &Layout, t: f32, level: f32) {
    let bars = 5;
    let step = 8.0 * lay.scale;
    let bar_w = 3.2 * lay.scale;
    let group_w = step * (bars - 1) as f32 + bar_w;
    let origin = lay.bars_x + (lay.bars_w - group_w).max(0.0) / 2.0;
    for i in 0..bars {
        let phase = t * 7.0 + i as f32 * 0.7;
        let wobble = 0.55 + 0.45 * (0.5 + 0.5 * phase.sin());
        let h = (7.0 + 14.0 * level * wobble) * lay.scale;
        let x = origin + i as f32 * step;
        fill_round_rect(
            pixels,
            lay.width,
            lay.height,
            x,
            lay.cy - h / 2.0,
            bar_w,
            h,
            bar_w / 2.0,
            255.0,
            255.0,
            255.0,
            0.55 + 0.4 * level,
        );
    }
}

fn draw_spinner(pixels: &mut [u8], lay: &Layout, t: f32) {
    let cx = lay.logo_x + lay.logo + 10.0 * lay.scale + 9.0 * lay.scale;
    for i in 0..8 {
        let a = t * 5.2 + i as f32 * std::f32::consts::TAU / 8.0;
        let px = cx + a.cos() * 6.4 * lay.scale;
        let py = lay.cy + a.sin() * 6.4 * lay.scale;
        let fade = 0.25 + 0.75 * (i as f32 / 7.0);
        fill_circle(pixels, lay.width, lay.height, px, py, 1.6 * lay.scale, 120.0, 186.0, 255.0, fade);
    }
}

fn draw_x(pixels: &mut [u8], lay: &Layout) {
    let arm = 4.4 * lay.scale;
    let thick = 1.5 * lay.scale;
    for i in -((arm * 2.0) as i32)..=((arm * 2.0) as i32) {
        let p = i as f32 / 2.0;
        stamp(pixels, lay, lay.cancel_x + p, lay.cy + p, thick);
        stamp(pixels, lay, lay.cancel_x + p, lay.cy - p, thick);
    }
}

fn stamp(pixels: &mut [u8], lay: &Layout, x: f32, y: f32, r: f32) {
    fill_circle(pixels, lay.width, lay.height, x, y, r, 255.0, 255.0, 255.0, 0.92);
}

fn blit_logo(pixels: &mut [u8], width: i32, height: i32, x: f32, y: f32, size: f32) {
    let (rgba, sw, sh) = logo_rgba();
    if *sw == 0 || *sh == 0 {
        return;
    }
    let min_x = x.floor() as i32;
    let min_y = y.floor() as i32;
    let max_x = (x + size).ceil() as i32;
    let max_y = (y + size).ceil() as i32;
    for py in min_y.max(0)..max_y.min(height) {
        for px in min_x.max(0)..max_x.min(width) {
            let u = ((px as f32 + 0.5 - x) / size).clamp(0.0, 0.999);
            let v = ((py as f32 + 0.5 - y) / size).clamp(0.0, 0.999);
            let (r, g, b, a) = sample_rgba(rgba, *sw, *sh, u, v);
            if a <= 0.01 {
                continue;
            }
            let i = ((py * width + px) * 4) as usize;
            blend(pixels, i, b, g, r, a);
        }
    }
}

fn sample_rgba(rgba: &[u8], w: u32, h: u32, u: f32, v: f32) -> (f32, f32, f32, f32) {
    let x = u * (w as f32 - 1.0);
    let y = v * (h as f32 - 1.0);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let p = |xx: u32, yy: u32| {
        let i = ((yy * w + xx) * 4) as usize;
        (
            rgba[i] as f32,
            rgba[i + 1] as f32,
            rgba[i + 2] as f32,
            rgba[i + 3] as f32 / 255.0,
        )
    };
    let a = p(x0, y0);
    let b = p(x1, y0);
    let c = p(x0, y1);
    let d = p(x1, y1);
    let mix = |s: f32, t: f32, k: f32| s + (t - s) * k;
    let top = (
        mix(a.0, b.0, tx),
        mix(a.1, b.1, tx),
        mix(a.2, b.2, tx),
        mix(a.3, b.3, tx),
    );
    let bot = (
        mix(c.0, d.0, tx),
        mix(c.1, d.1, tx),
        mix(c.2, d.2, tx),
        mix(c.3, d.3, tx),
    );
    (
        mix(top.0, bot.0, ty),
        mix(top.1, bot.1, ty),
        mix(top.2, bot.2, ty),
        mix(top.3, bot.3, ty),
    )
}

fn sd_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let dx = (px - cx).abs() - (w / 2.0 - r);
    let dy = (py - cy).abs() - (h / 2.0 - r);
    let ox = dx.max(0.0);
    let oy = dy.max(0.0);
    (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0) - r
}

fn fill_circle(pixels: &mut [u8], width: i32, height: i32, cx: f32, cy: f32, r: f32, cr: f32, cg: f32, cb: f32, a: f32) {
    let min_x = (cx - r - 1.0).floor() as i32;
    let max_x = (cx + r + 1.0).ceil() as i32;
    let min_y = (cy - r - 1.0).floor() as i32;
    let max_y = (cy + r + 1.0).ceil() as i32;
    for y in min_y.max(0)..max_y.min(height) {
        for x in min_x.max(0)..max_x.min(width) {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let cover = (r + 0.6 - d).clamp(0.0, 1.0);
            if cover > 0.0 {
                let i = ((y * width + x) * 4) as usize;
                blend(pixels, i, cb, cg, cr, a * cover);
            }
        }
    }
}

fn fill_round_rect(
    pixels: &mut [u8],
    width: i32,
    height: i32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    cr: f32,
    cg: f32,
    cb: f32,
    a: f32,
) {
    let min_x = (x - 1.0).floor() as i32;
    let max_x = (x + w + 1.0).ceil() as i32;
    let min_y = (y - 1.0).floor() as i32;
    let max_y = (y + h + 1.0).ceil() as i32;
    for py in min_y.max(0)..max_y.min(height) {
        for px in min_x.max(0)..max_x.min(width) {
            let d = sd_round_rect(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, r);
            let cover = (0.75 - d).clamp(0.0, 1.0);
            if cover > 0.0 {
                let i = ((py * width + px) * 4) as usize;
                blend(pixels, i, cb, cg, cr, a * cover);
            }
        }
    }
}

fn premultiply(pixels: &mut [u8]) {
    let mut i = 0;
    while i + 3 < pixels.len() {
        let a = pixels[i + 3] as u32;
        if a == 0 {
            pixels[i] = 0;
            pixels[i + 1] = 0;
            pixels[i + 2] = 0;
        } else if a < 255 {
            pixels[i] = ((pixels[i] as u32 * a) / 255) as u8;
            pixels[i + 1] = ((pixels[i + 1] as u32 * a) / 255) as u8;
            pixels[i + 2] = ((pixels[i + 2] as u32 * a) / 255) as u8;
        }
        i += 4;
    }
}

fn blend(pixels: &mut [u8], i: usize, b: f32, g: f32, r: f32, a: f32) {
    let src_a = a.clamp(0.0, 1.0);
    if src_a <= 0.0 || i + 3 >= pixels.len() {
        return;
    }
    let dst_a = pixels[i + 3] as f32 / 255.0;
    let out_a = src_a + dst_a * (1.0 - src_a);
    if out_a <= 0.0 {
        return;
    }
    let dst_b = pixels[i] as f32 / 255.0;
    let dst_g = pixels[i + 1] as f32 / 255.0;
    let dst_r = pixels[i + 2] as f32 / 255.0;
    let out_b = (b / 255.0) * src_a + dst_b * (1.0 - src_a);
    let out_g = (g / 255.0) * src_a + dst_g * (1.0 - src_a);
    let out_r = (r / 255.0) * src_a + dst_r * (1.0 - src_a);
    pixels[i] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
    pixels[i + 1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
    pixels[i + 2] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
    pixels[i + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

unsafe fn draw_text(hdc: HDC, lay: &Layout, mode: Mode) {
    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut graphics).0 != 0 || graphics.is_null() {
        return;
    }
    let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
    let _ = GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);

    let mut family: *mut GpFontFamily = std::ptr::null_mut();
    let _ = GdipCreateFontFamilyFromName(w!("Segoe UI"), std::ptr::null_mut(), &mut family);
    let mut font: *mut GpFont = std::ptr::null_mut();
    let size = 14.5 * lay.scale;
    if !family.is_null() {
        let _ = GdipCreateFont(family, size, FontStyleRegular.0, UnitPixel, &mut font);
    }
    let mut format: *mut GpStringFormat = std::ptr::null_mut();
    let _ = GdipCreateStringFormat(0, 0, &mut format);
    if !format.is_null() {
        let _ = GdipSetStringFormatAlign(format, StringAlignmentCenter);
        let _ = GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
    }
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    let _ = GdipCreateSolidFill(0xF2FFFFFF, &mut brush);
    let mut stop_brush: *mut GpSolidFill = std::ptr::null_mut();
    let _ = GdipCreateSolidFill(0xFFFFFFFF, &mut stop_brush);

    let result = UI.with(|ui| ui.borrow().result.clone());
    let label = match mode {
        Mode::Recording => "Запись".to_string(),
        Mode::Processing => "Распознавание".to_string(),
        Mode::Result => preview_text(&result),
        _ => String::new(),
    };
    if !label.is_empty() {
        draw_label(
            graphics,
            font,
            format,
            brush,
            &label,
            lay.label_x,
            lay.cy,
            lay.label_w,
            22.0 * lay.scale,
        );
    }
    let action = match mode {
        Mode::Idle => "Старт",
        Mode::Recording => "Стоп",
        Mode::Result => "Копировать",
        _ => "",
    };
    if !action.is_empty() {
        draw_label(
            graphics,
            font,
            format,
            stop_brush,
            action,
            lay.stop_x,
            lay.cy,
            lay.stop_w,
            lay.stop_h,
        );
    }

    if !stop_brush.is_null() {
        let _ = GdipDeleteBrush(stop_brush as *mut GpBrush);
    }
    if !brush.is_null() {
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }
    if !format.is_null() {
        let _ = GdipDeleteStringFormat(format);
    }
    if !font.is_null() {
        let _ = GdipDeleteFont(font);
    }
    if !family.is_null() {
        let _ = GdipDeleteFontFamily(family);
    }
    let _ = GdipDeleteGraphics(graphics);
}

fn preview_text(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let short: String = chars.by_ref().take(16).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else if short.is_empty() {
        "Текст готов".into()
    } else {
        short
    }
}

#[cfg(test)]
mod tests {
    use super::preview_text;

    #[test]
    fn short_preview_keeps_text() {
        assert_eq!(preview_text("  Привет  "), "Привет");
    }

    #[test]
    fn long_preview_is_cut() {
        let text = preview_text("абвгдеёжзийклмнопр");
        assert!(text.ends_with('…'));
        assert_eq!(text.chars().count(), 17);
    }

    #[test]
    fn empty_preview_has_label() {
        assert_eq!(preview_text("   "), "Текст готов");
    }
}

unsafe fn draw_label(
    graphics: *mut GpGraphics,
    font: *mut GpFont,
    format: *mut GpStringFormat,
    brush: *mut GpSolidFill,
    text: &str,
    x: f32,
    cy: f32,
    w: f32,
    h: f32,
) {
    if font.is_null() || brush.is_null() {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let rect = RectF {
        X: x,
        Y: cy - h / 2.0 - 1.0 * (h / 22.0),
        Width: w,
        Height: h,
    };
    let _ = GdipDrawString(
        graphics,
        windows::core::PCWSTR(wide.as_ptr()),
        -1,
        font,
        &rect,
        format,
        brush as *mut GpBrush,
    );
}

pub unsafe fn preview_loop(mode: Mode) {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, TranslateMessage, MSG,
    };
    let instance = GetModuleHandleW(None).unwrap_or_default();
    let hwnd = create(instance.into(), HWND::default());
    show(hwnd, mode, true);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).into() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
