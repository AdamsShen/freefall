//! Two native, click-through overlay windows rendered with Direct2D and
//! DirectWrite. They never create a WebView and never take foreground focus.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE,
    D2D1_ROUNDED_RECT, D2D1CreateDevice, D2D1CreateFactory, ID2D1Bitmap1, ID2D1DCRenderTarget, ID2D1Device,
    ID2D1DeviceContext, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};

use crate::rich_overlay::SavedOverlay;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2, IDXGISurface,
    IDXGISwapChain1,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, ReleaseDC, SelectObject,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, HC_ACTION, HHOOK, HTCLIENT, HTTRANSPARENT, KillTimer, MSLLHOOKSTRUCT,
    PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SetTimer, SetWindowDisplayAffinity,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WH_MOUSE_LL, WM_APP, WM_LBUTTONUP, WM_NCHITTEST, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::Vector2;

use crate::rich_overlay::{CardBlock, PaintItem, Rect, Rgba, Scene, Shape, Viewport};

const TIMER_EXPIRY: usize = 1;
const WM_OVERLAY_CHANGED: u32 = WM_APP + 1;
const WM_OVERLAY_CAPTURE: u32 = WM_APP + 2;
const WM_OVERLAY_RECOVER: u32 = WM_APP + 3;
const WM_OVERLAY_PANIC_TEST: u32 = WM_APP + 4;
const BACKEND_LAYERED: u8 = 0;
const BACKEND_HARDWARE: u8 = 1;
const BACKEND_WARP: u8 = 2;

#[derive(Debug, Clone)]
pub struct OverlayAction {
    pub kind: String,
    pub ids: Vec<String>,
}

struct Shared {
    scene: Mutex<Scene>,
    hits: Mutex<Vec<(i32, Rect, String, String)>>,
    password_masks: Mutex<Vec<Rect>>,
    password_mask_failed: AtomicBool,
    status: Mutex<String>,
    reduced_motion: AtomicBool,
    interactive: AtomicBool,
    capture_drawing_visible: AtomicBool,
    capture_private: AtomicBool,
    thread_id: AtomicU32,
    dirty: AtomicBool,
}

struct OverlayGlobal {
    shared: Arc<Shared>,
    actions: Mutex<Receiver<OverlayAction>>,
    action_tx: SyncSender<OverlayAction>,
}

static GLOBAL: OnceLock<OverlayGlobal> = OnceLock::new();
static mut DRAW_HWND: HWND = HWND(ptr::null_mut());
static mut STATUS_HWND: HWND = HWND(ptr::null_mut());
static mut MOUSE_HOOK: HHOOK = HHOOK(ptr::null_mut());
static COMPOSITION_BACKEND: AtomicU8 = AtomicU8::new(BACKEND_LAYERED);
static RENDER_START_GENERATION: AtomicU32 = AtomicU32::new(0);
static RENDER_RECOVERY_GENERATION: AtomicU32 = AtomicU32::new(0);
#[cfg(debug_assertions)]
static ACTION_GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn start() -> Result<(), String> {
    let left = unsafe { GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYVIRTUALSCREEN) };
    let viewport = Viewport::new(left, top, width, height, 0).ok_or("virtual desktop has no area")?;
    let shared = Arc::new(Shared {
        scene: Mutex::new(Scene::new(viewport.clone())),
        hits: Mutex::new(Vec::new()),
        password_masks: Mutex::new(Vec::new()),
        password_mask_failed: AtomicBool::new(false),
        status: Mutex::new("idle".into()),
        reduced_motion: AtomicBool::new(reduced_motion_requested()),
        interactive: AtomicBool::new(false),
        capture_drawing_visible: AtomicBool::new(false),
        capture_private: AtomicBool::new(false),
        thread_id: AtomicU32::new(0),
        dirty: AtomicBool::new(true),
    });
    let (action_tx, action_rx) = mpsc::sync_channel(16);
    GLOBAL
        .set(OverlayGlobal {
            shared: shared.clone(),
            actions: Mutex::new(action_rx),
            action_tx,
        })
        .map_err(|_| "overlay was already started".to_string())?;
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("freefall-overlay".into())
        .spawn(move || render_thread_supervisor(shared, viewport, ready_tx))
        .map_err(|error| error.to_string())?;
    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "overlay render thread did not start".to_string())?
}

fn render_thread_supervisor(shared: Arc<Shared>, viewport: Viewport, ready: SyncSender<Result<(), String>>) {
    loop {
        let attempt_ready = ready.clone();
        let attempt_shared = shared.clone();
        let attempt_viewport = viewport.clone();
        match catch_unwind(AssertUnwindSafe(move || {
            render_thread(attempt_shared, attempt_viewport, attempt_ready)
        })) {
            Ok(()) => return,
            Err(payload) => {
                let detail = payload
                    .downcast_ref::<&str>()
                    .map(|value| (*value).to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "render thread panicked".into());
                let _ = std::fs::write(
                    std::env::temp_dir().join("freefall-overlay-error.txt"),
                    format!("render thread panic; restarting: {detail}"),
                );
                thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

fn reduced_motion_requested() -> bool {
    if std::env::var_os("FREEFALL_REDUCED_MOTION").is_some() {
        return true;
    }
    let mut animations_enabled = 1i32;
    let queried = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut animations_enabled as *mut i32).cast()),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    queried.is_ok() && animations_enabled == 0
}

pub fn apply_draw(draw: &freefall_protocol::InkDraw) -> Result<bool, String> {
    let hidden = GLOBAL
        .get()
        .and_then(|global| global.shared.password_masks.lock().ok())
        .map(|areas| areas.clone())
        .unwrap_or_default();
    apply_draw_outside(draw, &hidden)
}

pub fn apply_draw_outside(draw: &freefall_protocol::InkDraw, hidden: &[Rect]) -> Result<bool, String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let changed = {
        let mut scene = global.shared.scene.lock().map_err(|_| "overlay scene poisoned")?;
        scene.apply_outside(draw, now_ms(), hidden)?
    };
    if changed {
        refresh_hits(global);
        wake(global);
    }
    Ok(changed)
}

pub fn set_password_mask(areas: &[[f64; 4]]) -> Result<(), String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let masks = areas
        .iter()
        .filter_map(|area| {
            Rect::from_xywh(
                area[0].floor() as i32,
                area[1].floor() as i32,
                area[2].ceil().max(0.0) as i32,
                area[3].ceil().max(0.0) as i32,
            )
        })
        .collect();
    *global
        .shared
        .password_masks
        .lock()
        .map_err(|_| "password masks are poisoned".to_string())? = masks;
    global.shared.password_mask_failed.store(false, Ordering::SeqCst);
    refresh_hits(global);
    wake(global);
    Ok(())
}

pub fn block_for_password_mask_failure() {
    let Some(global) = GLOBAL.get() else {
        return;
    };
    global.shared.password_mask_failed.store(true, Ordering::SeqCst);
    refresh_hits(global);
    wake(global);
}

