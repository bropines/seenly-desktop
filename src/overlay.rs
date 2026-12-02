use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrome_lens_ocr::{LensClient, ScanOptions};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArc, GdipAddPathRectangle, GdipClosePathFigure, GdipCreateFont,
    GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1,
    GdipCreateSolidFill, GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont,
    GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen,
    GdipDeleteStringFormat, GdipDrawPath, GdipDrawString, GdipFillPath, GdipMeasureString,
    GdipSetSmoothingMode, GdipSetStringFormatAlign, GdipSetStringFormatLineAlign,
    GdipSetTextRenderingHint, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBrush, GpFont,
    GpFontFamily, GpGraphics, GpPath, GpPen, GpSolidFill, GpStringFormat, RectF,
    SmoothingModeAntiAlias, StringAlignmentCenter, StringAlignmentNear,
    TextRenderingHintAntiAliasGridFit, UnitPixel,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_NOREPEAT, VK_T,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics,
    GetWindowThreadProcessId, IsIconic, KillTimer, LoadCursorW, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, SetProcessDPIAware, SetTimer, ShowWindow,
    TrackPopupMenu, TranslateMessage, UPDATE_LAYERED_WINDOW_FLAGS, UpdateLayeredWindow,
    CS_HREDRAW, CS_VREDRAW, IDC_CROSS, IDI_APPLICATION, MF_SEPARATOR, MF_STRING, MSG, SM_CXSCREEN,
    SM_CYSCREEN, SW_HIDE, SW_SHOWNA, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP, WM_COMMAND,
    WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

use crate::capture::{
    build_regions_collage, capture_screen_rgba, encode_png, map_page_to_blocks, OverlayBlock,
};
use crate::config::{AppConfig, CaptureMode, ScreenRegion};

const WM_TRAY: u32 = WM_APP + 1;
const WM_SCAN_DONE: u32 = WM_APP + 2;
const WM_RELOAD_HOTKEYS: u32 = WM_APP + 3;
const WM_SHOW_PREVIEW: u32 = WM_APP + 4;
const WM_TRIGGER_SCAN: u32 = WM_APP + 5;
const WM_HIDE_OVERLAY: u32 = WM_APP + 6;
const WM_START_PICK: u32 = WM_APP + 7;

const HOTKEY_TOGGLE: i32 = 1;
const HOTKEY_TOGGLE_ALT_T: i32 = 2;
const HOTKEY_REFRESH: i32 = 3;
const TIMER_WINDOW_WATCH: usize = 101;

const CMD_OPEN_UI: usize = 1000;
const CMD_TOGGLE: usize = 1001;
const CMD_REFRESH: usize = 1002;
const CMD_EXIT: usize = 1003;

pub struct SharedRuntime {
    pub config: Mutex<AppConfig>,
    pub blocks: Mutex<Vec<OverlayBlock>>,
    pub status: Mutex<Option<String>>,
    pub preview_regions: Mutex<Option<Vec<ScreenRegion>>>,
    pub picked_region: Mutex<Option<ScreenRegion>>,
    pub visible: AtomicBool,
    pub user_wants_overlay: AtomicBool,
    pub bound_hwnd: Mutex<isize>,
    pub busy: AtomicBool,
    pub last_scan_info: Mutex<String>,
    pub overlay_hwnd: Mutex<isize>,
    pub open_ui_cb: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pub exit_cb: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pub event_cb: Mutex<Option<Box<dyn Fn(&str) + Send + Sync>>>,
    pub rt: tokio::runtime::Runtime,
    pub client: LensClient,
}

