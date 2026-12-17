// 屏幕采集（截图）
//
// Windows: GDI BitBlt + CreateDIBSection
// Linux: X11 GetImage（x11rb），Wayland 明确不支持
//
// 约束：阻塞调用，必须在专用线程执行；返回值是物理像素 RGBA。

use crate::error::AppError;
use crate::platform::focus::MonitorRect;

/// 采集结果：物理像素 RGBA8
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 光标所在显示器是否处于不支持的 Wayland 会话
#[cfg(target_os = "linux")]
pub fn is_unsupported_session() -> bool {
    // 显式让 GTK 走 X11 时，应用是 X11 客户端，XGetImage 仍可用
    let forced_x11 = std::env::var("GDK_BACKEND")
        .map(|value| value.split(',').any(|item| item.trim() == "x11"))
        .unwrap_or(false);
    std::env::var_os("WAYLAND_DISPLAY").is_some() && !forced_x11
}

#[cfg(not(target_os = "linux"))]
pub fn is_unsupported_session() -> bool {
    false
}

/// 采集指定显示器矩形
pub fn capture(rect: &MonitorRect) -> Result<CapturedImage, AppError> {
    if rect.width == 0 || rect.height == 0 {
        return Err(AppError::ScreenshotCapture);
    }

    if is_unsupported_session() {
        return Err(AppError::ScreenshotUnsupported);
    }

    #[cfg(target_os = "windows")]
    {
        capture_windows(rect)
    }

    #[cfg(target_os = "linux")]
    {
        capture_linux(rect)
    }
}

// ============================================================
// Windows
// ============================================================

