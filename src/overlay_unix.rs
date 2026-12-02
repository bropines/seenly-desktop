use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrome_lens_ocr::{LensClient, ScanOptions};
use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::capture::{
    build_regions_collage, capture_screen_rgba, encode_png, map_page_to_blocks, OverlayBlock,
};
use crate::config::{AppConfig, CaptureMode, ScreenRegion};

pub struct SharedRuntime {
    pub config: Mutex<AppConfig>,
    pub blocks: Mutex<Vec<OverlayBlock>>,
    pub status: Mutex<Option<String>>,
    pub preview_regions: Mutex<Option<Vec<ScreenRegion>>>,
    pub picked_region: Mutex<Option<ScreenRegion>>,
    pub visible: AtomicBool,
    pub picking: AtomicBool,
    pub busy: AtomicBool,
    pub last_scan_info: Mutex<String>,
    pub open_ui_cb: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pub exit_cb: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pub rt: tokio::runtime::Runtime,
    pub client: LensClient,
    pub pick_drag: Mutex<Option<(egui::Pos2, egui::Pos2)>>,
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
            picking: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            last_scan_info: Mutex::new("Готов к работе. Нажмите F8 или кнопку выше.".into()),
            open_ui_cb: Mutex::new(None),
            exit_cb: Mutex::new(None),
            rt,
            client: LensClient::new(None),
            pick_drag: Mutex::new(None),
        })
    }

    pub fn reload_hotkeys(&self) {}

    pub fn trigger_scan_now(self: &Arc<Self>) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.preview_regions.lock().unwrap() = None;
        self.blocks.lock().unwrap().clear();
        *self.status.lock().unwrap() = Some("Перевод экрана...".into());
        self.visible.store(true, Ordering::SeqCst);

        let st = Arc::clone(self);
        self.rt.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            let cap = unsafe { capture_screen_rgba() };
            let (full_img, full_w, full_h) = match cap {
                Ok(v) => v,
                Err(e) => {
                    *st.status.lock().unwrap() = Some(format!("Ошибка захвата: {e}"));
                    *st.last_scan_info.lock().unwrap() = format!("Ошибка захвата: {e}");
                    st.busy.store(false, Ordering::SeqCst);
                    return;
                }
            };

            let cfg = st.config.lock().unwrap().clone();
            let (png_bytes, collage_opt) = match cfg.capture_mode {
                CaptureMode::Regions => {
                    match build_regions_collage(&full_img, full_w, full_h, &cfg.regions) {
                        Ok(col) => {
                            let bytes = col.png_bytes.clone();
                            (bytes, Some(col))
                        }
                        Err(e) => {
                            *st.status.lock().unwrap() = Some(e.clone());
                            *st.last_scan_info.lock().unwrap() = e;
                            st.busy.store(false, Ordering::SeqCst);
                            return;
                        }
                    }
                }
                CaptureMode::WholeScreen => match encode_png(&full_img) {
                    Ok(b) => (b, None),
                    Err(e) => {
                        *st.status.lock().unwrap() = Some(format!("Ошибка PNG: {e}"));
                        st.busy.store(false, Ordering::SeqCst);
                        return;
                    }
                },
            };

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
                    *st.last_scan_info.lock().unwrap() = format!(
                        "Переведено блоков: {} за {:.2} сек",
                        count,
                        t0.elapsed().as_secs_f32()
                    );
                }
                Err(e) => {
                    st.blocks.lock().unwrap().clear();
                    *st.status.lock().unwrap() = Some(format!("Ошибка Lens: {e}"));
                    *st.last_scan_info.lock().unwrap() = format!("Ошибка: {e}");
                }
            }
            st.busy.store(false, Ordering::SeqCst);
        });
    }

    pub fn hide_overlay_now(&self) {
        *self.preview_regions.lock().unwrap() = None;
        self.blocks.lock().unwrap().clear();
        *self.status.lock().unwrap() = None;
        self.visible.store(false, Ordering::SeqCst);
    }

    pub fn show_regions_preview(&self, regions: Vec<ScreenRegion>) {
        *self.preview_regions.lock().unwrap() = Some(regions);
        self.visible.store(true, Ordering::SeqCst);
    }

    pub fn start_region_pick(&self) {
        *self.pick_drag.lock().unwrap() = None;
        self.picking.store(true, Ordering::SeqCst);
    }
}

fn vk_to_code(vk: u32) -> Code {
    match vk {
        0x70 => Code::F1,
        0x71 => Code::F2,
        0x72 => Code::F3,
        0x73 => Code::F4,
        0x74 => Code::F5,
        0x75 => Code::F6,
        0x76 => Code::F7,
        0x77 => Code::F8,
        0x78 => Code::F9,
        0x79 => Code::F10,
        0x7A => Code::F11,
        0x7B => Code::F12,
        _ => Code::F8,
    }
}