/// `None` means the overlay has not started yet. A running overlay reports
/// failed when either the fail-closed latch or the mask lock is unhealthy.
pub fn password_mask_health() -> Option<bool> {
    let global = GLOBAL.get()?;
    Some(!global.shared.password_mask_failed.load(Ordering::SeqCst) && global.shared.password_masks.lock().is_ok())
}

pub fn has_content() -> bool {
    GLOBAL
        .get()
        .and_then(|global| global.shared.scene.lock().ok().map(|scene| scene.has_content(now_ms())))
        .unwrap_or(false)
}

#[cfg(debug_assertions)]
pub fn drawing_window_visible() -> bool {
    unsafe {
        let hwnd = draw_hwnd();
        !hwnd.0.is_null() && windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool()
    }
}

pub fn clear_password_mask() {
    let Some(global) = GLOBAL.get() else {
        return;
    };
    if let Ok(mut masks) = global.shared.password_masks.lock() {
        masks.clear();
    }
    global.shared.password_mask_failed.store(false, Ordering::SeqCst);
    refresh_hits(global);
    wake(global);
}

pub fn set_state(state: &str) {
    let Some(global) = GLOBAL.get() else {
        return;
    };
    if let Ok(mut status) = global.shared.status.lock() {
        *status = state.chars().take(80).collect();
        global.shared.dirty.store(true, Ordering::SeqCst);
        wake(global);
    }
}

pub fn clear() {
    let Some(global) = GLOBAL.get() else {
        return;
    };
    let cleared = global.shared.scene.lock().map(|mut scene| {
        scene.clear();
    });
    if cleared.is_ok() {
        refresh_hits(global);
        wake(global);
    }
}

pub fn saved_snapshot() -> Result<SavedOverlay, String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let scene = global
        .shared
        .scene
        .lock()
        .map_err(|_| "overlay scene poisoned".to_string())?;
    let saved = scene.saved_snapshot(now_ms());
    if saved.item_count() == 0 {
        return Err("there are no annotations to save".into());
    }
    Ok(saved)
}

pub fn restore_saved(saved: &SavedOverlay) -> Result<usize, String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let restored = {
        let mut scene = global
            .shared
            .scene
            .lock()
            .map_err(|_| "overlay scene poisoned".to_string())?;
        scene.restore_saved(saved, now_ms())?
    };
    if restored > 0 {
        refresh_hits(global);
        wake(global);
    }
    Ok(restored)
}

pub fn set_paused(paused: bool) -> Result<bool, String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let changed = {
        let mut scene = global
            .shared
            .scene
            .lock()
            .map_err(|_| "overlay scene poisoned".to_string())?;
        let changed = scene.paused != paused;
        if changed {
            scene.apply(
                &freefall_protocol::InkDraw {
                    shape: if paused {
                        freefall_protocol::InkShape::Pause
                    } else {
                        freefall_protocol::InkShape::Resume
                    },
                    params: Default::default(),
                    color: None,
                    ttl_ms: None,
                },
                now_ms(),
            )?;
        }
        changed
    };
    if changed {
        wake(global);
    }
    Ok(changed)
}

/// Rebuild the drawing surface so a capture-affinity change is applied to a
/// fresh native window. The status layer always stays excluded; Private mode
/// always stays excluded regardless of the drawing preference.
pub fn set_capture_policy(drawing_visible: bool, private_mode: bool) -> Result<(), String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let thread = global.shared.thread_id.load(Ordering::SeqCst);
    if thread == 0 {
        return Err("overlay render thread is not ready".into());
    }
    let flags = (u32::from(drawing_visible) << 1) | u32::from(private_mode);
    unsafe {
        PostThreadMessageW(thread, WM_OVERLAY_CAPTURE, WPARAM(flags as usize), LPARAM(0))
            .map_err(|error| error.to_string())
    }
}

#[cfg(debug_assertions)]
pub fn force_renderer_recovery() -> Result<(), String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let thread = global.shared.thread_id.load(Ordering::SeqCst);
    if thread == 0 {
        return Err("overlay render thread is not ready".into());
    }
    unsafe { PostThreadMessageW(thread, WM_OVERLAY_RECOVER, WPARAM(0), LPARAM(0)).map_err(|error| error.to_string()) }
}

#[cfg(debug_assertions)]
pub fn force_renderer_panic() -> Result<(), String> {
    let global = GLOBAL.get().ok_or("overlay is not running")?;
    let thread = global.shared.thread_id.load(Ordering::SeqCst);
    if thread == 0 {
        return Err("overlay render thread is not ready".into());
    }
    unsafe {
        PostThreadMessageW(thread, WM_OVERLAY_PANIC_TEST, WPARAM(0), LPARAM(0)).map_err(|error| error.to_string())
    }
}

#[cfg(debug_assertions)]
pub fn renderer_start_generation() -> u32 {
    RENDER_START_GENERATION.load(Ordering::SeqCst)
}

#[cfg(debug_assertions)]
pub fn renderer_recovery_generation() -> u32 {
    RENDER_RECOVERY_GENERATION.load(Ordering::SeqCst)
}

#[cfg(debug_assertions)]
pub fn interaction_window_handles() -> [isize; 2] {
    [draw_hwnd().0 as isize, status_hwnd().0 as isize]
}

#[cfg(debug_assertions)]
pub fn draw_window_is_transparent() -> bool {
    let hwnd = draw_hwnd();
    if hwnd.0.is_null() {
        return false;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE) } as u32;
    style & WS_EX_TRANSPARENT.0 != 0
}