#[cfg(target_os = "windows")]
fn capture_windows(rect: &MonitorRect) -> Result<CapturedImage, AppError> {
    use std::ffi::c_void;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC,
        HGDIOBJ, SRCCOPY,
    };

    struct ScreenDc(HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            // SAFETY: 该 DC 来自 GetDC(None)，必须用 ReleaseDC(None, _) 释放。
            unsafe { ReleaseDC(None, self.0) };
        }
    }

    struct MemDc(HDC);
    impl Drop for MemDc {
        fn drop(&mut self) {
            // SAFETY: 该 DC 来自 CreateCompatibleDC，由 DeleteDC 释放。
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }

    struct Bitmap(HBITMAP);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            let raw = self.0;
            // SAFETY: 位图在 SelectedBitmap 之后析构，此时已从 DC 取消选择。
            unsafe {
                let _ = DeleteObject(HGDIOBJ(raw.0));
            }
        }
    }

    struct SelectedBitmap {
        dc: HDC,
        previous: HGDIOBJ,
    }
    impl Drop for SelectedBitmap {
        fn drop(&mut self) {
            // SAFETY: 恢复原对象，避免 DeleteObject 删除仍被选中的位图。
            unsafe { SelectObject(self.dc, self.previous) };
        }
    }

    let width = rect.width as i32;
    let height = rect.height as i32;

    // SAFETY: GetDC(None) 返回屏幕 DC，失败时返回空句柄。
    let screen_dc = unsafe { GetDC(None) };
    if screen_dc.is_invalid() {
        log::error!("screenshot: GetDC(None) returned an invalid handle");
        return Err(AppError::ScreenshotCapture);
    }
    let _screen_dc = ScreenDc(screen_dc);

    // SAFETY: screen_dc 有效。
    let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
    if mem_dc.is_invalid() {
        log::error!("screenshot: CreateCompatibleDC failed");
        return Err(AppError::ScreenshotCapture);
    }
    let _mem_dc = MemDc(mem_dc);

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // 负高度 = top-down，避免再翻转行序
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: windows::Win32::Graphics::Gdi::BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: info 已初始化，bits 接收像素内存指针。
    let bitmap =
        unsafe { CreateDIBSection(Some(mem_dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|e| {
                log::error!("screenshot: CreateDIBSection failed: {}", e);
                AppError::ScreenshotCapture
            })?;
    let _bitmap = Bitmap(bitmap);

    // SAFETY: mem_dc 与 bitmap 均有效。
    let previous = unsafe { SelectObject(mem_dc, HGDIOBJ(bitmap.0)) };
    let _selected = SelectedBitmap {
        dc: mem_dc,
        previous,
    };

    // SAFETY: 两个 DC 有效；源坐标用屏幕坐标，允许负值（多显示器在左侧）。
    unsafe {
        BitBlt(
            mem_dc,
            0,
            0,
            width,
            height,
            Some(screen_dc),
            rect.x,
            rect.y,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .map_err(|e| {
        log::error!("screenshot: BitBlt failed: {}", e);
        AppError::ScreenshotCapture
    })?;

    if bits.is_null() {
        log::error!("screenshot: DIB section returned a null pixel pointer");
        return Err(AppError::ScreenshotCapture);
    }

    let len = rect.width as usize * rect.height as usize * 4;
    // SAFETY: CreateDIBSection 保证 bits 至少有 width * height * 4 字节。
    let bgra = unsafe { std::slice::from_raw_parts(bits as *const u8, len) };
    let rgba = bgra_to_rgba(bgra, rect.width, rect.height)?;

    log::info!(
        "screenshot: captured {}x{} at ({}, {})",
        rect.width,
        rect.height,
        rect.x,
        rect.y
    );

    Ok(CapturedImage {
        width: rect.width,
        height: rect.height,
        rgba,
    })
}

/// BGRA → RGBA，alpha 统一不透明
#[allow(dead_code)]
pub(crate) fn bgra_to_rgba(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, AppError> {
    let expected = width as usize * height as usize * 4;
    if bgra.len() != expected {
        return Err(AppError::Internal(format!(
            "bgra length mismatch: got {} expect {}",
            bgra.len(),
            expected
        )));
    }

    let mut rgba = vec![0u8; expected];
    let (src_chunks, _) = bgra.as_chunks::<4>();
    let (dst_chunks, _) = rgba.as_chunks_mut::<4>();
    for (src, dst) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 0xFF;
    }
    Ok(rgba)
}

// ============================================================
// Linux X11
// ============================================================

#[cfg(target_os = "linux")]
fn capture_linux(rect: &MonitorRect) -> Result<CapturedImage, AppError> {
    use x11rb::connection::Connection;
    use x11rb::image::{Image as XImage, PixelLayout};

    let (conn, screen_num) = x11rb::connect(None)
        .map_err(|e| AppError::Internal(format!("X11 connect failed: {}", e)))?;
    let screen = conn
        .setup()
        .roots
        .get(screen_num)
        .ok_or_else(|| AppError::Internal("X11 screen unavailable".into()))?;
    let root = screen.root;

    let x: i16 = rect.x.try_into().map_err(|_| {
        log::warn!("screenshot: X coordinate out of range: {}", rect.x);
        AppError::ScreenshotCapture
    })?;
    let y: i16 = rect.y.try_into().map_err(|_| {
        log::warn!("screenshot: Y coordinate out of range: {}", rect.y);
        AppError::ScreenshotCapture
    })?;
    let width: u16 = rect.width.try_into().map_err(|_| {
        log::warn!("screenshot: width out of range: {}", rect.width);
        AppError::ScreenshotCapture
    })?;
    let height: u16 = rect.height.try_into().map_err(|_| {
        log::warn!("screenshot: height out of range: {}", rect.height);
        AppError::ScreenshotCapture
    })?;

    let (image, visual_id) = XImage::get(&conn, root, x, y, width, height).map_err(|e| {
        log::error!("screenshot: XGetImage failed: {}", e);
        AppError::ScreenshotCapture
    })?;

    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|depth| depth.visuals.iter())
        .find(|visual| visual.visual_id == visual_id)
        .ok_or_else(|| {
            log::error!("screenshot: visual {} not found", visual_id);
            AppError::ScreenshotCapture
        })?;

    let layout = PixelLayout::from_visual_type(*visual).map_err(|e| {
        log::error!("screenshot: unsupported visual layout: {}", e);
        AppError::ScreenshotCapture
    })?;

    let stride = stride_for(rect.width, image.bits_per_pixel(), image.scanline_pad());
    let rgba = unpack_pixels(
        image.data(),
        rect.width,
        rect.height,
        stride,
        image.bits_per_pixel(),
        image.byte_order(),
        layout,
    )?;

    log::info!(
        "screenshot: captured {}x{} at ({}, {}) in X11",
        rect.width,
        rect.height,
        rect.x,
        rect.y
    );

    Ok(CapturedImage {
        width: rect.width,
        height: rect.height,
        rgba,
    })
}

/// 每行字节数：X11 按 scanline_pad 对齐
#[cfg(target_os = "linux")]
fn stride_for(
    width: u32,
    bits_per_pixel: x11rb::image::BitsPerPixel,
    pad: x11rb::image::ScanlinePad,
) -> usize {
    let bits = width as usize * usize::from(bits_per_pixel);
    let pad = usize::from(pad);
    let padded = bits.div_ceil(pad) * pad;
    padded / 8
}

/// 按 visual 的 mask 解包像素，输出 RGBA8
#[cfg(target_os = "linux")]
fn unpack_pixels(
    data: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    bits_per_pixel: x11rb::image::BitsPerPixel,
    order: x11rb::image::ImageOrder,
    layout: x11rb::image::PixelLayout,
) -> Result<Vec<u8>, AppError> {
    let bytes_per_pixel = usize::from(bits_per_pixel) / 8;
    if bytes_per_pixel == 0 {
        return Err(AppError::ScreenshotCapture);
    }
    let needed = stride * height as usize;
    if data.len() < needed {
        return Err(AppError::Internal(format!(
            "X11 image too short: got {} expect {}",
            data.len(),
            needed
        )));
    }

    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    for row in 0..height as usize {
        let row_start = row * stride;
        for col in 0..width as usize {
            let offset = row_start + col * bytes_per_pixel;
            let pixel = read_pixel(
                &data[offset..offset + bytes_per_pixel],
                bits_per_pixel,
                order,
            );
            let (r, g, b) = layout.decode(pixel);
            let dst = (row * width as usize + col) * 4;
            rgba[dst] = (r >> 8) as u8;
            rgba[dst + 1] = (g >> 8) as u8;
            rgba[dst + 2] = (b >> 8) as u8;
            rgba[dst + 3] = 0xFF;
        }
    }

    Ok(rgba)
}

#[cfg(target_os = "linux")]
fn read_pixel(
    bytes: &[u8],
    bits_per_pixel: x11rb::image::BitsPerPixel,
    order: x11rb::image::ImageOrder,
) -> u32 {
    use x11rb::image::{BitsPerPixel as Bpp, ImageOrder};

    match bits_per_pixel {
        Bpp::B32 => {
            let raw = [bytes[0], bytes[1], bytes[2], bytes[3]];
            match order {
                ImageOrder::LsbFirst => u32::from_le_bytes(raw),
                ImageOrder::MsbFirst => u32::from_be_bytes(raw),
            }
        }
        Bpp::B24 => match order {
            ImageOrder::LsbFirst => {
                u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16)
            }
            ImageOrder::MsbFirst => {
                u32::from(bytes[2]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[0]) << 16)
            }
        },
        Bpp::B16 => {
            let raw = [bytes[0], bytes[1]];
            let value = match order {
                ImageOrder::LsbFirst => u16::from_le_bytes(raw),
                ImageOrder::MsbFirst => u16::from_be_bytes(raw),
            };
            u32::from(value)
        }
        other => {
            log::warn!("screenshot: unsupported bits per pixel: {:?}", other);
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(non_snake_case)]
    fn bgra转rgba并置为不透明() {
        let bgra = vec![1, 2, 3, 0, 4, 5, 6, 0];
        let rgba = bgra_to_rgba(&bgra, 2, 1).expect("convert");
        assert_eq!(rgba, vec![3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn bgra长度不符时拒绝() {
        let bgra = vec![0u8; 7];
        assert!(bgra_to_rgba(&bgra, 2, 1).is_err());
    }
}
