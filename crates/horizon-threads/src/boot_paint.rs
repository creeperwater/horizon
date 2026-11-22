//! The game window's boot screen before wgpu's first frame: the renderer's
//! device and pipelines take seconds to build, and winit's window sits white
//! until a frame is presented. The game's boot design (`ui_theme::draw_boot`:
//! pure black with the embedded HFUT wordmark centred), painted with GDI and
//! replaced by the wgpu frames when the renderer starts drawing.
//!
//! hfutmcpc fork: the wordmark is an image (white premultiplied on black,
//! BGRA top-down) embedded in the binary, not text; no console lines are drawn.

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC, DeleteObject,
    FillRect, GetDC, ReleaseDC, SelectObject, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

/// The HFUT wordmark: white premultiplied on black, BGRA, top-down rows.
const LOGO: &[u8] = include_bytes!("hfut-boot.bgra");
const LOGO_W: i32 = 1024;
const LOGO_H: i32 = 234;

/// Paints the client area of the window at `hwnd` pure black with the HFUT
/// wordmark centred and scaled to fit — the same look as the game's
/// `ui_theme::draw_boot`, which takes over when the renderer presents its
/// first frame. Repainting is safe and cheap.
///
/// The font and log arguments are kept for the callers' signature but unused:
/// the boot screen no longer draws text (hfutmcpc fork).
pub fn paint(hwnd: isize, _semibold: &'static [u8], _mono: &'static [u8], _logs: &[String]) {
    let hwnd = hwnd as HWND;
    // SAFETY: `hwnd` is a valid window handle owned by the caller on Windows; all GDI
    // objects created below are selected out and deleted before releasing `window_dc`.
    unsafe {
        let window_dc = GetDC(hwnd);
        if window_dc.is_null() {
            return;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        GetClientRect(hwnd, &mut rect);
        // Draw into a memory bitmap and copy it to the window in one blit:
        // clearing and drawing straight to the window's DC shows the blank
        // frame in between, so the screen flickers at every repaint.
        let mem = CreateCompatibleDC(window_dc);
        let bitmap = CreateCompatibleBitmap(window_dc, rect.right, rect.bottom);
        if mem.is_null() || bitmap.is_null() {
            if !bitmap.is_null() {
                let _ = DeleteObject(bitmap);
            }
            if !mem.is_null() {
                let _ = DeleteDC(mem);
            }
            let _ = ReleaseDC(hwnd, window_dc);
            return;
        }
        let old_bitmap = SelectObject(mem, bitmap);
        let hdc = mem;
        let (w, h) = (
            (rect.right - rect.left) as f32,
            (rect.bottom - rect.top) as f32,
        );
        // The pure black clear.
        let brush = CreateSolidBrush(0);
        FillRect(hdc, &rect, brush);
        let _ = DeleteObject(brush);
        // The wordmark centred, scaled to fit the window at any size.
        let scale = (w * 0.8 / LOGO_W as f32).min(h * 0.5 / LOGO_H as f32);
        let dw = (LOGO_W as f32 * scale) as i32;
        let dh = (LOGO_H as f32 * scale) as i32;
        let dx = ((w - dw as f32) / 2.0) as i32;
        let dy = ((h - dh as f32) / 2.0) as i32;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: LOGO_W,
                // Negative: top-down rows, as the embedded raw is laid out.
                biHeight: -LOGO_H,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                biSizeImage: LOGO.len() as u32,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };
        StretchDIBits(
            hdc,
            dx,
            dy,
            dw,
            dh,
            0,
            0,
            LOGO_W,
            LOGO_H,
            LOGO.as_ptr().cast(),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        // The finished frame reaches the window as one copy.
        BitBlt(
            window_dc,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            hdc,
            rect.left,
            rect.top,
            SRCCOPY,
        );
        SelectObject(hdc, old_bitmap);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(hdc);
        let _ = ReleaseDC(hwnd, window_dc);
    }
}