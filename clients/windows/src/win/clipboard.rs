//! Write only the brain-provided crop, using WIC and the Windows image clipboard.
use std::sync::OnceLock;

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, GlobalFree, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, RegisterClassW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WNDCLASSW,
};
use windows::core::w;

/// The class of the message-only window that owns the clipboard.
///
/// The window must belong to this thread: `SetClipboardData` gives the
/// system the handle, and Windows sends the owner its render requests on
/// this thread's queue. A message-only window never appears, takes focus
/// or shows up in the task bar, so it cannot disturb the user's desktop.
const OWNER_CLASS: &str = "FreefallClipboardOwner";

/// The window procedure of the message-only owner window. It never shows
/// anything; every message goes to the default handler.
unsafe extern "system" fn owner_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the default handler of a real window.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn register_owner_class() {
    static CLASS: OnceLock<()> = OnceLock::new();
    CLASS.get_or_init(|| {
        // SAFETY: registering a class with a null instance handle is the
        // documented way to ask for a class the system keeps for the
        // process; the name is copied by RegisterClassW.
        unsafe {
            let mut name: Vec<u16> = OWNER_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            let class = WNDCLASSW {
                lpfnWndProc: Some(owner_proc),
                hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                lpszClassName: windows::core::PCWSTR(name.as_mut_ptr()),
                ..WNDCLASSW::default()
            };
            // A class that already exists (a second session in this
            // process) is fine: the window is created either way.
            let _ = RegisterClassW(&class);
        }
    });
}

struct ClipboardWindow(HWND);
impl Drop for ClipboardWindow {
    fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.0); } }
}
struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) { unsafe { let _ = CloseClipboard(); } }
}
struct Allocation(HGLOBAL);
impl Drop for Allocation {
    fn drop(&mut self) { if !self.0.0.is_null() { unsafe { let _ = GlobalFree(Some(self.0)); } } }
}

/// Open the clipboard, retrying while another app holds it. Windows lets
/// one process own the clipboard at a time; a busy clipboard is the other
/// app reading it, not an error worth failing the line over.
fn open_clipboard(owner: HWND) -> Result<(), String> {
    for attempt in 0..10 {
        // SAFETY: a plain call with a window of this process.
        let result = unsafe { OpenClipboard(Some(owner)) };
        if result.is_ok() {
            return Ok(());
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    Err("clipboard_busy".into())
}

pub fn copy_png(png: &[u8]) -> Result<(), String> {
    if png.len() > 12 * 1024 * 1024 { return Err("clipboard_invalid_image".into()); }
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") { return Err("clipboard_invalid_image".into()); }
    let mut png = png.to_vec();
    // WIC uses the already initialized session worker COM apartment. No screen is read.
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|_| "clipboard_decoder_unavailable")?;
        let stream = factory.CreateStream().map_err(|_| "clipboard_invalid_image")?;
        stream.InitializeFromMemory(&mut png).map_err(|_| "clipboard_invalid_image")?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .map_err(|_| "clipboard_invalid_image")?;
        let frame = decoder.GetFrame(0).map_err(|_| "clipboard_invalid_image")?;
        let (mut width, mut height) = (0u32, 0u32);
        frame.GetSize(&mut width, &mut height).map_err(|_| "clipboard_invalid_image")?;
        if width == 0 || height == 0 || width > 8192 || height > 8192 || u64::from(width) * u64::from(height) > 16_777_216 {
            return Err("clipboard_invalid_image".into());
        }
        let converter = factory.CreateFormatConverter().map_err(|_| "clipboard_invalid_image")?;
        converter.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)
            .map_err(|_| "clipboard_invalid_image")?;
        let stride = width * 4;
        let mut dib = vec![0u8; 40 + (stride * height) as usize];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&(width as i32).to_le_bytes());
        dib[8..12].copy_from_slice(&(-(height as i32)).to_le_bytes()); // top-down DIB
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[20..24].copy_from_slice(&(stride * height).to_le_bytes());
        converter.CopyPixels(std::ptr::null(), stride, &mut dib[40..]).map_err(|_| "clipboard_invalid_image")?;
        let mut allocation = Allocation(GlobalAlloc(GMEM_MOVEABLE, dib.len()).map_err(|_| "clipboard_unavailable")?);
        let data = GlobalLock(allocation.0);
        if data.is_null() { return Err("clipboard_unavailable".into()); }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), data.cast(), dib.len());
        let _ = GlobalUnlock(allocation.0);
        // EmptyClipboard needs an HWND owned by this process for SetClipboardData.
        // A message-only window never appears, takes focus, or affects the user's desktop.
        register_owner_class();
        let mut class_name: Vec<u16> = OWNER_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
        let owner = ClipboardWindow(CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::PCWSTR(class_name.as_mut_ptr()), w!("Freefall clipboard"),
            WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).map_err(|_| "clipboard_unavailable")?);
        open_clipboard(owner.0)?;
        let _clipboard = Clipboard;
        EmptyClipboard().map_err(|_| "clipboard_unavailable")?;
        SetClipboardData(8, Some(HANDLE(allocation.0.0))).map_err(|_| "clipboard_unavailable")?; // CF_DIB
        allocation.0 = HGLOBAL::default(); // ownership passed to Windows
    }
    Ok(())
}
