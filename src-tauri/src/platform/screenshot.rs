// 屏幕采集（截图）
//
// Windows: GDI BitBlt + CreateDIBSection
// Linux: X11 GetImage（x11rb），Wayland 明确不支持
//
// 约束：阻塞调用，必须在专用线程执行；返回值是物理像素 RGBA。

use crate::error::AppError;
use crate::models::{ScreenPoint, ScreenRect};
use crate::platform::focus::MonitorRect;

/// 采集结果：物理像素 RGBA8
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 悬停高亮所需的窗口快照（屏幕绝对坐标、物理像素，最上层在前）
#[derive(Debug, Default, Clone)]
pub struct HoverInfo {
    pub windows: Vec<ScreenRect>,
    pub cursor: Option<ScreenPoint>,
}

/// 截图冻结画面前后的窗口矩形与光标位置
///
/// 只枚举矩形、不读标题/进程名；失败或 Wayland 下返回空，调用方降级为
/// 「无悬停高亮 + 单击整屏」，不阻断截图。
pub fn hover_info() -> HoverInfo {
    if is_unsupported_session() {
        return HoverInfo::default();
    }

    #[cfg(target_os = "windows")]
    {
        hover_info_windows()
    }

    #[cfg(target_os = "linux")]
    {
        hover_info_linux()
    }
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
// Windows 窗口枚举（悬停高亮）
// ============================================================

#[cfg(target_os = "windows")]
fn hover_info_windows() -> HoverInfo {
    use std::mem::size_of;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetCursorPos, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT,
    };

    struct Collect {
        windows: Vec<ScreenRect>,
        own_pid: u32,
    }

    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut Collect);

        // 最小化 / 不可见的窗口不参与悬停
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == state.own_pid {
            return BOOL(1);
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        // 点击穿透窗口不可能被用户点到，留在列表里只会挡住下面真正可见的窗口
        if ex_style & WS_EX_TRANSPARENT.0 != 0 {
            return BOOL(1);
        }
        // Tauri / Electron 的 16×16 消息窗口：TOOLWINDOW + NOACTIVATE，
        // IsWindowVisible 仍为真但用户根本看不到（任务栏没有 NOACTIVATE，不会被误伤）
        if ex_style & WS_EX_TOOLWINDOW.0 != 0 && ex_style & WS_EX_NOACTIVATE.0 != 0 {
            return BOOL(1);
        }

        // 虚拟桌面里被 cloaked 的窗口仍然满足 IsWindowVisible，必须单独排除
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }

        // 扩展边框是用户真正看到的边界；拿不到再退回 GetWindowRect（会多一圈透明边）
        let mut rect = RECT::default();
        let visual_bounds = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        )
        .is_ok();
        if !visual_bounds && GetWindowRect(hwnd, &mut rect).is_err() {
            return BOOL(1);
        }

        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width > 0 && height > 0 {
            state.windows.push(ScreenRect {
                x: rect.left,
                y: rect.top,
                width: width as u32,
                height: height as u32,
            });
        }

        BOOL(1)
    }

    let mut state = Collect {
        windows: Vec::new(),
        own_pid: std::process::id(),
    };

    // EnumWindows 的枚举顺序就是 z-order（最上层在前）
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut state as *mut Collect as isize)) };

    let mut point = POINT::default();
    let cursor = if unsafe { GetCursorPos(&mut point) }.is_ok() {
        Some(ScreenPoint {
            x: point.x,
            y: point.y,
        })
    } else {
        None
    };

    log::debug!("screenshot: enumerated {} windows", state.windows.len());

    HoverInfo {
        windows: state.windows,
        cursor,
    }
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

// ============================================================
// Linux X11 窗口枚举（悬停高亮）
// ============================================================

#[cfg(target_os = "linux")]
type X11Result<T> = Result<T, Box<dyn std::error::Error>>;

#[cfg(target_os = "linux")]
struct X11Atoms {
    client_list_stacking: u32,
    frame_extents: u32,
    wm_state: u32,
    wm_pid: u32,
    hidden: u32,
}