impl SharedRuntime {
    pub fn new(cfg: AppConfig) -> Arc<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        Arc::new(Self {
            config: Mutex::new(cfg),
            blocks: Mutex::new(Vec::new()),
            status: Mutex::new(None),
            preview_regions: Mutex::new(None),
            picked_region: Mutex::new(None),
            visible: AtomicBool::new(false),
            user_wants_overlay: AtomicBool::new(false),
            bound_hwnd: Mutex::new(0),
            busy: AtomicBool::new(false),
            last_scan_info: Mutex::new("Готов к работе. Нажмите F8 или Alt+T в игре.".into()),
            overlay_hwnd: Mutex::new(0),
            open_ui_cb: Mutex::new(None),
            exit_cb: Mutex::new(None),
            event_cb: Mutex::new(None),
            rt,
            client: LensClient::new(None),
        })
    }

    pub fn reload_hotkeys(&self) {
        let h = *self.overlay_hwnd.lock().unwrap();
        if h != 0 {
            unsafe {
                let _ = PostMessageW(HWND(h as *mut _), WM_RELOAD_HOTKEYS, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn trigger_scan_now(&self) {
        let h = *self.overlay_hwnd.lock().unwrap();
        if h != 0 {
            unsafe {
                let _ = PostMessageW(HWND(h as *mut _), WM_TRIGGER_SCAN, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn hide_overlay_now(&self) {
        let h = *self.overlay_hwnd.lock().unwrap();
        if h != 0 {
            unsafe {
                let _ = PostMessageW(HWND(h as *mut _), WM_HIDE_OVERLAY, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn show_regions_preview(&self, regions: Vec<ScreenRegion>) {
        *self.preview_regions.lock().unwrap() = Some(regions);
        let h = *self.overlay_hwnd.lock().unwrap();
        if h != 0 {
            unsafe {
                let _ = PostMessageW(HWND(h as *mut _), WM_SHOW_PREVIEW, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn start_region_pick(&self) {
        let h = *self.overlay_hwnd.lock().unwrap();
        if h != 0 {
            unsafe {
                let _ = PostMessageW(HWND(h as *mut _), WM_START_PICK, WPARAM(0), LPARAM(0));
            }
        }
    }
}

static OVERLAY_STATE: Mutex<Option<Arc<SharedRuntime>>> = Mutex::new(None);
static PICK_DRAG: Mutex<Option<PickState>> = Mutex::new(None);

#[derive(Clone, Default)]
struct PickState {
    dragging: bool,
    start_x: i32,
    start_y: i32,
    cur_x: i32,
    cur_y: i32,
}

unsafe fn add_rounded_rect(path: *mut GpPath, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let d = (r * 2.0).min(w).min(h).max(1.0);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
}

unsafe fn render_overlay(hwnd: HWND, state: &SharedRuntime) {
    let w_total = GetSystemMetrics(SM_CXSCREEN);
    let h_total = GetSystemMetrics(SM_CYSCREEN);

    let blocks = state.blocks.lock().unwrap().clone();
    let status = state.status.lock().unwrap().clone();
    let preview = state.preview_regions.lock().unwrap().clone();
    let cfg = state.config.lock().unwrap().clone();

    if blocks.is_empty() && status.is_none() && preview.is_none() {
        state.visible.store(false, Ordering::SeqCst);
        let _ = ShowWindow(hwnd, SW_HIDE);
        return;
    }

    let hdc_screen = GetDC(HWND::default());
    let hdc_mem = CreateCompatibleDC(hdc_screen);

    let mut bi = BITMAPINFO::default();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w_total;
    bi.bmiHeader.biHeight = -h_total;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB.0;

    let mut bits = std::ptr::null_mut();
    let hbm = CreateDIBSection(hdc_mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
    let old = SelectObject(hdc_mem, hbm);

    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    GdipCreateFromHDC(hdc_mem, &mut graphics);
    GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
    GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);

    let mut family: *mut GpFontFamily = std::ptr::null_mut();
    GdipCreateFontFamilyFromName(w!("Segoe UI"), std::ptr::null_mut(), &mut family);

    let mut fmt_left: *mut GpStringFormat = std::ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut fmt_left);
    GdipSetStringFormatAlign(fmt_left, StringAlignmentNear);
    GdipSetStringFormatLineAlign(fmt_left, StringAlignmentCenter);

    let mut fmt_center: *mut GpStringFormat = std::ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut fmt_center);
    GdipSetStringFormatAlign(fmt_center, StringAlignmentCenter);
    GdipSetStringFormatLineAlign(fmt_center, StringAlignmentCenter);

    let bg_argb: u32 = ((cfg.overlay_alpha as u32) << 24) | 0x000C0E16;
    let mut bg_brush: *mut GpSolidFill = std::ptr::null_mut();
    GdipCreateSolidFill(bg_argb, &mut bg_brush);

    let mut border_pen: *mut GpPen = std::ptr::null_mut();
    GdipCreatePen1(0x45FFFFFF, 1.0, UnitPixel, &mut border_pen);

    let mut text_brush: *mut GpSolidFill = std::ptr::null_mut();
    GdipCreateSolidFill(0xFFF8FAFF, &mut text_brush);

    let mut status_pen: *mut GpPen = std::ptr::null_mut();
    GdipCreatePen1(0xD06EA8FE, 1.5, UnitPixel, &mut status_pen);

    let mut preview_pen: *mut GpPen = std::ptr::null_mut();
    GdipCreatePen1(0xFF38BDF8, 2.5, UnitPixel, &mut preview_pen);

    let mut preview_fill: *mut GpSolidFill = std::ptr::null_mut();
    GdipCreateSolidFill(0x2238BDF8, &mut preview_fill);

    if let Some(regs) = &preview {
        let mut font: *mut GpFont = std::ptr::null_mut();
        GdipCreateFont(family, 15.0, 1, UnitPixel, &mut font);
        for (idx, r) in regs.iter().enumerate() {
            if !r.enabled {
                continue;
            }
            let mut path: *mut GpPath = std::ptr::null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            GdipAddPathRectangle(path, r.x as f32, r.y as f32, r.w as f32, r.h as f32);
            GdipFillPath(graphics, preview_fill as *mut GpBrush, path);
            GdipDrawPath(graphics, preview_pen, path);
            GdipDeletePath(path);

            let label = format!("#{} {}", idx + 1, r.name);
            let wide: Vec<u16> = label.encode_utf16().collect();
            let rect = RectF {
                X: r.x as f32 + 6.0,
                Y: r.y as f32 + 4.0,
                Width: (r.w as f32 - 12.0).max(180.0),
                Height: 26.0,
            };
            GdipDrawString(
                graphics,
                PCWSTR(wide.as_ptr()),
                wide.len() as i32,
                font,
                &rect,
                fmt_left,
                text_brush as *mut GpBrush,
            );
        }
        GdipDeleteFont(font);
    }

    if let Some(st) = &status {
        let mut path: *mut GpPath = std::ptr::null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        add_rounded_rect(path, 16.0, 16.0, 290.0, 38.0, 8.0);
        GdipFillPath(graphics, bg_brush as *mut GpBrush, path);
        GdipDrawPath(graphics, status_pen, path);
        GdipDeletePath(path);

        let mut font: *mut GpFont = std::ptr::null_mut();
        GdipCreateFont(family, 15.0, 1, UnitPixel, &mut font);
        let wide: Vec<u16> = st.encode_utf16().collect();
        let rect = RectF {
            X: 16.0,
            Y: 16.0,
            Width: 290.0,
            Height: 38.0,
        };
        GdipDrawString(
            graphics,
            PCWSTR(wide.as_ptr()),
            wide.len() as i32,
            font,
            &rect,
            fmt_center,
            text_brush as *mut GpBrush,
        );
        GdipDeleteFont(font);
    }

    struct PlacedBadge {
        rx: f32,
        ry: f32,
        box_w: f32,
        box_h: f32,
        wide: Vec<u16>,
        font: *mut GpFont,
    }

    let mut placed: Vec<PlacedBadge> = Vec::with_capacity(blocks.len());
    for b in &blocks {
        let mut px = b.x * w_total as f32;
        let mut py = b.y * h_total as f32;
        let pw = (b.w * w_total as f32).max(36.0);
        let ph = (b.h * h_total as f32).max(18.0);

        let approx_line_h = ph / (b.line_count.max(1) as f32);
        let font_px = (approx_line_h * 0.72 * cfg.font_scale).clamp(10.0, 32.0);

        let mut font: *mut GpFont = std::ptr::null_mut();
        GdipCreateFont(family, font_px, 1, UnitPixel, &mut font);

        let wide: Vec<u16> = b.text.encode_utf16().collect();
        let max_w = if b.line_count == 1 {
            (w_total as f32 * 0.45).max(pw + 16.0)
        } else {
            (pw + 24.0).max(160.0)
        };

        let layout = RectF {
            X: 0.0,
            Y: 0.0,
            Width: max_w,
            Height: h_total as f32 * 0.6,
        };
        let mut measured = RectF::default();
        GdipMeasureString(
            graphics,
            PCWSTR(wide.as_ptr()),
            wide.len() as i32,
            font,
            &layout,
            fmt_left,
            &mut measured,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );

        let box_w = (pw + 16.0).max(measured.Width + 16.0);
        let box_h = (ph + 2.0).max(measured.Height + 6.0);

        if px + box_w > w_total as f32 - 4.0 {
            px = (w_total as f32 - box_w - 4.0).max(4.0);
        }
        if py + box_h > h_total as f32 - 4.0 {
            py = (h_total as f32 - box_h - 4.0).max(4.0);
        }

        let rx = (px - 6.0).max(2.0);
        let ry = (py - 1.0).max(2.0);

        placed.push(PlacedBadge {
            rx,
            ry,
            box_w,
            box_h,
            wide,
            font,
        });
    }

    // Sort top-to-bottom and resolve vertical overlaps between adjacent badges
    placed.sort_by(|a, b| a.ry.total_cmp(&b.ry).then(a.rx.total_cmp(&b.rx)));
    for i in 0..placed.len() {
        let mut ry = placed[i].ry;
        let rx = placed[i].rx;
        let bw = placed[i].box_w;
        let bh = placed[i].box_h;
        for j in 0..i {
            let p = &placed[j];
            let horiz_overlap = rx < p.rx + p.box_w - 2.0 && rx + bw > p.rx + 2.0;
            let vert_overlap = ry < p.ry + p.box_h + 3.0 && ry + bh > p.ry;
            if horiz_overlap && vert_overlap {
                ry = (p.ry + p.box_h + 3.0).min(h_total as f32 - bh - 4.0);
            }
        }
        placed[i].ry = ry;
    }

    for item in placed {
        let mut path: *mut GpPath = std::ptr::null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        add_rounded_rect(path, item.rx, item.ry, item.box_w, item.box_h, 6.0);
        GdipFillPath(graphics, bg_brush as *mut GpBrush, path);
        GdipDrawPath(graphics, border_pen, path);
        GdipDeletePath(path);

        let text_rect = RectF {
            X: item.rx + 7.0,
            Y: item.ry + 2.0,
            Width: item.box_w - 14.0,
            Height: item.box_h - 4.0,
        };
        GdipDrawString(
            graphics,
            PCWSTR(item.wide.as_ptr()),
            item.wide.len() as i32,
            item.font,
            &text_rect,
            fmt_left,
            text_brush as *mut GpBrush,
        );
        GdipDeleteFont(item.font);
    }

    GdipDeleteBrush(preview_fill as *mut GpBrush);
    GdipDeletePen(preview_pen);
    GdipDeletePen(status_pen);
    GdipDeleteBrush(text_brush as *mut GpBrush);
    GdipDeletePen(border_pen);
    GdipDeleteBrush(bg_brush as *mut GpBrush);
    GdipDeleteStringFormat(fmt_center);
    GdipDeleteStringFormat(fmt_left);
    GdipDeleteFontFamily(family);
    GdipDeleteGraphics(graphics);

    let pt_dst = POINT { x: 0, y: 0 };
    let size = SIZE {
        cx: w_total,
        cy: h_total,
    };
    let pt_src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    let _ = ShowWindow(hwnd, SW_SHOWNA);
    let _ = UpdateLayeredWindow(
        hwnd,
        hdc_screen,
        Some(&pt_dst),
        Some(&size),
        hdc_mem,
        Some(&pt_src),
        COLORREF(0),
        Some(&blend),
        UPDATE_LAYERED_WINDOW_FLAGS(2),
    );
    state.visible.store(true, Ordering::SeqCst);

    SelectObject(hdc_mem, old);
    let _ = DeleteObject(hbm);
    let _ = DeleteDC(hdc_mem);
    ReleaseDC(HWND::default(), hdc_screen);
}

unsafe fn render_picker(hwnd: HWND, pick: &PickState) {
    let w_total = GetSystemMetrics(SM_CXSCREEN);
    let h_total = GetSystemMetrics(SM_CYSCREEN);

    let hdc_screen = GetDC(HWND::default());
    let hdc_mem = CreateCompatibleDC(hdc_screen);

    let mut bi = BITMAPINFO::default();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w_total;
    bi.bmiHeader.biHeight = -h_total;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB.0;

    let mut bits = std::ptr::null_mut();
    let hbm = CreateDIBSection(hdc_mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
    let old = SelectObject(hdc_mem, hbm);

    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    GdipCreateFromHDC(hdc_mem, &mut graphics);
    GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
    GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);

    let mut dim_brush: *mut GpSolidFill = std::ptr::null_mut();
    GdipCreateSolidFill(0x55000000, &mut dim_brush);
    let mut full_path: *mut GpPath = std::ptr::null_mut();
    GdipCreatePath(FillModeAlternate, &mut full_path);
    GdipAddPathRectangle(full_path, 0.0, 0.0, w_total as f32, h_total as f32);
    GdipFillPath(graphics, dim_brush as *mut GpBrush, full_path);
    GdipDeletePath(full_path);

    let mut family: *mut GpFontFamily = std::ptr::null_mut();
    GdipCreateFontFamilyFromName(w!("Segoe UI"), std::ptr::null_mut(), &mut family);
    let mut font: *mut GpFont = std::ptr::null_mut();
    GdipCreateFont(family, 18.0, 1, UnitPixel, &mut font);
    let mut fmt_center: *mut GpStringFormat = std::ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut fmt_center);
    GdipSetStringFormatAlign(fmt_center, StringAlignmentCenter);
    GdipSetStringFormatLineAlign(fmt_center, StringAlignmentCenter);
    let mut text_brush: *mut GpSolidFill = std::ptr::null_mut();
    GdipCreateSolidFill(0xFFFFFFFF, &mut text_brush);

    let hint = "Выделите мышкой область на экране (ESC — отмена)";
    let wide: Vec<u16> = hint.encode_utf16().collect();
    let rect = RectF {
        X: 0.0,
        Y: 20.0,
        Width: w_total as f32,
        Height: 40.0,
    };
    GdipDrawString(
        graphics,
        PCWSTR(wide.as_ptr()),
        wide.len() as i32,
        font,
        &rect,
        fmt_center,
        text_brush as *mut GpBrush,
    );

    if pick.dragging {
        let x = pick.start_x.min(pick.cur_x) as f32;
        let y = pick.start_y.min(pick.cur_y) as f32;
        let w = (pick.start_x - pick.cur_x).abs().max(2) as f32;
        let h = (pick.start_y - pick.cur_y).abs().max(2) as f32;

        let mut sel_brush: *mut GpSolidFill = std::ptr::null_mut();
        GdipCreateSolidFill(0x3338BDF8, &mut sel_brush);
        let mut sel_pen: *mut GpPen = std::ptr::null_mut();
        GdipCreatePen1(0xFF38BDF8, 2.5, UnitPixel, &mut sel_pen);

        let mut spath: *mut GpPath = std::ptr::null_mut();
        GdipCreatePath(FillModeAlternate, &mut spath);
        GdipAddPathRectangle(spath, x, y, w, h);
        GdipFillPath(graphics, sel_brush as *mut GpBrush, spath);
        GdipDrawPath(graphics, sel_pen, spath);
        GdipDeletePath(spath);

        GdipDeletePen(sel_pen);
        GdipDeleteBrush(sel_brush as *mut GpBrush);
    }

    GdipDeleteBrush(text_brush as *mut GpBrush);
    GdipDeleteStringFormat(fmt_center);
    GdipDeleteFont(font);
    GdipDeleteFontFamily(family);
    GdipDeleteBrush(dim_brush as *mut GpBrush);
    GdipDeleteGraphics(graphics);

    let pt_dst = POINT { x: 0, y: 0 };
    let size = SIZE {
        cx: w_total,
        cy: h_total,
    };
    let pt_src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        hdc_screen,
        Some(&pt_dst),
        Some(&size),
        hdc_mem,
        Some(&pt_src),
        COLORREF(0),
        Some(&blend),
        UPDATE_LAYERED_WINDOW_FLAGS(2),
    );

    SelectObject(hdc_mem, old);
    let _ = DeleteObject(hbm);
    let _ = DeleteDC(hdc_mem);
    ReleaseDC(HWND::default(), hdc_screen);
}

unsafe fn get_process_name_for_hwnd(hwnd: HWND) -> Option<String> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    std::path::Path::new(&full)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
}

unsafe fn is_bound_window_active(state: &SharedRuntime) -> bool {
    let cfg = state.config.lock().unwrap().clone();
    if !cfg.bind_window_enabled {
        return true;
    }
    let fg = GetForegroundWindow();
    if fg.is_invalid() || IsIconic(fg).as_bool() {
        return false;
    }
    if cfg.bind_process_name.is_empty() || cfg.bind_process_name.eq_ignore_ascii_case("auto") {
        let bound = *state.bound_hwnd.lock().unwrap();
        if bound == 0 {
            return true;
        }
        return fg.0 as isize == bound;
    }
    match get_process_name_for_hwnd(fg) {
        Some(name) => name.eq_ignore_ascii_case(&cfg.bind_process_name),
        None => false,
    }
}

fn trigger_scan(hwnd: HWND, state: Arc<SharedRuntime>) {
    if state.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_invalid() && fg != hwnd {
            *state.bound_hwnd.lock().unwrap() = fg.0 as isize;
        }
        state.user_wants_overlay.store(true, Ordering::SeqCst);

        *state.preview_regions.lock().unwrap() = None;
        state.blocks.lock().unwrap().clear();
        *state.status.lock().unwrap() = None;
        let _ = ShowWindow(hwnd, SW_HIDE);
        state.visible.store(false, Ordering::SeqCst);

        std::thread::sleep(std::time::Duration::from_millis(70));

        let (full_img, full_w, full_h) = match capture_screen_rgba() {
            Ok(v) => v,
            Err(e) => {
                *state.status.lock().unwrap() = Some(format!("Ошибка захвата: {e}"));
                render_overlay(hwnd, &state);
                state.busy.store(false, Ordering::SeqCst);
                return;
            }
        };

        let cfg = state.config.lock().unwrap().clone();
        let (png_bytes, collage_opt) = match cfg.capture_mode {
            CaptureMode::Regions => {
                match build_regions_collage(&full_img, full_w, full_h, &cfg.regions) {
                    Ok(col) => {
                        let bytes = col.png_bytes.clone();
                        (bytes, Some(col))
                    }
                    Err(e) => {
                        *state.status.lock().unwrap() = Some(e.clone());
                        *state.last_scan_info.lock().unwrap() = e;
                        render_overlay(hwnd, &state);
                        state.busy.store(false, Ordering::SeqCst);
                        return;
                    }
                }
            }
            CaptureMode::WholeScreen => match encode_png(&full_img) {
                Ok(b) => (b, None),
                Err(e) => {
                    *state.status.lock().unwrap() = Some(format!("Ошибка PNG: {e}"));
                    render_overlay(hwnd, &state);
                    state.busy.store(false, Ordering::SeqCst);
                    return;
                }
            },
        };

        *state.status.lock().unwrap() = Some("Перевод экрана...".to_string());
        render_overlay(hwnd, &state);

        let hwnd_raw = hwnd.0 as isize;
        let st = Arc::clone(&state);
        state.rt.spawn(async move {
            let t0 = std::time::Instant::now();
            let mut opts = ScanOptions::default().translate_to(&cfg.target_lang);
            if cfg.ocr_lang != "auto" && !cfg.ocr_lang.is_empty() {
                opts = opts.ocr_language(&cfg.ocr_lang);
            }
            match st.client.scan_bytes(&png_bytes, &opts).await {
                Ok(page) => {
                    let parsed = map_page_to_blocks(&page, collage_opt.as_ref(), &cfg.dictionaries);
                    let count = parsed.len();
                    *st.blocks.lock().unwrap() = parsed;
                    *st.status.lock().unwrap() = None;
                    let msg = format!(
                        "Переведено блоков: {} за {:.2} сек",
                        count,
                        t0.elapsed().as_secs_f32()
                    );
                    *st.last_scan_info.lock().unwrap() = msg.clone();
                    if let Some(cb) = st.event_cb.lock().unwrap().as_ref() {
                        if let Ok(j) = serde_json::to_string(&serde_json::json!({"event":"status","text":msg})) {
                            cb(&j);
                        }
                    }
                }
                Err(e) => {
                    st.blocks.lock().unwrap().clear();
                    *st.status.lock().unwrap() = Some(format!("Ошибка Lens: {e}"));
                    let msg = format!("Ошибка: {e}");
                    *st.last_scan_info.lock().unwrap() = msg.clone();
                    if let Some(cb) = st.event_cb.lock().unwrap().as_ref() {
                        if let Ok(j) = serde_json::to_string(&serde_json::json!({"event":"status","text":msg})) {
                            cb(&j);
                        }
                    }
                }
            }
            st.busy.store(false, Ordering::SeqCst);
            let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_SCAN_DONE, WPARAM(0), LPARAM(0));
        });
    }
}

unsafe fn register_all_hotkeys(hwnd: HWND, cfg: &AppConfig) {
    let _ = UnregisterHotKey(hwnd, HOTKEY_TOGGLE);
    let _ = UnregisterHotKey(hwnd, HOTKEY_TOGGLE_ALT_T);
    let _ = UnregisterHotKey(hwnd, HOTKEY_REFRESH);

    let _ = RegisterHotKey(hwnd, HOTKEY_TOGGLE, MOD_NOREPEAT, cfg.toggle_vk);
    if cfg.alt_t_enabled {
        let _ = RegisterHotKey(hwnd, HOTKEY_TOGGLE_ALT_T, MOD_ALT | MOD_NOREPEAT, VK_T.0 as u32);
    }
    let _ = RegisterHotKey(hwnd, HOTKEY_REFRESH, MOD_NOREPEAT, cfg.refresh_vk);
}

unsafe extern "system" fn pick_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let mut g = PICK_DRAG.lock().unwrap();
            let ps = g.get_or_insert_with(PickState::default);
            ps.dragging = true;
            ps.start_x = x;
            ps.start_y = y;
            ps.cur_x = x;
            ps.cur_y = y;
            let clone = ps.clone();
            drop(g);
            render_picker(hwnd, &clone);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let mut g = PICK_DRAG.lock().unwrap();
            if let Some(ps) = g.as_mut() {
                if ps.dragging {
                    ps.cur_x = x;
                    ps.cur_y = y;
                    let clone = ps.clone();
                    drop(g);
                    render_picker(hwnd, &clone);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let mut g = PICK_DRAG.lock().unwrap();
            if let Some(ps) = g.take() {
                let rx = ps.start_x.min(x);
                let ry = ps.start_y.min(y);
                let rw = (ps.start_x - x).abs();
                let rh = (ps.start_y - y).abs();
                if rw >= 16 && rh >= 12 {
                    if let Some(st) = OVERLAY_STATE.lock().unwrap().as_ref() {
                        let count = st.config.lock().unwrap().regions.len() + 1;
                        let reg = ScreenRegion {
                            name: format!("Область {}", count),
                            enabled: true,
                            x: rx,
                            y: ry,
                            w: rw,
                            h: rh,
                        };
                        if let Some(cb) = st.event_cb.lock().unwrap().as_ref() {
                            if let Ok(j) = serde_json::to_string(&serde_json::json!({"event":"picked","region":&reg})) {
                                cb(&j);
                            }
                        }
                        *st.picked_region.lock().unwrap() = Some(reg);
                    }
                }
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == 0x1B {
                // ESC
                *PICK_DRAG.lock().unwrap() = None;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn open_picker_window() {
    let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
    let class_name = w!("HI3LensPickerWindow");
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(pick_wnd_proc),
        hInstance: hinstance,
        hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
        lpszClassName: class_name,
        ..Default::default()
    };
    RegisterClassW(&wc);

    let w = GetSystemMetrics(SM_CXSCREEN);
    let h = GetSystemMetrics(SM_CYSCREEN);
    if let Ok(hwnd) = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        class_name,
        w!("HI3 Picker"),
        WS_POPUP,
        0,
        0,
        w,
        h,
        None,
        None,
        hinstance,
        None,
    ) {
        *PICK_DRAG.lock().unwrap() = Some(PickState::default());
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        let _ = SetForegroundWindow(hwnd);
        render_picker(hwnd, &PickState::default());
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            if let Some(state) = OVERLAY_STATE.lock().unwrap().as_ref().cloned() {
                let id = wparam.0 as i32;
                if id == HOTKEY_TOGGLE || id == HOTKEY_TOGGLE_ALT_T {
                    if state.visible.load(Ordering::SeqCst) || state.user_wants_overlay.load(Ordering::SeqCst) {
                        state.user_wants_overlay.store(false, Ordering::SeqCst);
                        *state.preview_regions.lock().unwrap() = None;
                        state.blocks.lock().unwrap().clear();
                        *state.status.lock().unwrap() = None;
                        render_overlay(hwnd, &state);
                    } else {
                        trigger_scan(hwnd, state);
                    }
                } else if id == HOTKEY_REFRESH {
                    trigger_scan(hwnd, state);
                }
            }
            LRESULT(0)
        }
        WM_TRIGGER_SCAN => {
            if let Some(state) = OVERLAY_STATE.lock().unwrap().as_ref().cloned() {
                trigger_scan(hwnd, state);
            }
            LRESULT(0)
        }
        WM_HIDE_OVERLAY => {
            if let Some(state) = OVERLAY_STATE.lock().unwrap().as_ref().cloned() {
                state.user_wants_overlay.store(false, Ordering::SeqCst);
                *state.preview_regions.lock().unwrap() = None;
                state.blocks.lock().unwrap().clear();
                *state.status.lock().unwrap() = None;
                render_overlay(hwnd, &state);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_WINDOW_WATCH {
                if let Some(state) = OVERLAY_STATE.lock().unwrap().as_ref().cloned() {
                    if state.user_wants_overlay.load(Ordering::SeqCst)
                        && !state.busy.load(Ordering::SeqCst)
                        && !state.blocks.lock().unwrap().is_empty()
                    {
                        let should_show = is_bound_window_active(&state);
                        let is_vis = state.visible.load(Ordering::SeqCst);
                        if should_show && !is_vis {
                            let _ = ShowWindow(hwnd, SW_SHOWNA);
                            state.visible.store(true, Ordering::SeqCst);
                        } else if !should_show && is_vis {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            state.visible.store(false, Ordering::SeqCst);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_SHOW_PREVIEW | WM_SCAN_DONE => {
            if let Some(state) = OVERLAY_STATE.lock().unwrap().as_ref().cloned() {
                render_overlay(hwnd, &state);
            }
            LRESULT(0)
        }
        WM_RELOAD_HOTKEYS => {
            if let Some(state) = OVERLAY_STATE.lock().unwrap().as_ref().cloned() {
                let cfg = state.config.lock().unwrap().clone();
                register_all_hotkeys(hwnd, &cfg);
            }
            LRESULT(0)
        }
        WM_START_PICK => {
            open_picker_window();
            LRESULT(0)
        }
        WM_TRAY => {
            if lparam.0 as u32 == WM_RBUTTONUP {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                if let Ok(menu) = CreatePopupMenu() {
                    let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_UI, w!("Открыть настройки"));
                    let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE, w!("Перевести / Скрыть"));
                    let _ = AppendMenuW(menu, MF_STRING, CMD_REFRESH, w!("Обновить перевод"));
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                    let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("Выход"));
                    let _ = SetForegroundWindow(hwnd);
                    let _ = TrackPopupMenu(menu, TPM_BOTTOMALIGN | TPM_LEFTALIGN, pt.x, pt.y, 0, hwnd, None);
                    let _ = DestroyMenu(menu);
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xffff;
            if let Some(state) = OVERLAY_STATE.lock().unwrap().as_ref().cloned() {
                match cmd {
                    CMD_OPEN_UI => {
                        if let Some(cb) = state.open_ui_cb.lock().unwrap().as_ref() {
                            cb();
                        }
                    }
                    CMD_TOGGLE => {
                        if state.visible.load(Ordering::SeqCst) {
                            *state.preview_regions.lock().unwrap() = None;
                            state.blocks.lock().unwrap().clear();
                            *state.status.lock().unwrap() = None;
                            render_overlay(hwnd, &state);
                        } else {
                            trigger_scan(hwnd, state);
                        }
                    }
                    CMD_REFRESH => trigger_scan(hwnd, state),
                    CMD_EXIT => {
                        if let Some(cb) = state.exit_cb.lock().unwrap().as_ref() {
                            cb();
                        }
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn spawn_overlay_thread(state: Arc<SharedRuntime>) {
    *OVERLAY_STATE.lock().unwrap() = Some(Arc::clone(&state));
    std::thread::spawn(move || unsafe {
        let _ = SetProcessDPIAware();

        let mut gdiplus_token: usize = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        GdiplusStartup(&mut gdiplus_token, &input, std::ptr::null_mut());

        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let class_name = w!("HI3LensOverlayWindowV2");

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let w = GetSystemMetrics(SM_CXSCREEN);
        let h = GetSystemMetrics(SM_CYSCREEN);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("HI3 Lens Overlay"),
            WS_POPUP,
            0,
            0,
            w,
            h,
            None,
            None,
            hinstance,
            None,
        )
        .unwrap();

        *state.overlay_hwnd.lock().unwrap() = hwnd.0 as isize;
        let _ = SetTimer(hwnd, TIMER_WINDOW_WATCH, 200, None);
        {
            let cfg = state.config.lock().unwrap().clone();
            register_all_hotkeys(hwnd, &cfg);
        }

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        let tip: Vec<u16> = "HI3 Lens Переводчик (ПКМ — меню, F8 / Alt+T — перевод)"
            .encode_utf16()
            .collect();
        let len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..len].copy_from_slice(&tip[..len]);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(hwnd, TIMER_WINDOW_WATCH);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let _ = UnregisterHotKey(hwnd, HOTKEY_TOGGLE);
        let _ = UnregisterHotKey(hwnd, HOTKEY_TOGGLE_ALT_T);
        let _ = UnregisterHotKey(hwnd, HOTKEY_REFRESH);
        GdiplusShutdown(gdiplus_token);
    });
}