#[cfg(debug_assertions)]
pub fn interaction_centers() -> Vec<(String, i32, i32)> {
    GLOBAL
        .get()
        .and_then(|global| global.shared.hits.lock().ok())
        .map(|hits| {
            hits.iter()
                .map(|(_, rect, _, action)| {
                    (
                        action.clone(),
                        rect.left + rect.width() / 2,
                        rect.top + rect.height() / 2,
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(debug_assertions)]
pub fn action_generation() -> u64 {
    ACTION_GENERATION.load(Ordering::SeqCst)
}

pub fn show_line(line: &str, hidden: &[[f64; 4]]) -> Result<bool, String> {
    let mut words = line.split_whitespace();
    let verb = words.next().unwrap_or_default().to_ascii_lowercase();
    let numbers: Vec<i32> = words
        .clone()
        .filter_map(|part| part.trim_matches('"').parse().ok())
        .collect();
    if verb == "clear" {
        clear();
        return Ok(true);
    }
    let (shape, params) = match verb.as_str() {
        "point" | "point_at" if numbers.len() >= 2 => (
            freefall_protocol::InkShape::Circle,
            serde_json::json!({"x":numbers[0],"y":numbers[1],"r":14}),
        ),
        "circle" if numbers.len() >= 3 => (
            freefall_protocol::InkShape::Circle,
            serde_json::json!({"x":numbers[0],"y":numbers[1],"r":numbers[2]}),
        ),
        "rect" | "box" | "highlight" if numbers.len() >= 4 => (
            if verb == "highlight" {
                freefall_protocol::InkShape::Highlight
            } else {
                freefall_protocol::InkShape::Box
            },
            serde_json::json!({"x":numbers[0],"y":numbers[1],"w":numbers[2],"h":numbers[3]}),
        ),
        "arrow" | "line" if numbers.len() >= 4 => (
            if verb == "arrow" {
                freefall_protocol::InkShape::Arrow
            } else {
                freefall_protocol::InkShape::Line
            },
            serde_json::json!({"x1":numbers[0],"y1":numbers[1],"x2":numbers[2],"y2":numbers[3]}),
        ),
        _ => return Ok(false),
    };
    let overlaps = hidden.iter().any(|area| {
        let Some(x) = params.get("x").and_then(serde_json::Value::as_i64) else {
            return false;
        };
        let Some(y) = params.get("y").and_then(serde_json::Value::as_i64) else {
            return false;
        };
        let width = params.get("w").and_then(serde_json::Value::as_i64).unwrap_or(32);
        let height = params.get("h").and_then(serde_json::Value::as_i64).unwrap_or(32);
        let left = x as f64;
        let top = y as f64;
        left < area[0] + area[2]
            && area[0] < left + width as f64
            && top < area[1] + area[3]
            && area[1] < top + height as f64
    });
    if overlaps {
        return Ok(false);
    }
    apply_draw(&freefall_protocol::InkDraw {
        shape,
        params: params.as_object().cloned().unwrap_or_default(),
        color: None,
        ttl_ms: None,
    })
}

pub fn take_action() -> Option<OverlayAction> {
    GLOBAL.get()?.actions.lock().ok()?.try_recv().ok()
}

fn wake(global: &OverlayGlobal) {
    global.shared.dirty.store(true, Ordering::SeqCst);
    let thread = global.shared.thread_id.load(Ordering::SeqCst);
    if thread != 0 {
        unsafe {
            let _ = PostThreadMessageW(thread, WM_OVERLAY_CHANGED, WPARAM(0), LPARAM(0));
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn refresh_hits(global: &OverlayGlobal) {
    let Ok(scene) = global.shared.scene.lock() else {
        return;
    };
    refresh_hits_from_scene(&scene, global);
}

fn refresh_hits_from_scene(scene: &Scene, global: &OverlayGlobal) {
    let mask_state = global.shared.password_masks.lock();
    let failed = global.shared.password_mask_failed.load(Ordering::SeqCst) || mask_state.is_err();
    let masks = mask_state.map(|areas| areas.clone()).unwrap_or_default();
    let mut hits = Vec::new();
    if failed {
        if let Ok(mut target) = global.shared.hits.lock() {
            target.clear();
        }
        return;
    }
    for item in &scene.items {
        if masks.iter().any(|area| area.intersects(item.shape.bounds())) {
            continue;
        }
        for hit in &item.hits {
            hits.push((item.z, hit.rect, item.id.clone(), hit.action.clone()));
        }
    }
    if let Ok(mut target) = global.shared.hits.lock() {
        *target = hits;
    }
}

pub fn backend_name() -> &'static str {
    match COMPOSITION_BACKEND.load(Ordering::SeqCst) {
        BACKEND_HARDWARE => "directcomposition-direct2d",
        BACKEND_WARP => "directcomposition-direct2d-warp",
        _ => "layered-direct2d-fallback",
    }
}

fn composition_available() -> bool {
    if std::env::var_os("FREEFALL_OVERLAY_BACKEND")
        .is_some_and(|value| value.to_string_lossy().eq_ignore_ascii_case("layered"))
    {
        return false;
    }
    match create_composition_pair() {
        Ok((_, _, _, driver)) => {
            COMPOSITION_BACKEND.store(
                if driver == D3D_DRIVER_TYPE_WARP {
                    BACKEND_WARP
                } else {
                    BACKEND_HARDWARE
                },
                Ordering::SeqCst,
            );
            true
        }
        Err(_) => {
            COMPOSITION_BACKEND.store(BACKEND_LAYERED, Ordering::SeqCst);
            false
        }
    }
}

fn create_composition_pair() -> Result<
    (
        IDCompositionDevice,
        ID3D11Device,
        IDXGIDevice,
        windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE,
    ),
    String,
> {
    let backend = std::env::var("FREEFALL_OVERLAY_BACKEND")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let drivers: &[windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE] = match backend.as_str() {
        "warp" => &[D3D_DRIVER_TYPE_WARP],
        "hardware" => &[D3D_DRIVER_TYPE_HARDWARE],
        _ => &[D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP],
    };
    let mut last_error = String::new();
    for &driver in drivers {
        let mut device: Option<ID3D11Device> = None;
        let created = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        let Some(device) = device.filter(|_| created.is_ok()) else {
            last_error = created
                .err()
                .map(|error| error.to_string())
                .unwrap_or_else(|| "Direct3D returned no device".into());
            continue;
        };
        let dxgi: IDXGIDevice = match device.cast() {
            Ok(dxgi) => dxgi,
            Err(error) => {
                last_error = error.to_string();
                continue;
            }
        };
        match unsafe { DCompositionCreateDevice(&dxgi) } {
            Ok(composition) => return Ok((composition, device, dxgi, driver)),
            Err(error) => last_error = error.to_string(),
        }
    }
    Err(format!(
        "DirectComposition is unavailable on hardware and WARP: {last_error}"
    ))
}

fn render_thread(shared: Arc<Shared>, viewport: Viewport, ready: SyncSender<Result<(), String>>) {
    let _cleanup = RenderCleanup;
    RENDER_START_GENERATION.fetch_add(1, Ordering::SeqCst);
    let com_initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let _com = ComGuard(com_initialized);
    let thread_id = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    shared.thread_id.store(thread_id, Ordering::SeqCst);
    let mut composition = composition_available();
    let painters = create_windows(&viewport, &shared, composition)
        .and_then(|()| install_mouse_hook(&shared))
        .and_then(|()| {
            let width = viewport.bounds.width();
            let height = viewport.bounds.height();
            Ok((
                Painter::new(draw_hwnd(), width, height, composition)?,
                Painter::new(status_hwnd(), width, height, composition)?,
            ))
        });
    let (mut draw_painter, mut status_painter) = match painters {
        Ok(painters) => {
            let _ = ready.send(Ok(()));
            painters
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    shared.thread_id.store(thread_id, Ordering::SeqCst);
    unsafe {
        let _ = PostThreadMessageW(thread_id, WM_OVERLAY_CHANGED, WPARAM(0), LPARAM(0));
    }
    let mut message = windows::Win32::UI::WindowsAndMessaging::MSG::default();
    loop {
        // Static scenes block in GetMessage. Timers are armed only for a
        // short entrance animation or the next TTL expiry.
        unsafe {
            let status = GetMessageW(&mut message, None, 0, 0).0;
            if status <= 0 {
                break;
            }
            if message.message == WM_TIMER {
                let _ = KillTimer(Some(draw_hwnd()), TIMER_EXPIRY);
                shared.dirty.store(true, Ordering::SeqCst);
            }
            if message.message == WM_OVERLAY_CAPTURE {
                let flags = message.wParam.0 as u32;
                let visible = flags & 2 != 0;
                let private = flags & 1 != 0;
                shared.capture_drawing_visible.store(visible, Ordering::SeqCst);
                shared.capture_private.store(private, Ordering::SeqCst);
                match recreate_drawing(&viewport, visible && !private, composition) {
                    Ok(painter) => draw_painter = painter,
                    Err(error) => match rebuild_painters(&viewport, &shared) {
                        Ok((draw, status)) => {
                            draw_painter = draw;
                            status_painter = status;
                            composition = COMPOSITION_BACKEND.load(Ordering::SeqCst) != BACKEND_LAYERED;
                        }
                        Err(recovery) => {
                            let _ = std::fs::write(
                                std::env::temp_dir().join("freefall-overlay-error.txt"),
                                format!("{error}; {recovery}"),
                            );
                        }
                    },
                }
                shared.dirty.store(true, Ordering::SeqCst);
            }
            if message.message == WM_OVERLAY_RECOVER {
                match rebuild_painters(&viewport, &shared) {
                    Ok((draw, status)) => {
                        draw_painter = draw;
                        status_painter = status;
                        composition = COMPOSITION_BACKEND.load(Ordering::SeqCst) != BACKEND_LAYERED;
                    }
                    Err(error) => {
                        let _ = std::fs::write(std::env::temp_dir().join("freefall-overlay-error.txt"), error);
                    }
                }
                shared.dirty.store(true, Ordering::SeqCst);
            }
            #[cfg(debug_assertions)]
            if message.message == WM_OVERLAY_PANIC_TEST {
                panic!("forced overlay render panic");
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let now = now_ms();
        let render = {
            let Ok(mut scene) = shared.scene.lock() else {
                break;
            };
            scene.expire(now);
            refresh_hits_from_scene(&scene, GLOBAL.get().unwrap());
            let status = shared.status.lock().map(|value| value.clone()).unwrap_or_default();
            let mask_state = shared.password_masks.lock();
            let failed = shared.password_mask_failed.load(Ordering::SeqCst) || mask_state.is_err();
            let masks = mask_state.map(|areas| areas.clone()).unwrap_or_default();
            let mut paint = scene.paint(now, shared.reduced_motion.load(Ordering::SeqCst));
            if failed {
                paint.clear();
            } else {
                paint.retain(|item| !masks.iter().any(|area| area.intersects(item.shape.bounds())));
            }
            let animation = scene.animation_active(now);
            let next_expiry = scene
                .items
                .iter()
                .filter_map(|item| {
                    let end = item.created_ms.saturating_add(item.ttl_ms);
                    (end > now).then_some(end - now)
                })
                .min();
            (status, paint, animation, next_expiry)
        };
        if shared.dirty.swap(false, Ordering::SeqCst) {
            let (status, paint, animation, next_expiry) = render;
            let drawn = paint_frame(&draw_painter, &status_painter, &viewport, &status, &paint);
            if let Err(error) = drawn {
                match rebuild_painters(&viewport, &shared) {
                    Ok((draw, new_status)) => {
                        draw_painter = draw;
                        status_painter = new_status;
                        composition = COMPOSITION_BACKEND.load(Ordering::SeqCst) != BACKEND_LAYERED;
                        if let Err(retry) = paint_frame(&draw_painter, &status_painter, &viewport, &status, &paint) {
                            let _ = std::fs::write(
                                std::env::temp_dir().join("freefall-overlay-error.txt"),
                                format!("{error}; recovery retry failed: {retry}"),
                            );
                        }
                    }
                    Err(recovery) => {
                        let _ = std::fs::write(
                            std::env::temp_dir().join("freefall-overlay-error.txt"),
                            format!("{error}; {recovery}"),
                        );
                    }
                }
            }
            unsafe {
                if animation {
                    SetTimer(Some(draw_hwnd()), TIMER_EXPIRY, 16, None);
                } else if let Some(milliseconds) = next_expiry {
                    SetTimer(
                        Some(draw_hwnd()),
                        TIMER_EXPIRY,
                        milliseconds.clamp(20, 60_000) as u32,
                        None,
                    );
                }
            }
        }
    }
}

struct RenderCleanup;

impl Drop for RenderCleanup {
    fn drop(&mut self) {
        unsafe {
            if !MOUSE_HOOK.0.is_null() {
                let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(MOUSE_HOOK);
                MOUSE_HOOK = HHOOK(ptr::null_mut());
            }
        }
        destroy_windows();
    }
}

struct ComGuard(bool);

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn create_windows(viewport: &Viewport, shared: &Arc<Shared>, composition: bool) -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|error| error.to_string())?;
        for (name, proc_) in [
            (w!("FreefallRichDraw"), window_proc as _),
            (w!("FreefallRichStatus"), window_proc as _),
        ] {
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: instance.into(),
                lpszClassName: name,
                ..Default::default()
            };
            RegisterClassW(&class);
        }
        let bounds = viewport.bounds;
        let capturable =
            shared.capture_drawing_visible.load(Ordering::SeqCst) && !shared.capture_private.load(Ordering::SeqCst);
        let draw = create_drawing(instance.into(), viewport, capturable, composition)?;
        let status_style = if composition {
            WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE
                | WS_EX_TOOLWINDOW
        } else {
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
        };
        let status = CreateWindowExW(
            status_style,
            w!("FreefallRichStatus"),
            w!("Freefall status"),
            WS_POPUP,
            bounds.left,
            bounds.top,
            bounds.width(),
            bounds.height(),
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|error| error.to_string())?;
        DRAW_HWND = draw;
        STATUS_HWND = status;
        SetWindowDisplayAffinity(status, WDA_EXCLUDEFROMCAPTURE)
            .map_err(|error| format!("status capture affinity: {error}"))?;
        let _ = ShowWindow(draw, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(status, SW_SHOWNOACTIVATE);
        shared.dirty.store(true, Ordering::SeqCst);
    }
    Ok(())
}

fn destroy_windows() {
    unsafe {
        for hwnd in [draw_hwnd(), status_hwnd()] {
            if !hwnd.0.is_null() {
                let _ = DestroyWindow(hwnd);
            }
        }
        DRAW_HWND = HWND(ptr::null_mut());
        STATUS_HWND = HWND(ptr::null_mut());
    }
}

fn create_painters(viewport: &Viewport, composition: bool) -> Result<(Painter, Painter), String> {
    let width = viewport.bounds.width();
    let height = viewport.bounds.height();
    Ok((
        Painter::new(draw_hwnd(), width, height, composition)?,
        Painter::new(status_hwnd(), width, height, composition)?,
    ))
}

fn rebuild_painters(viewport: &Viewport, shared: &Arc<Shared>) -> Result<(Painter, Painter), String> {
    destroy_windows();
    let composed = create_windows(viewport, shared, true).and_then(|()| create_painters(viewport, true));
    match composed {
        Ok(painters) => {
            RENDER_RECOVERY_GENERATION.fetch_add(1, Ordering::SeqCst);
            Ok(painters)
        }
        Err(composition_error) => {
            destroy_windows();
            COMPOSITION_BACKEND.store(BACKEND_LAYERED, Ordering::SeqCst);
            create_windows(viewport, shared, false)
                .and_then(|()| create_painters(viewport, false))
                .inspect(|_| {
                    RENDER_RECOVERY_GENERATION.fetch_add(1, Ordering::SeqCst);
                })
                .map_err(|layered_error| {
                    format!("renderer recovery failed: composition={composition_error}; layered={layered_error}")
                })
        }
    }
}

fn paint_frame(
    draw_painter: &Painter,
    status_painter: &Painter,
    viewport: &Viewport,
    status: &str,
    paint: &[PaintItem],
) -> Result<(), String> {
    status_painter.draw_status(status_hwnd(), viewport, status)?;
    if paint.is_empty() {
        unsafe {
            let _ = ShowWindow(draw_hwnd(), SW_HIDE);
        }
    } else {
        draw_painter.draw_scene(draw_hwnd(), viewport, paint)?;
        unsafe {
            let _ = ShowWindow(draw_hwnd(), SW_SHOWNOACTIVATE);
        }
    }
    Ok(())
}

fn create_drawing(
    instance: windows::Win32::Foundation::HINSTANCE,
    viewport: &Viewport,
    capturable: bool,
    composition: bool,
) -> Result<HWND, String> {
    let bounds = viewport.bounds;
    let style = if composition {
        WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW
    } else {
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
    };
    let hwnd = unsafe {
        CreateWindowExW(
            style,
            w!("FreefallRichDraw"),
            w!("Freefall drawings"),
            WS_POPUP,
            bounds.left,
            bounds.top,
            bounds.width(),
            bounds.height(),
            None,
            None,
            Some(instance),
            None,
        )
    }
    .map_err(|error| error.to_string())?;
    unsafe {
        SetWindowDisplayAffinity(hwnd, if capturable { WDA_NONE } else { WDA_EXCLUDEFROMCAPTURE })
            .map_err(|error| format!("draw capture affinity: {error}"))?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(hwnd)
}

fn recreate_drawing(viewport: &Viewport, capturable: bool, composition: bool) -> Result<Painter, String> {
    unsafe {
        let old = draw_hwnd();
        if !old.0.is_null() {
            let _ = DestroyWindow(old);
        }
        let instance = GetModuleHandleW(None).map_err(|error| error.to_string())?;
        let hwnd = create_drawing(instance.into(), viewport, capturable, composition)?;
        DRAW_HWND = hwnd;
    }
    Painter::new(
        draw_hwnd(),
        viewport.bounds.width(),
        viewport.bounds.height(),
        composition,
    )
}

fn draw_hwnd() -> HWND {
    unsafe { DRAW_HWND }
}

fn status_hwnd() -> HWND {
    unsafe { STATUS_HWND }
}

fn install_mouse_hook(shared: &Arc<Shared>) -> Result<(), String> {
    unsafe {
        let module = GetModuleHandleW(None).map_err(|error| error.to_string())?;
        let hook = windows::Win32::UI::WindowsAndMessaging::SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(mouse_hook),
            Some(module.into()),
            0,
        )
        .map_err(|error| error.to_string())?;
        MOUSE_HOOK = hook;
    }
    let _ = shared;
    Ok(())
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let Some(global) = GLOBAL.get() else {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        };
        let Ok(info) = (unsafe { (lparam.0 as *const MSLLHOOKSTRUCT).as_ref() }).ok_or(()) else {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        };
        let interactive = global.shared.hits.try_lock().ok().is_some_and(|regions| {
            regions
                .iter()
                .any(|(_, rect, _, _)| rect.contains(info.pt.x, info.pt.y))
        });
        let previous = global.shared.interactive.swap(interactive, Ordering::SeqCst);
        if previous != interactive {
            let hwnd = draw_hwnd();
            if !hwnd.0.is_null() {
                let style = unsafe { GetWindowLongPtrW(hwnd, windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE) };
                let next = if interactive {
                    style & !(WS_EX_TRANSPARENT.0 as isize)
                } else {
                    style | (WS_EX_TRANSPARENT.0 as isize)
                };
                unsafe {
                    SetWindowLongPtrW(hwnd, windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE, next);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_NCHITTEST {
        let x = (lparam.0 & 0xffff) as u16 as i16 as i32;
        let y = ((lparam.0 >> 16) & 0xffff) as u16 as i16 as i32;
        let registered = hwnd != status_hwnd()
            && GLOBAL.get().is_some_and(|global| {
                global
                    .shared
                    .hits
                    .lock()
                    .ok()
                    .is_some_and(|hits| hits.iter().any(|(_, rect, _, _)| rect.contains(x, y)))
            });
        return LRESULT(if registered {
            HTCLIENT as isize
        } else {
            HTTRANSPARENT as isize
        });
    }
    if message == WM_LBUTTONUP {
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) }.is_ok() {
            let Some(global) = GLOBAL.get() else {
                return LRESULT(0);
            };
            let Some((id, action)) = global
                .shared
                .scene
                .lock()
                .ok()
                .and_then(|scene| scene.hit_test(point.x, point.y))
            else {
                return LRESULT(0);
            };
            match action.as_str() {
                "dismiss" => {
                    if let Ok(mut scene) = global.shared.scene.lock() {
                        scene.dismiss(&id);
                    }
                    refresh_hits(global);
                    enqueue_action("dismissed", id);
                }
                "copy" => copy_card_text(&id),
                _ => {}
            }
            wake(global);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn enqueue_action(kind: &str, id: String) {
    if let Some(global) = GLOBAL.get() {
        #[cfg(debug_assertions)]
        ACTION_GENERATION.fetch_add(1, Ordering::SeqCst);
        let _ = global.action_tx.try_send(OverlayAction {
            kind: kind.into(),
            ids: vec![id],
        });
    }
}

fn copy_card_text(id: &str) {
    let Some(global) = GLOBAL.get() else {
        return;
    };
    let text = global.shared.scene.lock().ok().and_then(|scene| {
        scene
            .items
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| match &item.shape {
                Shape::Card { title, blocks, .. } => Some(card_plain_text(title, blocks)),
                _ => None,
            })
    });
    if let Some(text) = text {
        let _ = set_clipboard(&text);
    }
}

fn card_plain_text(title: &str, blocks: &[CardBlock]) -> String {
    let mut lines = Vec::new();
    if !title.is_empty() {
        lines.push(title.to_string());
        lines.push(String::new());
    }
    for block in blocks {
        match block {
            CardBlock::Heading { text } | CardBlock::Paragraph { text } | CardBlock::Code { text } => {
                lines.push(text.clone())
            }
            CardBlock::List { items } => lines.extend(items.iter().map(|item| format!("• {item}"))),
            CardBlock::Numbered { items } => {
                lines.extend(items.iter().enumerate().map(|(i, item)| format!("{}. {item}", i + 1)))
            }
            CardBlock::Divider => lines.push("────────".into()),
        }
    }
    lines.join("\r\n")
}

fn set_clipboard(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        OpenClipboard(Some(draw_hwnd())).map_err(|error| error.to_string())?;
        let _ = EmptyClipboard();
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|error| error.to_string())?;
        let pointer = GlobalLock(handle);
        if pointer.is_null() {
            let _ = CloseClipboard();
            return Err("clipboard memory could not be locked".into());
        }
        ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), pointer.cast::<u8>(), bytes);
        let _ = GlobalUnlock(handle);
        SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(handle.0))).map_err(|error| error.to_string())?;
        let _ = CloseClipboard();
    }
    Ok(())
}

struct CompositionResources {
    _composition_device: IDCompositionDevice,
    _composition_target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    swap_chain: IDXGISwapChain1,
    _d3d_device: ID3D11Device,
    _d2d_device: ID2D1Device,
    _context: ID2D1DeviceContext,
    _bitmap: ID2D1Bitmap1,
}

enum PainterSurface {
    Layered {
        target: ID2D1DCRenderTarget,
        memory: HDC,
        bitmap: HBITMAP,
    },
    Composition(CompositionResources),
}

fn visual_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        (dpi as f32 / 96.0).clamp(1.0, 4.0)
    }
}

struct Painter {
    target: ID2D1RenderTarget,
    write: IDWriteFactory,
    surface: PainterSurface,
    width: i32,
    height: i32,
    visual_scale: f32,
}

impl Painter {
    fn new(hwnd: HWND, width: i32, height: i32, composition: bool) -> Result<Self, String> {
        if composition {
            return Self::new_composition(hwnd, width, height);
        }
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.map_err(|error| error.to_string())?;
        let target = unsafe {
            factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE(0),
                minLevel: D2D1_FEATURE_LEVEL(0),
            })
        }
        .map_err(|error| error.to_string())?;
        let screen = unsafe { GetDC(None) };
        let memory = unsafe { CreateCompatibleDC(Some(screen)) };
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
        let mut bits = ptr::null_mut();
        let bitmap = unsafe { CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|error| error.to_string())?;
        if bitmap.0.is_null() || bits.is_null() {
            return Err("could not allocate the Direct2D overlay surface".into());
        }
        unsafe {
            SelectObject(memory, bitmap.into());
            ReleaseDC(None, screen);
        }
        let write = draw_write_factory()?;
        let target_base: ID2D1RenderTarget = target.cast().map_err(|error| error.to_string())?;
        let visual_scale = visual_scale(hwnd);
        Ok(Self {
            target: target_base,
            write,
            surface: PainterSurface::Layered { target, memory, bitmap },
            width,
            height,
            visual_scale,
        })
    }

    fn new_composition(hwnd: HWND, width: i32, height: i32) -> Result<Self, String> {
        let (composition_device, d3d_device, dxgi, driver) = create_composition_pair()?;
        COMPOSITION_BACKEND.store(
            if driver == D3D_DRIVER_TYPE_WARP {
                BACKEND_WARP
            } else {
                BACKEND_HARDWARE
            },
            Ordering::SeqCst,
        );
        let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
            .map_err(|error| format!("DirectComposition DXGI factory: {error}"))?;
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: width.max(1) as u32,
            Height: height.max(1) as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap_chain = unsafe { factory.CreateSwapChainForComposition(&d3d_device, &description, None) }
            .map_err(|error| format!("DirectComposition swap chain: {error}"))?;
        let composition_target = unsafe { composition_device.CreateTargetForHwnd(hwnd, true) }
            .map_err(|error| format!("DirectComposition HWND target: {error}"))?;
        let visual = unsafe { composition_device.CreateVisual() }
            .map_err(|error| format!("DirectComposition visual: {error}"))?;
        unsafe {
            visual
                .SetContent(&swap_chain)
                .map_err(|error| format!("DirectComposition content: {error}"))?;
            composition_target
                .SetRoot(&visual)
                .map_err(|error| format!("DirectComposition root: {error}"))?;
            composition_device
                .Commit()
                .map_err(|error| format!("DirectComposition commit: {error}"))?;
        }
        let d2d_device =
            unsafe { D2D1CreateDevice(&dxgi, None) }.map_err(|error| format!("Direct2D device: {error}"))?;
        let context = unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
            .map_err(|error| format!("Direct2D device context: {error}"))?;
        let dxgi_surface: IDXGISurface =
            unsafe { swap_chain.GetBuffer(0) }.map_err(|error| format!("swap-chain surface: {error}"))?;
        let bitmap = unsafe { context.CreateBitmapFromDxgiSurface(&dxgi_surface, None) }
            .map_err(|error| format!("Direct2D surface target: {error}"))?;
        unsafe {
            context.SetTarget(&bitmap);
        }
        let target: ID2D1RenderTarget = context
            .cast()
            .map_err(|error| format!("Direct2D render-target interface: {error}"))?;
        let write = draw_write_factory()?;
        let visual_scale = visual_scale(hwnd);
        Ok(Self {
            target,
            write,
            surface: PainterSurface::Composition(CompositionResources {
                _composition_device: composition_device,
                _composition_target: composition_target,
                _visual: visual,
                swap_chain,
                _d3d_device: d3d_device,
                _d2d_device: d2d_device,
                _context: context,
                _bitmap: bitmap,
            }),
            width,
            height,
            visual_scale,
        })
    }

    fn begin(&self) -> Result<(), String> {
        unsafe {
            if let PainterSurface::Layered { target, memory, .. } = &self.surface {
                target
                    .BindDC(
                        *memory,
                        &RECT {
                            left: 0,
                            top: 0,
                            right: self.width,
                            bottom: self.height,
                        },
                    )
                    .map_err(|error| error.to_string())?;
            }
            self.target.BeginDraw();
            self.target.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        Ok(())
    }

    fn end(&self, hwnd: HWND) -> Result<(), String> {
        unsafe {
            self.target.EndDraw(None, None).map_err(|error| error.to_string())?;
            if let PainterSurface::Composition(resources) = &self.surface {
                return resources
                    .swap_chain
                    .Present(1, DXGI_PRESENT(0))
                    .ok()
                    .map_err(|error| error.to_string());
            }
            let memory = match &self.surface {
                PainterSurface::Layered { memory, .. } => *memory,
                PainterSurface::Composition(_) => unreachable!(),
            };
            let screen = GetDC(None);
            let mut rect = RECT::default();
            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect)
                .map_err(|error| error.to_string())?;
            let size = SIZE {
                cx: rect.right - rect.left,
                cy: rect.bottom - rect.top,
            };
            let destination = POINT {
                x: rect.left,
                y: rect.top,
            };
            let source = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let result = UpdateLayeredWindow(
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
            ReleaseDC(None, screen);
            result.map_err(|error| error.to_string())
        }
    }

    fn brush(&self, color: Rgba, opacity: f32) -> Result<ID2D1SolidColorBrush, String> {
        unsafe {
            self.target
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: f32::from(color.0) / 255.0,
                        g: f32::from(color.1) / 255.0,
                        b: f32::from(color.2) / 255.0,
                        a: f32::from(color.3) / 255.0 * opacity,
                    },
                    None,
                )
                .map_err(|error| error.to_string())
        }
    }

    fn draw_scene(&self, hwnd: HWND, viewport: &Viewport, items: &[PaintItem]) -> Result<(), String> {
        self.begin()?;
        for item in items {
            self.draw_shape(&item.shape, viewport, item.opacity)?;
        }
        self.end(hwnd)
    }

    fn draw_shape(&self, shape: &Shape, viewport: &Viewport, opacity: f32) -> Result<(), String> {
        let ox = viewport.bounds.left;
        let oy = viewport.bounds.top;
        let scale = self.visual_scale;
        let rect = |value: Rect| D2D_RECT_F {
            left: (value.left - ox) as f32,
            top: (value.top - oy) as f32,
            right: (value.right - ox) as f32,
            bottom: (value.bottom - oy) as f32,
        };
        unsafe {
            match shape {
                Shape::Rect {
                    rect: r,
                    radius,
                    fill,
                    stroke,
                } => {
                    let rounded = D2D1_ROUNDED_RECT {
                        rect: rect(*r),
                        radiusX: *radius as f32,
                        radiusY: *radius as f32,
                    };
                    self.target.FillRoundedRectangle(&rounded, &self.brush(*fill, opacity)?);
                    self.target
                        .DrawRoundedRectangle(&rounded, &self.brush(*stroke, opacity)?, 2.0 * scale, None);
                }
                Shape::Highlight { rect: r } => {
                    self.target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(*r),
                            radiusX: 5.0 * scale,
                            radiusY: 5.0 * scale,
                        },
                        &self.brush(Rgba(255, 216, 92, 64), opacity)?,
                    );
                }
                Shape::Circle { center, radius, color } => {
                    let ellipse = D2D1_ELLIPSE {
                        point: Vector2::new((center.0 - ox) as f32, (center.1 - oy) as f32),
                        radiusX: *radius as f32,
                        radiusY: *radius as f32,
                    };
                    self.target
                        .DrawEllipse(&ellipse, &self.brush(*color, opacity)?, 3.0 * scale, None);
                }
                Shape::Ellipse { rect: r, color } => {
                    let d = rect(*r);
                    let ellipse = D2D1_ELLIPSE {
                        point: Vector2::new((d.left + d.right) / 2.0, (d.top + d.bottom) / 2.0),
                        radiusX: (d.right - d.left) / 2.0,
                        radiusY: (d.bottom - d.top) / 2.0,
                    };
                    self.target
                        .DrawEllipse(&ellipse, &self.brush(*color, opacity)?, 3.0 * scale, None);
                }
                Shape::Line { from, to, color } | Shape::Arrow { from, to, color } => {
                    let a = Vector2::new((from.0 - ox) as f32, (from.1 - oy) as f32);
                    let b = Vector2::new((to.0 - ox) as f32, (to.1 - oy) as f32);
                    self.target
                        .DrawLine(a, b, &self.brush(*color, opacity)?, 3.0 * scale, None);
                    if matches!(shape, Shape::Arrow { .. }) {
                        let dx = b.X - a.X;
                        let dy = b.Y - a.Y;
                        let length = (dx * dx + dy * dy).sqrt().max(1.0);
                        for sign in [-1.0f32, 1.0] {
                            let head = Vector2::new(
                                b.X - dx / length * 14.0 * scale + sign * dy / length * 7.0 * scale,
                                b.Y - dy / length * 14.0 * scale - sign * dx / length * 7.0 * scale,
                            );
                            self.target
                                .DrawLine(b, head, &self.brush(*color, opacity)?, 3.0 * scale, None);
                        }
                    }
                }
                Shape::Stroke { points, color, .. } | Shape::Pen { points, color } => {
                    let width = match shape {
                        Shape::Stroke { width, .. } => *width as f32,
                        _ => 2.0,
                    };
                    for pair in points.windows(2) {
                        self.target.DrawLine(
                            Vector2::new((pair[0].0 - ox) as f32, (pair[0].1 - oy) as f32),
                            Vector2::new((pair[1].0 - ox) as f32, (pair[1].1 - oy) as f32),
                            &self.brush(*color, opacity)?,
                            width * scale,
                            None,
                        );
                    }
                }
                Shape::Marker { points } => {
                    for pair in points.windows(2) {
                        self.target.DrawLine(
                            Vector2::new((pair[0].0 - ox) as f32, (pair[0].1 - oy) as f32),
                            Vector2::new((pair[1].0 - ox) as f32, (pair[1].1 - oy) as f32),
                            &self.brush(Rgba(255, 216, 92, 100), opacity)?,
                            18.0 * scale,
                            None,
                        );
                    }
                }
                Shape::Step { anchor, number } => {
                    let ellipse = D2D1_ELLIPSE {
                        point: Vector2::new((anchor.0 - ox) as f32, (anchor.1 - oy) as f32),
                        radiusX: 17.0 * scale,
                        radiusY: 17.0 * scale,
                    };
                    self.target.FillEllipse(&ellipse, &self.brush(Rgba::ACCENT, opacity)?);
                    self.text(
                        &number.to_string(),
                        (anchor.0 - ox) as f32 - 5.0 * scale,
                        (anchor.1 - oy) as f32 - 10.0 * scale,
                        180.0,
                        24.0,
                        Rgba::TEXT,
                        opacity,
                    )?;
                }
                Shape::Label { anchor, text } => {
                    self.text(
                        text,
                        (anchor.0 - ox) as f32 + 24.0 * scale,
                        (anchor.1 - oy) as f32 - 12.0 * scale,
                        260.0,
                        18.0,
                        Rgba::TEXT,
                        opacity,
                    )?;
                }
                Shape::Text {
                    rect: r,
                    text,
                    size,
                    color,
                } => {
                    let d = rect(*r);
                    self.text(text, d.left, d.top, d.right - d.left, *size, *color, opacity)?;
                }
                Shape::Card {
                    rect: r,
                    title,
                    blocks,
                    answer,
                } => {
                    let d = rect(*r);
                    let rounded = D2D1_ROUNDED_RECT {
                        rect: d,
                        radiusX: 16.0 * scale,
                        radiusY: 16.0 * scale,
                    };
                    self.target
                        .FillRoundedRectangle(&rounded, &self.brush(Rgba(20, 19, 40, 244), opacity)?);
                    self.target.DrawRoundedRectangle(
                        &rounded,
                        &self.brush(if *answer { Rgba::SUCCESS } else { Rgba::ACCENT }, opacity)?,
                        1.5 * scale,
                        None,
                    );
                    let mut y = d.top + 18.0 * scale;
                    if !title.is_empty() {
                        self.text(
                            title,
                            d.left + 20.0 * scale,
                            y,
                            d.right - d.left - 54.0 * scale,
                            18.0,
                            Rgba::TEXT,
                            opacity,
                        )?;
                        y += 34.0 * scale;
                    }
                    for block in blocks {
                        if y + 18.0 * scale > d.bottom - 42.0 * scale {
                            break;
                        }
                        match block {
                            CardBlock::Heading { text } => {
                                self.text(
                                    text,
                                    d.left + 20.0 * scale,
                                    y,
                                    d.right - d.left - 40.0 * scale,
                                    15.0,
                                    Rgba::TEXT,
                                    opacity,
                                )?;
                                y += 28.0 * scale;
                            }
                            CardBlock::Paragraph { text } => {
                                self.text(
                                    text,
                                    d.left + 20.0 * scale,
                                    y,
                                    d.right - d.left - 40.0 * scale,
                                    14.0,
                                    Rgba::MUTED,
                                    opacity,
                                )?;
                                y += 44.0 * scale;
                            }
                            CardBlock::List { items } | CardBlock::Numbered { items } => {
                                let numbered = matches!(block, CardBlock::Numbered { .. });
                                for (index, item) in items.iter().take(8).enumerate() {
                                    if y + 20.0 * scale > d.bottom - 42.0 * scale {
                                        break;
                                    }
                                    let prefix = if numbered {
                                        format!("{}. ", index + 1)
                                    } else {
                                        "• ".into()
                                    };
                                    self.text(
                                        &format!("{prefix}{item}"),
                                        d.left + 24.0 * scale,
                                        y,
                                        d.right - d.left - 48.0 * scale,
                                        14.0,
                                        Rgba::MUTED,
                                        opacity,
                                    )?;
                                    y += 21.0 * scale;
                                }
                            }
                            CardBlock::Code { text } => {
                                self.text(
                                    text,
                                    d.left + 20.0 * scale,
                                    y,
                                    d.right - d.left - 40.0 * scale,
                                    13.0,
                                    Rgba::TEXT,
                                    opacity,
                                )?;
                                y += 36.0 * scale;
                            }
                            CardBlock::Divider => {
                                self.target.DrawLine(
                                    Vector2::new(d.left + 20.0 * scale, y),
                                    Vector2::new(d.right - 20.0 * scale, y),
                                    &self.brush(Rgba::MUTED, opacity * 0.35)?,
                                    scale,
                                    None,
                                );
                                y += 16.0 * scale;
                            }
                        }
                    }
                }
                Shape::Erase { .. } => {}
            }
        }
        Ok(())
    }

    fn draw_status(&self, hwnd: HWND, viewport: &Viewport, state: &str) -> Result<(), String> {
        self.begin()?;
        let scale = self.visual_scale;
        let right = viewport.bounds.width() as f32 - 24.0 * scale;
        let rect = D2D_RECT_F {
            left: right - 210.0 * scale,
            top: 24.0 * scale,
            right,
            bottom: 64.0 * scale,
        };
        let rounded = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 20.0 * scale,
            radiusY: 20.0 * scale,
        };
        unsafe {
            self.target
                .FillRoundedRectangle(&rounded, &self.brush(Rgba::SURFACE, 1.0)?);
            self.target
                .DrawRoundedRectangle(&rounded, &self.brush(Rgba::ACCENT, 0.55)?, scale, None);
        }
        self.text(
            &format!("Freefall · {state}"),
            rect.left + 16.0 * scale,
            rect.top + 10.0 * scale,
            178.0 * scale,
            14.0,
            Rgba::TEXT,
            1.0,
        )?;
        self.end(hwnd)
    }

    fn text(&self, text: &str, x: f32, y: f32, width: f32, size: f32, color: Rgba, opacity: f32) -> Result<(), String> {
        let size = size * self.visual_scale;
        let format = self.format(size, false)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + width.max(1.0),
            bottom: y + size * 2.4,
        };
        unsafe {
            self.target.DrawText(
                &wide,
                &format,
                &rect,
                &self.brush(color, opacity)?,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    fn format(&self, size: f32, bold: bool) -> Result<IDWriteTextFormat, String> {
        let family = std::env::var("FREEFALL_OVERLAY_FONT")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "Segoe UI Variable".into());
        let family: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            self.write
                .CreateTextFormat(
                    PCWSTR(family.as_ptr()),
                    None,
                    if bold {
                        DWRITE_FONT_WEIGHT_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .map_err(|error| error.to_string())
        }
    }
}

fn draw_write_factory() -> Result<IDWriteFactory, String> {
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.map_err(|error| error.to_string())
}

impl Drop for Painter {
    fn drop(&mut self) {
        unsafe {
            if let PainterSurface::Layered { bitmap, memory, .. } = &self.surface {
                let _ = DeleteObject((*bitmap).into());
                let _ = DeleteDC(*memory);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directcomposition_accepts_a_real_hidden_window_and_presents_a_frame() {
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let _com = ComGuard(com);
        let instance = unsafe { GetModuleHandleW(None) }.unwrap();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("freefall directcomposition test"),
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .unwrap();
        let painter = Painter::new(hwnd, 64, 64, true).unwrap();
        painter.begin().unwrap();
        painter.end(hwnd).unwrap();
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn render_thread_accepts_a_scene_without_relocking_the_scene() {
        start().unwrap();
        for hwnd in [draw_hwnd(), status_hwnd()] {
            let style = unsafe { GetWindowLongPtrW(hwnd, windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE) } as u32;
            assert_ne!(style & WS_EX_NOACTIVATE.0, 0);
            assert_ne!(style & WS_EX_TRANSPARENT.0, 0);
            assert_ne!(style & WS_EX_TOOLWINDOW.0, 0);
        }
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let result = set_capture_policy(false, false)
                .and_then(|()| show_line("highlight 80 80 120 60", &[]))
                .and_then(|_| set_paused(true))
                .and_then(|_| set_paused(false))
                .map(|_| ());
            let _ = done_tx.send(result);
        });
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("overlay scene update deadlocked")
            .unwrap();
        let (clear_tx, clear_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            clear();
            let _ = clear_tx.send(());
        });
        clear_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("overlay clear deadlocked");
    }
}