#[cfg(target_os = "linux")]
impl X11Atoms {
    fn new<C: x11rb::connection::Connection>(conn: &C) -> X11Result<Self> {
        use x11rb::protocol::xproto::ConnectionExt as _;

        let intern = |name: &str| -> X11Result<u32> {
            Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        Ok(Self {
            client_list_stacking: intern("_NET_CLIENT_LIST_STACKING")?,
            frame_extents: intern("_NET_FRAME_EXTENTS")?,
            wm_state: intern("_NET_WM_STATE")?,
            wm_pid: intern("_NET_WM_PID")?,
            hidden: intern("_NET_WM_STATE_HIDDEN")?,
        })
    }
}

#[cfg(target_os = "linux")]
fn hover_info_linux() -> HoverInfo {
    match linux_hover_info() {
        Ok(info) => {
            log::debug!("screenshot: enumerated {} windows", info.windows.len());
            info
        }
        Err(error) => {
            log::warn!("screenshot: window enumeration failed: {}", error);
            HoverInfo::default()
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_hover_info() -> X11Result<HoverInfo> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, Window};

    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = conn
        .setup()
        .roots
        .get(screen_num)
        .ok_or("X11 screen unavailable")?;
    let root = screen.root;
    let atoms = X11Atoms::new(&conn)?;

    // EWMH 的 _NET_CLIENT_LIST_STACKING 与 query_tree 都是自下而上，反转成最上层在前
    let mut windows: Vec<Window> =
        match read_cardinals(&conn, root, atoms.client_list_stacking, 4096)? {
            Some(list) => list,
            None => conn.query_tree(root)?.reply()?.children,
        };
    windows.reverse();

    let own_pid = std::process::id();
    let mut hover_windows = Vec::new();
    for window in windows {
        if let Some(rect) = x11_window_rect(&conn, &atoms, root, window, own_pid) {
            hover_windows.push(rect);
        }
    }

    let pointer = conn.query_pointer(root)?.reply()?;

    Ok(HoverInfo {
        windows: hover_windows,
        cursor: Some(ScreenPoint {
            x: i32::from(pointer.root_x),
            y: i32::from(pointer.root_y),
        }),
    })
}

#[cfg(target_os = "linux")]
fn read_cardinals<C: x11rb::connection::Connection>(
    conn: &C,
    window: u32,
    property: u32,
    long_length: u32,
) -> X11Result<Option<Vec<u32>>> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

    if property == 0 {
        return Ok(None);
    }
    let reply = conn
        .get_property(false, window, property, AtomEnum::ANY, 0, long_length)?
        .reply()?;
    if reply.format != 32 {
        return Ok(None);
    }
    Ok(Some(
        reply
            .value32()
            .map(|values| values.collect())
            .unwrap_or_default(),
    ))
}

#[cfg(target_os = "linux")]
fn x11_window_rect<C: x11rb::connection::Connection>(
    conn: &C,
    atoms: &X11Atoms,
    root: u32,
    window: u32,
    own_pid: u32,
) -> Option<ScreenRect> {
    use x11rb::protocol::xproto::{ConnectionExt as _, MapState};

    let attributes = conn.get_window_attributes(window).ok()?.reply().ok()?;
    if attributes.map_state != MapState::VIEWABLE || attributes.override_redirect {
        return None;
    }

    let own = read_cardinals(conn, window, atoms.wm_pid, 1)
        .ok()
        .flatten()
        .and_then(|values| values.first().copied())
        == Some(own_pid);
    if own {
        return None;
    }

    let hidden = read_cardinals(conn, window, atoms.wm_state, 32)
        .ok()
        .flatten()
        .is_some_and(|states| states.contains(&atoms.hidden));
    if hidden {
        return None;
    }

    let geometry = conn.get_geometry(window).ok()?.reply().ok()?;
    let translated = conn
        .translate_coordinates(window, root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let (mut left, mut top) = (i32::from(translated.dst_x), i32::from(translated.dst_y));
    let (mut width, mut height) = (i32::from(geometry.width), i32::from(geometry.height));

    // 客户端窗口坐标不含窗口管理器画的标题栏 / 边框，用 frame extents 补齐视觉边界
    if let Ok(Some(extents)) = read_cardinals(conn, window, atoms.frame_extents, 4) {
        if extents.len() >= 4 {
            let (border_left, border_right, border_top, border_bottom) = (
                extents[0] as i32,
                extents[1] as i32,
                extents[2] as i32,
                extents[3] as i32,
            );
            left -= border_left;
            top -= border_top;
            width += border_left + border_right;
            height += border_top + border_bottom;
        }
    }

    if width <= 0 || height <= 0 {
        return None;
    }

    Some(ScreenRect {
        x: left,
        y: top,
        width: width as u32,
        height: height as u32,
    })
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

    /// 真机手测：`cargo test --lib 真机枚举悬停窗口 -- --ignored --nocapture`
    #[test]
    #[cfg(target_os = "windows")]
    #[allow(non_snake_case)]
    #[ignore = "真机手测：需要可用的 Windows 桌面会话"]
    fn 真机枚举悬停窗口() {
        let info = hover_info_windows();
        println!("windows={} cursor={:?}", info.windows.len(), info.cursor);
        for rect in info.windows.iter().take(10) {
            println!("{rect:?}");
        }
    }
}