pub fn spawn_overlay_thread(state: Arc<SharedRuntime>) {
    std::thread::spawn(move || {
        let Ok(manager) = GlobalHotKeyManager::new() else {
            return;
        };
        let cfg = state.config.lock().unwrap().clone();
        let hk_toggle = HotKey::new(None, vk_to_code(cfg.toggle_vk));
        let hk_alt_t = HotKey::new(Some(Modifiers::ALT), Code::KeyT);
        let hk_refresh = HotKey::new(None, vk_to_code(cfg.refresh_vk));

        let _ = manager.register(hk_toggle);
        if cfg.alt_t_enabled {
            let _ = manager.register(hk_alt_t);
        }
        let _ = manager.register(hk_refresh);

        let rx = GlobalHotKeyEvent::receiver();
        loop {
            if let Ok(ev) = rx.recv() {
                if ev.state == HotKeyState::Pressed {
                    if ev.id == hk_toggle.id() || ev.id == hk_alt_t.id() {
                        if state.visible.load(Ordering::SeqCst) {
                            state.hide_overlay_now();
                        } else {
                            state.trigger_scan_now();
                        }
                    } else if ev.id == hk_refresh.id() {
                        state.trigger_scan_now();
                    }
                }
            }
        }
    });
}

pub fn draw_unix_viewports(ctx: &egui::Context, shared: &Arc<SharedRuntime>) {
    if shared.visible.load(Ordering::SeqCst) {
        let st = Arc::clone(shared);
        ctx.show_viewport_deferred(
            egui::ViewportId::from_hash_of("hi3_unix_overlay"),
            egui::ViewportBuilder::default()
                .with_title("HI3 Overlay")
                .with_decorations(false)
                .with_transparent(true)
                .with_always_on_top()
                .with_mouse_passthrough(true)
                .with_fullscreen(true),
            move |ctx, _| {
                let blocks = st.blocks.lock().unwrap().clone();
                let status = st.status.lock().unwrap().clone();
                let preview = st.preview_regions.lock().unwrap().clone();
                let cfg = st.config.lock().unwrap().clone();

                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let rect = ui.ctx().content_rect();
                        let w_total = rect.width().max(1.0);
                        let h_total = rect.height().max(1.0);
                        let painter = ui.painter();

                        if let Some(regs) = &preview {
                            for (idx, r) in regs.iter().enumerate() {
                                if !r.enabled {
                                    continue;
                                }
                                let rr = egui::Rect::from_min_size(
                                    egui::pos2(r.x as f32, r.y as f32),
                                    egui::vec2(r.w as f32, r.h as f32),
                                );
                                painter.rect_filled(
                                    rr,
                                    4.0,
                                    egui::Color32::from_rgba_unmultiplied(56, 189, 248, 35),
                                );
                                painter.rect_stroke(
                                    rr,
                                    4.0,
                                    egui::Stroke::new(2.0, egui::Color32::from_rgb(56, 189, 248)),
                                    egui::StrokeKind::Inside,
                                );
                                painter.text(
                                    rr.min + egui::vec2(6.0, 4.0),
                                    egui::Align2::LEFT_TOP,
                                    format!("#{} {}", idx + 1, r.name),
                                    egui::FontId::proportional(14.0),
                                    egui::Color32::WHITE,
                                );
                            }
                        }

                        if let Some(s) = &status {
                            let badge = egui::Rect::from_min_size(
                                egui::pos2(16.0, 16.0),
                                egui::vec2(280.0, 36.0),
                            );
                            painter.rect_filled(
                                badge,
                                8.0,
                                egui::Color32::from_rgba_unmultiplied(12, 14, 22, cfg.overlay_alpha),
                            );
                            painter.text(
                                badge.center(),
                                egui::Align2::CENTER_CENTER,
                                s,
                                egui::FontId::proportional(15.0),
                                egui::Color32::WHITE,
                            );
                        }

                        let mut placed: Vec<(egui::Rect, String, f32)> = Vec::new();
                        for b in &blocks {
                            let px = b.x * w_total;
                            let py = b.y * h_total;
                            let pw = (b.w * w_total).max(36.0);
                            let ph = (b.h * h_total).max(18.0);
                            let approx_h = ph / (b.line_count.max(1) as f32);
                            let font_px = (approx_h * 0.72 * cfg.font_scale).clamp(10.0, 32.0);

                            let wrap_w = if b.line_count == 1 {
                                (w_total * 0.45).max(pw + 16.0)
                            } else {
                                (pw + 24.0).max(160.0)
                            };
                            let galley = painter.layout(
                                b.text.clone(),
                                egui::FontId::proportional(font_px),
                                egui::Color32::from_rgb(248, 250, 255),
                                wrap_w,
                            );
                            let box_w = (pw + 16.0).max(galley.size().x + 16.0);
                            let box_h = (ph + 2.0).max(galley.size().y + 6.0);
                            let rx = (px - 6.0).clamp(2.0, (w_total - box_w - 4.0).max(2.0));
                            let ry = (py - 1.0).clamp(2.0, (h_total - box_h - 4.0).max(2.0));
                            placed.push((
                                egui::Rect::from_min_size(
                                    egui::pos2(rx, ry),
                                    egui::vec2(box_w, box_h),
                                ),
                                b.text.clone(),
                                font_px,
                            ));
                        }

                        placed.sort_by(|a, b| {
                            a.0.min.y
                                .total_cmp(&b.0.min.y)
                                .then(a.0.min.x.total_cmp(&b.0.min.x))
                        });
                        for i in 0..placed.len() {
                            let mut r = placed[i].0;
                            for j in 0..i {
                                let p = placed[j].0;
                                if r.min.x < p.max.x - 2.0
                                    && r.max.x > p.min.x + 2.0
                                    && r.min.y < p.max.y + 3.0
                                    && r.max.y > p.min.y
                                {
                                    let dy = (p.max.y + 3.0) - r.min.y;
                                    r = r.translate(egui::vec2(0.0, dy));
                                }
                            }
                            placed[i].0 = r;
                        }

                        for (r, txt, fpx) in placed {
                            painter.rect_filled(
                                r,
                                6.0,
                                egui::Color32::from_rgba_unmultiplied(12, 14, 22, cfg.overlay_alpha),
                            );
                            painter.rect_stroke(
                                r,
                                6.0,
                                egui::Stroke::new(
                                    1.0,
                                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 65),
                                ),
                                egui::StrokeKind::Inside,
                            );
                            let galley = painter.layout(
                                txt,
                                egui::FontId::proportional(fpx),
                                egui::Color32::from_rgb(248, 250, 255),
                                r.width() - 14.0,
                            );
                            painter.galley(
                                r.min + egui::vec2(7.0, 3.0),
                                galley,
                                egui::Color32::from_rgb(248, 250, 255),
                            );
                        }
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
            },
        );
    }

    if shared.picking.load(Ordering::SeqCst) {
        let st = Arc::clone(shared);
        ctx.show_viewport_deferred(
            egui::ViewportId::from_hash_of("hi3_unix_picker"),
            egui::ViewportBuilder::default()
                .with_title("HI3 Picker")
                .with_decorations(false)
                .with_transparent(true)
                .with_always_on_top()
                .with_fullscreen(true),
            move |ctx, _| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let rect = ui.ctx().content_rect();
                        let resp = ui.allocate_rect(rect, egui::Sense::drag());
                        let painter = ui.painter();
                        painter.rect_filled(
                            rect,
                            0.0,
                            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 95),
                        );
                        painter.text(
                            egui::pos2(rect.center().x, 36.0),
                            egui::Align2::CENTER_CENTER,
                            "Выделите мышкой область на экране (ESC — отмена)",
                            egui::FontId::proportional(18.0),
                            egui::Color32::WHITE,
                        );

                        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                            *st.pick_drag.lock().unwrap() = None;
                            st.picking.store(false, Ordering::SeqCst);
                        }

                        if resp.drag_started() {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                *st.pick_drag.lock().unwrap() = Some((pos, pos));
                            }
                        }
                        if resp.dragged() {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                if let Some(pair) = st.pick_drag.lock().unwrap().as_mut() {
                                    pair.1 = pos;
                                }
                            }
                        }
                        if resp.drag_stopped() {
                            if let Some((a, b)) = st.pick_drag.lock().unwrap().take() {
                                let rx = a.x.min(b.x) as i32;
                                let ry = a.y.min(b.y) as i32;
                                let rw = (a.x - b.x).abs() as i32;
                                let rh = (a.y - b.y).abs() as i32;
                                if rw >= 16 && rh >= 12 {
                                    let count = st.config.lock().unwrap().regions.len() + 1;
                                    *st.picked_region.lock().unwrap() = Some(ScreenRegion {
                                        name: format!("Область {count}"),
                                        enabled: true,
                                        x: rx,
                                        y: ry,
                                        w: rw,
                                        h: rh,
                                    });
                                }
                            }
                            st.picking.store(false, Ordering::SeqCst);
                        }

                        if let Some((a, b)) = *st.pick_drag.lock().unwrap() {
                            let sel = egui::Rect::from_two_pos(a, b);
                            painter.rect_filled(
                                sel,
                                2.0,
                                egui::Color32::from_rgba_unmultiplied(56, 189, 248, 50),
                            );
                            painter.rect_stroke(
                                sel,
                                2.0,
                                egui::Stroke::new(2.5, egui::Color32::from_rgb(56, 189, 248)),
                                egui::StrokeKind::Inside,
                            );
                        }
                    });
            },
        );
    }
}
