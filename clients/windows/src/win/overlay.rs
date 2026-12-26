//! A click-through layer for the companion, Guide points and drawings.
//! It does not take focus, and Windows is asked to leave it out of captures.

use std::sync::Mutex;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BeginPaint, CreateCompatibleDC,
    CreateDIBSection, CreatePen, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, Ellipse, EndPaint, FillRect,
    GetDC, HBITMAP, LineTo, MoveToEx, PAINTSTRUCT, PS_SOLID, Rectangle, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, GetSystemMetrics, GetWindowRect, RegisterClassW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNOACTIVATE,
    SetWindowDisplayAffinity, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WM_PAINT, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

#[derive(Clone, Default)]
struct Scene {
    state: String,
    marks: Vec<Mark>,
}

#[derive(Clone)]
enum Mark {
    Point { x: i32, y: i32, label: String },
    Circle { x: i32, y: i32, r: i32 },
    Rect { x: i32, y: i32, w: i32, h: i32 },
    Arrow { x1: i32, y1: i32, x2: i32, y2: i32 },
}

static SCENE: Mutex<Scene> = Mutex::new(Scene {
    state: String::new(),
    marks: Vec::new(),
});
static mut OVERLAY: HWND = HWND(std::ptr::null_mut());

pub fn start() -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = w!("FreefallOverlay");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class,
            w!("Freefall overlay"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        OVERLAY = hwnd;
        set_state("idle");
    }
    Ok(())
}

pub fn set_state(state: &str) {
    if let Ok(mut scene) = SCENE.lock() {
        scene.state = state.into();
    }
    redraw();
}

pub fn state() -> String {
    SCENE.lock().map(|scene| scene.state.clone()).unwrap_or_default()
}

pub fn clear() {
    if let Ok(mut scene) = SCENE.lock() {
        scene.marks.clear();
    }
    redraw();
}

pub fn show_line(line: &str, hide: &[[f64; 4]]) {
    let Some(mark) = parse_mark(line) else { return };
    if overlaps(&mark, hide) {
        return;
    }
    if let Ok(mut scene) = SCENE.lock() {
        if matches!(mark, Mark::Point { .. }) {
            scene.marks.retain(|item| !matches!(item, Mark::Point { .. }));
        }
        scene.marks.push(mark);
    }
    redraw();
}

fn redraw() {
    unsafe {
        if !OVERLAY.0.is_null() {
            paint_layered(OVERLAY);
        }
    }
}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn paint_layered(hwnd: HWND) {
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return;
    }
    let screen = GetDC(None);
    let memory = CreateCompatibleDC(Some(screen));
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bitmap =
        CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or(HBITMAP::default());
    if bitmap.0.is_null() || bits.is_null() {
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        return;
    }
    let old_bitmap = SelectObject(memory, bitmap.into());
    let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (width * height * 4) as usize);
    pixels.fill(0);
    let scene = SCENE.lock().map(|scene| scene.clone()).unwrap_or_default();
    let pen = CreatePen(PS_SOLID, 3, COLORREF(0x003362FF));
    let old_pen = SelectObject(memory, pen.into());
    for mark in &scene.marks {
        match mark {
            Mark::Point { x, y, label } => {
                let _ = Ellipse(memory, x - 16, y - 16, x + 16, y + 16);
                if !label.is_empty() {
                    let text: Vec<u16> = label.encode_utf16().collect();
                    SetBkMode(memory, TRANSPARENT);
                    SetTextColor(memory, COLORREF(0x001C1715));
                    let _ = TextOutW(memory, x + 20, y - 8, &text);
                }
            }
            Mark::Circle { x, y, r } => {
                let _ = Ellipse(memory, x - r, y - r, x + r, y + r);
            }
            Mark::Rect { x, y, w, h } => {
                let _ = Rectangle(memory, *x, *y, x + w, y + h);
            }
            Mark::Arrow { x1, y1, x2, y2 } => {
                let _ = MoveToEx(memory, *x1, *y1, None);
                let _ = LineTo(memory, *x2, *y2);
            }
        }
    }
    let _ = SelectObject(memory, old_pen);
    let _ = DeleteObject(pen.into());
    let label = format!(
        "Freefall  {}",
        if scene.state.is_empty() { "idle" } else { &scene.state }
    );
    let text: Vec<u16> = label.encode_utf16().collect();
    SetBkMode(memory, TRANSPARENT);
    SetTextColor(memory, COLORREF(0x00F7F4F2));
    let badge = CreateSolidBrush(COLORREF(0x001C1715));
    let badge_rect = RECT {
        left: 24,
        top: 24,
        right: 280,
        bottom: 64,
    };
    let _ = FillRect(memory, &badge_rect, badge);
    let _ = DeleteObject(badge.into());
    let _ = TextOutW(memory, 36, 34, &text);
    for pixel in pixels.chunks_exact_mut(4) {
        if pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0 {
            pixel[3] = 255;
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let destination = POINT {
        x: rect.left,
        y: rect.top,
    };
    let size = SIZE { cx: width, cy: height };
    let source = POINT { x: 0, y: 0 };
    let _ = UpdateLayeredWindow(
        hwnd,
        Some(screen),
        Some(&destination),
        Some(&size),
        Some(memory),
        Some(&source),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );
    if std::env::var_os("FREEFALL_OVERLAY_DUMP").is_some() {
        let badge = if width > 40 && height > 40 {
            let offset = ((40 * width + 40) * 4) as usize;
            pixels[offset] as u32 + pixels[offset + 1] as u32 + pixels[offset + 2] as u32
        } else {
            0
        };
        let _ = std::fs::write(
            std::env::temp_dir().join("freefall-overlay-state.txt"),
            format!("{}\n{}\n{}\n", scene.state, scene.marks.len(), badge),
        );
    }
    let _ = SelectObject(memory, old_bitmap);
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(memory);
    ReleaseDC(None, screen);
}

fn parse_mark(line: &str) -> Option<Mark> {
    let mut parts = line.split_whitespace();
    let verb = parts.next()?.to_ascii_lowercase();
    let nums: Vec<i32> = parts.filter_map(|part| part.trim_matches('"').parse().ok()).collect();
    match verb.as_str() {
        "clear" => {
            clear();
            None
        }
        "point" | "point_at" if nums.len() >= 2 => Some(Mark::Point {
            x: nums[0],
            y: nums[1],
            label: line.split('"').nth(1).unwrap_or("").into(),
        }),
        "circle" if nums.len() >= 3 => Some(Mark::Circle {
            x: nums[0],
            y: nums[1],
            r: nums[2],
        }),
        "highlight" | "box" | "rect" if nums.len() >= 4 => Some(Mark::Rect {
            x: nums[0],
            y: nums[1],
            w: nums[2],
            h: nums[3],
        }),
        "arrow" | "line" if nums.len() >= 4 => Some(Mark::Arrow {
            x1: nums[0],
            y1: nums[1],
            x2: nums[2],
            y2: nums[3],
        }),
        _ => None,
    }
}

fn overlaps(mark: &Mark, hide: &[[f64; 4]]) -> bool {
    let (x, y) = match mark {
        Mark::Point { x, y, .. } | Mark::Circle { x, y, .. } | Mark::Rect { x, y, .. } => (*x as f64, *y as f64),
        Mark::Arrow { x1, y1, .. } => (*x1 as f64, *y1 as f64),
    };
    hide.iter()
        .any(|rect| x >= rect[0] && y >= rect[1] && x <= rect[0] + rect[2] && y <= rect[1] + rect[3])
}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut paint);
            paint_layered(hwnd);
            let _ = EndPaint(hwnd, &paint);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
