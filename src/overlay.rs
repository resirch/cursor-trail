use anyhow::{Context, Result};
use std::mem;
use std::ptr;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GdiFlush, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorInfo, GetSystemMetrics,
    PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage, UpdateLayeredWindow,
    CS_HREDRAW, CS_VREDRAW, CURSORINFO, CURSOR_SHOWING, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_SHOW, ULW_ALPHA, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROY,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::render::{DirtyRect, FrameBuffer};

const CLASS_NAME: &str = "CursorTrailOverlay";

pub struct OverlayWindow {
    hwnd: HWND,
    width: u32,
    height: u32,
    origin_x: i32,
    origin_y: i32,
    surface: Surface,
}

/// The bitmap handed to the window. It lives as long as the overlay, so a frame only has to copy
/// the pixels that changed since the previous one.
pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    width: usize,
    height: usize,
    drawn: DirtyRect,
}

impl Surface {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut core::ffi::c_void = ptr::null_mut();
            let bitmap = windows::Win32::Graphics::Gdi::CreateDIBSection(
                dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )?;
            let old = SelectObject(dc, HGDIOBJ(bitmap.0));

            Ok(Self {
                dc,
                bitmap,
                old,
                bits: bits as *mut u32,
                width: width as usize,
                height: height as usize,
                drawn: DirtyRect::EMPTY,
            })
        }
    }

    /// Makes the bitmap equal to `frame`, which must have the size of the surface.
    pub fn upload(&mut self, frame: &FrameBuffer) {
        assert_eq!(frame.pixels.len(), self.width * self.height);
        // Windows must be done with the bitmap before its memory is written to.
        let _ = unsafe { GdiFlush() };
        // The previous frame's area is included so that its pixels are erased.
        for row in self.drawn.union(frame.dirty).rows(self.width) {
            let source = &frame.pixels[row.clone()];
            // A frame pixel (0xAARRGGBB) already has the byte order of a 32-bit bitmap.
            unsafe {
                ptr::copy_nonoverlapping(source.as_ptr(), self.bits.add(row.start), source.len());
            }
        }
        self.drawn = frame.dirty;
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

impl OverlayWindow {
    pub fn create() -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class_name = to_wide(CLASS_NAME);

            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                style: CS_HREDRAW | CS_VREDRAW,
                ..Default::default()
            };

            let _ = RegisterClassW(&wc);

            let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN) as u32;
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN) as u32;

            let ex_style =
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(ex_style.0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WINDOW_STYLE(WS_POPUP.0),
                origin_x,
                origin_y,
                width as i32,
                height as i32,
                None,
                None,
                instance,
                None,
            )?;

            let _ = ShowWindow(hwnd, SW_SHOW);

            let mut overlay = Self {
                hwnd,
                width,
                height,
                origin_x,
                origin_y,
                surface: Surface::new(width, height)?,
            };

            let frame = FrameBuffer::new(width, height);
            overlay
                .present(&frame)
                .context("Failed to present initial overlay frame")?;
            Ok(overlay)
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn origin(&self) -> (i32, i32) {
        (self.origin_x, self.origin_y)
    }

    pub fn present(&mut self, frame: &FrameBuffer) -> Result<()> {
        self.surface.upload(frame);

        unsafe {
            let point_source = POINT { x: 0, y: 0 };
            let mut size = windows::Win32::Foundation::SIZE {
                cx: frame.width as i32,
                cy: frame.height as i32,
            };
            let point_dest = POINT {
                x: self.origin_x,
                y: self.origin_y,
            };

            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let hdc_screen = windows::Win32::Graphics::Gdi::GetDC(None);
            let updated = UpdateLayeredWindow(
                self.hwnd,
                hdc_screen,
                Some(&point_dest),
                Some(&mut size),
                self.surface.dc,
                Some(&point_source),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen);
            updated?;
        }

        Ok(())
    }

    pub fn pump_messages(&self) -> bool {
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_REMOVE, WM_QUIT};

            let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).into() {
                if msg.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            true
        }
    }
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn get_cursor_position() -> Result<(i32, i32)> {
    unsafe {
        let mut point = POINT::default();
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point)
            .context("Failed to read cursor position")?;
        Ok((point.x, point.y))
    }
}

pub fn is_cursor_visible() -> Result<bool> {
    unsafe {
        let mut info = CURSORINFO {
            cbSize: mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        GetCursorInfo(&mut info).context("Failed to read cursor visibility")?;

        let showing_flag = (info.flags.0 & CURSOR_SHOWING.0) != 0;
        let has_cursor = !info.hCursor.is_invalid();
        Ok(showing_flag && has_cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec2;

    #[test]
    fn surface_always_matches_the_whole_frame() {
        let (width, height) = (64, 48);
        let mut frame = FrameBuffer::new(width, height);
        let mut surface = Surface::new(width, height).unwrap();

        // Move, jump away, leave the screen, come back over an edge, and disappear.
        let centers = [(10.0, 10.0), (12.0, 11.0), (50.0, 40.0), (-90.0, 5.0), (63.0, 0.0)];
        for center in centers.map(Some).into_iter().chain([None, Some((0.0, 47.0)), None]) {
            frame.clear();
            assert!(frame.pixels.iter().all(|pixel| *pixel == 0));
            if let Some((x, y)) = center {
                frame.draw_soft_dot(Vec2::new(x, y), 6.0, [200, 100, 50, 180]);
            }

            surface.upload(&frame);
            let bitmap = unsafe { std::slice::from_raw_parts(surface.bits, frame.pixels.len()) };
            assert!(bitmap == frame.pixels, "bitmap differs with a dot at {center:?}");
        }
    }
}
