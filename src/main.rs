#![cfg_attr(windows, windows_subsystem = "windows")]

mod capture;
mod config;
#[cfg(windows)]
mod overlay;
#[cfg(not(windows))]
#[path = "overlay_unix.rs"]
mod overlay;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eframe::egui;
use pinus_egui_kit::chrome::{self, Caption};
use pinus_egui_kit::platform::appearance;
use pinus_egui_kit::platform::backdrop::{self, Backdrop};
use pinus_egui_kit::style;
use pinus_egui_kit::theme::Theme;

use config::{
    default_hi3_dictionary, export_dictionary, import_dictionary, load_config, save_config,
    vk_name, AppConfig, CaptureMode, DictEntry, Dictionary,
};
use overlay::{spawn_overlay_thread, SharedRuntime};

#[derive(PartialEq, Eq)]
enum Tab {
    Main,
    Regions,
    Dictionaries,
    Help,
}

#[cfg(windows)]
fn list_running_windows() -> Vec<(String, String)> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    struct Ctx {
        seen: HashSet<String>,
        items: Vec<(String, String)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL(1);
        }
        let mut title_buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut title_buf);
        if copied <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&title_buf[..copied as usize]);

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut pbuf = [0u16; 512];
            let mut plen = pbuf.len() as u32;
            if QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(pbuf.as_mut_ptr()),
                &mut plen,
            )
            .is_ok()
                && plen > 0
            {
                let full = String::from_utf16_lossy(&pbuf[..plen as usize]);
                if let Some(exe) = std::path::Path::new(&full)
                    .file_name()
                    .and_then(|s| s.to_str())
                {
                    let ctx = &mut *(lparam.0 as *mut Ctx);
                    let key = exe.to_lowercase();
                    if ctx.seen.insert(key) {
                        let short_title: String = title.chars().take(36).collect();
                        ctx.items
                            .push((exe.to_string(), format!("{exe} — {short_title}")));
                    }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        seen: ["hi3_lens_overlay.exe", "bh3.exe"]
            .into_iter()
            .map(String::from)
            .collect(),
        items: vec![
            (
                "auto".to_string(),
                "Авто (окно, активное при нажатии F8)".to_string(),
            ),
            ("BH3.exe".to_string(), "BH3.exe — Honkai Impact 3rd".to_string()),
        ],
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.items
}

#[cfg(not(windows))]
fn list_running_windows() -> Vec<(String, String)> {
    vec![("auto".to_string(), "Авто (активный экран)".to_string())]
}

struct LensGuiApp {
    shared: Arc<SharedRuntime>,
    cfg: AppConfig,
    theme: Theme,
    style_opts: style::Options,
    tab: Tab,
    selected_dict: usize,
    new_dict_name: String,
    new_src: String,
    new_dst: String,
    dict_msg: String,
    windows_list: Vec<(String, String)>,
    should_exit: Arc<AtomicBool>,
    backdrop_applied: bool,
}

impl LensGuiApp {
    fn new(cc: &eframe::CreationContext<'_>, shared: Arc<SharedRuntime>) -> Self {
        setup_fonts(&cc.egui_ctx);

        let dark = appearance::system_prefers_dark().unwrap_or(true);
        let mut theme = appearance::native_preset().theme(dark);
        theme.resolve_system_accent(appearance::system_accent().as_ref());
        theme.apply_backdrop(Backdrop::Mica);
        let style_opts = style::Options::default();
        style::apply(&cc.egui_ctx, &theme, &style_opts);

        let cfg = shared.config.lock().unwrap().clone();
        let should_exit = Arc::new(AtomicBool::new(false));

        let ctx_open = cc.egui_ctx.clone();
        *shared.open_ui_cb.lock().unwrap() = Some(Box::new(move || {
            chrome::raise(&ctx_open, egui::ViewportId::ROOT);
        }));

        let ctx_exit = cc.egui_ctx.clone();
        let flag_exit = Arc::clone(&should_exit);
        *shared.exit_cb.lock().unwrap() = Some(Box::new(move || {
            flag_exit.store(true, Ordering::SeqCst);
            ctx_exit.send_viewport_cmd(egui::ViewportCommand::Close);
        }));

        Self {
            shared,
            cfg,
            theme,
            style_opts,
            tab: Tab::Main,
            selected_dict: 0,
            new_dict_name: String::new(),
            new_src: String::new(),
            new_dst: String::new(),
            dict_msg: String::new(),
            windows_list: list_running_windows(),
            should_exit,
            backdrop_applied: false,
        }
    }

    fn sync_and_save(&self, reload_hotkeys: bool) {
        *self.shared.config.lock().unwrap() = self.cfg.clone();
        save_config(&self.cfg);
        if reload_hotkeys {
            self.shared.reload_hotkeys();
        }
    }
}

impl eframe::App for LensGuiApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.backdrop_applied {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            egui::Color32::from_rgb(24, 24, 28).to_normalized_gamma_f32()
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.backdrop_applied {
            let _ = backdrop::apply(frame, Backdrop::Mica, self.theme.dark);
            self.backdrop_applied = true;
        }

        if let Some(new_reg) = self.shared.picked_region.lock().unwrap().take() {
            self.cfg.regions.push(new_reg);
            self.cfg.capture_mode = CaptureMode::Regions;
            self.sync_and_save(false);
            chrome::raise(&ctx, egui::ViewportId::ROOT);
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.should_exit.load(Ordering::SeqCst)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show_inside(ui, |ui| {
                let caption = Caption::new("HI3 Lens Переводчик");
                chrome::frame(ui, &self.theme, &self.style_opts, &caption);

                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(18, 12))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.tab, Tab::Main, "⚙ Главная");
                            ui.selectable_value(
                                &mut self.tab,
                                Tab::Regions,
                                format!("📐 Мини-области ({})", self.cfg.regions.len()),
                            );
                            ui.selectable_value(
                                &mut self.tab,
                                Tab::Dictionaries,
                                format!("📖 Словари ({})", self.cfg.dictionaries.len()),
                            );
                            ui.selectable_value(&mut self.tab, Tab::Help, "❓ Помощь");
                        });
                        ui.separator();
                        ui.add_space(6.0);

                        egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                            Tab::Main => self.ui_main(ui, &ctx),
                            Tab::Regions => self.ui_regions(ui, &ctx),
                            Tab::Dictionaries => self.ui_dictionaries(ui),
                            Tab::Help => self.ui_help(ui),
                        });
                    });
            });

        #[cfg(not(windows))]
        overlay::draw_unix_viewports(&ctx, &self.shared);

        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

impl LensGuiApp {
    fn ui_main(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let info = self.shared.last_scan_info.lock().unwrap().clone();
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("Быстрое управление").strong().size(15.0));
            ui.label(format!("Статус: {info}"));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("▶ Перевести экран сейчас").clicked() {
                    self.shared.trigger_scan_now();
                }
                if ui.button("🙈 Скрыть плашки").clicked() {
                    self.shared.hide_overlay_now();
                }
                if ui.button("🔽 Свернуть в трей").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                }
                if ui.button("❌ Выйти").clicked() {
                    self.should_exit.store(true, Ordering::SeqCst);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });

        ui.add_space(10.0);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("Режим захвата").strong().size(15.0));
            let mut changed = false;
            changed |= ui
                .radio_value(
                    &mut self.cfg.capture_mode,
                    CaptureMode::WholeScreen,
                    "Весь экран — переводит все кнопки, меню и диалоги на экране сразу",
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut self.cfg.capture_mode,
                    CaptureMode::Regions,
                    "Мини-области — склеивает ваши зоны (до 10+ шт.) в один скрин",
                )
                .changed();
            ui.label(
                egui::RichText::new(
                    "Совет: для меню удобнее «Весь экран», а для сюжета/чата — «Мини-области», чтобы 3D-фон не мешал.",
                )
                .weak(),
            );
            if changed {
                self.sync_and_save(false);
            }
        });

        ui.add_space(10.0);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("Привязка к окну игры").strong().size(15.0));
            let mut changed = false;
            changed |= ui
                .checkbox(
                    &mut self.cfg.bind_window_enabled,
                    "Скрывать плашки при сворачивании или переключении окна (Alt+Tab)",
                )
                .changed();

            ui.horizontal(|ui| {
                ui.label("Окно / процесс:");
                let current_label = self
                    .windows_list
                    .iter()
                    .find(|(exe, _)| exe.eq_ignore_ascii_case(&self.cfg.bind_process_name))
                    .map(|(_, l)| l.clone())
                    .unwrap_or_else(|| self.cfg.bind_process_name.clone());

                egui::ComboBox::from_id_salt("bind_proc")
                    .width(320.0)
                    .selected_text(current_label)
                    .show_ui(ui, |ui| {
                        for (exe, label) in &self.windows_list {
                            if ui
                                .selectable_value(
                                    &mut self.cfg.bind_process_name,
                                    exe.clone(),
                                    label,
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
                if ui.button("🔄 Обновить окна").clicked() {
                    self.windows_list = list_running_windows();
                }
            });
            if changed {
                self.sync_and_save(false);
            }
        });

        ui.add_space(10.0);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("Языки и горячие клавиши").strong().size(15.0));
            let mut changed_hk = false;
            let mut changed_lang = false;

            ui.horizontal(|ui| {
                ui.label("Язык в игре:");
                egui::ComboBox::from_id_salt("ocr_lang")
                    .selected_text(&self.cfg.ocr_lang)
                    .show_ui(ui, |ui| {
                        for (code, label) in [
                            ("en", "en — Английский"),
                            ("auto", "auto — Автоопределение"),
                            ("ja", "ja — Японский"),
                            ("zh-CN", "zh-CN — Китайский"),
                            ("ko", "ko — Корейский"),
                        ] {
                            if ui
                                .selectable_value(&mut self.cfg.ocr_lang, code.into(), label)
                                .changed()
                            {
                                changed_lang = true;
                            }
                        }
                    });

                ui.add_space(16.0);
                ui.label("Переводить на:");
                egui::ComboBox::from_id_salt("target_lang")
                    .selected_text(&self.cfg.target_lang)
                    .show_ui(ui, |ui| {
                        for (code, label) in [
                            ("ru", "ru — Русский"),
                            ("uk", "uk — Украинский"),
                            ("en", "en — Английский"),
                        ] {
                            if ui
                                .selectable_value(&mut self.cfg.target_lang, code.into(), label)
                                .changed()
                            {
                                changed_lang = true;
                            }
                        }
                    });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Клавиша Вкл/Выкл:");
                egui::ComboBox::from_id_salt("hk_toggle")
                    .selected_text(vk_name(self.cfg.toggle_vk))
                    .show_ui(ui, |ui| {
                        for vk in 0x70u32..=0x7Bu32 {
                            if ui
                                .selectable_value(&mut self.cfg.toggle_vk, vk, vk_name(vk))
                                .changed()
                            {
                                changed_hk = true;
                            }
                        }
                    });

                ui.add_space(12.0);
                if ui
                    .checkbox(&mut self.cfg.alt_t_enabled, "Также Alt + T")
                    .changed()
                {
                    changed_hk = true;
                }

                ui.add_space(12.0);
                ui.label("Обновить экран:");
                egui::ComboBox::from_id_salt("hk_refresh")
                    .selected_text(vk_name(self.cfg.refresh_vk))
                    .show_ui(ui, |ui| {
                        for vk in 0x70u32..=0x7Bu32 {
                            if ui
                                .selectable_value(&mut self.cfg.refresh_vk, vk, vk_name(vk))
                                .changed()
                            {
                                changed_hk = true;
                            }
                        }
                    });
            });

            if changed_hk || changed_lang {
                self.sync_and_save(changed_hk);
            }
        });

        ui.add_space(10.0);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("Внешний вид плашек").strong().size(15.0));
            let mut changed = false;
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.cfg.overlay_alpha, 120..=255)
                        .text("Непрозрачность фона"),
                )
                .changed();
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.cfg.font_scale, 0.50..=1.60)
                        .text("Модификатор шрифта (от размера текста API)"),
                )
                .changed();
            if changed {
                self.sync_and_save(false);
            }
        });
    }

    fn ui_regions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(
            egui::RichText::new(
                "Добавьте до 10+ мини-областей (например: 1 — диалог снизу, 2 — имя говорящего, 3 — описание скилла).\nВ режиме «Мини-области» они склеиваются в ОДИН скриншот и переводятся одним запросом.",
            )
            .weak(),
        );
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            if ui.button("➕ Выделить новую область на экране").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.shared.start_region_pick();
            }
            if ui.button("👁 Показать рамки на экране").clicked() {
                self.shared.show_regions_preview(self.cfg.regions.clone());
            }
            if ui.button("🙈 Скрыть рамки").clicked() {
                self.shared.hide_overlay_now();
            }
        });

        ui.add_space(8.0);
        let mut to_remove: Option<usize> = None;
        let mut changed = false;

        for (idx, reg) in self.cfg.regions.iter_mut().enumerate() {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(&mut reg.enabled, format!("#{}", idx + 1))
                        .changed()
                    {
                        changed = true;
                    }
                    if ui.text_edit_singleline(&mut reg.name).changed() {
                        changed = true;
                    }
                    ui.label(format!("X:{} Y:{} ({}x{})", reg.x, reg.y, reg.w, reg.h));
                    if ui.button("🗑").clicked() {
                        to_remove = Some(idx);
                    }
                });
            });
        }

        if let Some(i) = to_remove {
            self.cfg.regions.remove(i);
            changed = true;
        }
        if changed {
            self.sync_and_save(false);
        }
    }

    fn ui_dictionaries(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(
                "Словари заменяют имена и термины после перевода (например: Herrscher → Херршер, Schicksal → Шиксал).",
            )
            .weak(),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            if ui.button("📥 Импорт словаря (.txt / .json / MORT)").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Словари", &["txt", "json", "csv", "tsv"])
                    .pick_file()
                {
                    match import_dictionary(&path) {
                        Ok(d) => {
                            let cnt = d.entries.len();
                            self.cfg.dictionaries.push(d);
                            self.selected_dict = self.cfg.dictionaries.len() - 1;
                            self.sync_and_save(false);
                            self.dict_msg = format!("Импортировано записей: {cnt}");
                        }
                        Err(e) => self.dict_msg = e,
                    }
                }
            }

            if ui.button("📤 Экспорт текущего").clicked() {
                if let Some(dict) = self.cfg.dictionaries.get(self.selected_dict) {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name(format!("{}.txt", dict.name))
                        .add_filter("Текст (слово = перевод)", &["txt"])
                        .add_filter("JSON", &["json"])
                        .save_file()
                    {
                        match export_dictionary(dict, &path) {
                            Ok(()) => self.dict_msg = "Словарь экспортирован.".into(),
                            Err(e) => self.dict_msg = format!("Ошибка экспорта: {e}"),
                        }
                    }
                }
            }

            if ui.button("✨ Загрузить пример HI3").clicked() {
                self.cfg.dictionaries.push(default_hi3_dictionary());
                self.selected_dict = self.cfg.dictionaries.len() - 1;
                self.sync_and_save(false);
                self.dict_msg = "Добавлен базовый словарь Honkai Impact 3rd.".into();
            }
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Новый словарь:");
            ui.text_edit_singleline(&mut self.new_dict_name);
            if ui.button("➕ Создать").clicked() && !self.new_dict_name.trim().is_empty() {
                self.cfg.dictionaries.push(Dictionary {
                    name: self.new_dict_name.trim().to_string(),
                    enabled: true,
                    entries: Vec::new(),
                });
                self.new_dict_name.clear();
                self.selected_dict = self.cfg.dictionaries.len() - 1;
                self.sync_and_save(false);
            }
        });

        if !self.dict_msg.is_empty() {
            ui.label(egui::RichText::new(&self.dict_msg).color(egui::Color32::LIGHT_BLUE));
        }

        ui.separator();
        if self.cfg.dictionaries.is_empty() {
            ui.label("Нет словарей. Создайте новый или нажмите «Загрузить пример HI3».");
            return;
        }
        if self.selected_dict >= self.cfg.dictionaries.len() {
            self.selected_dict = 0;
        }

        let mut changed = false;
        let mut del_dict = false;
        ui.horizontal(|ui| {
            for (i, d) in self.cfg.dictionaries.iter().enumerate() {
                if ui
                    .selectable_label(self.selected_dict == i, &d.name)
                    .clicked()
                {
                    self.selected_dict = i;
                }
            }
        });

        ui.add_space(4.0);
        if let Some(dict) = self.cfg.dictionaries.get_mut(self.selected_dict) {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut dict.enabled, "Словарь включён").changed() {
                    changed = true;
                }
                if ui.button("🗑 Удалить этот словарь").clicked() {
                    del_dict = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Что менять:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_src)
                        .hint_text("Например: Herrscher"),
                );
                ui.label("→");
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_dst)
                        .hint_text("Например: Херршер"),
                );
                if ui.button("Добавить").clicked()
                    && !self.new_src.trim().is_empty()
                    && !self.new_dst.trim().is_empty()
                {
                    dict.entries.push(DictEntry {
                        src: self.new_src.trim().to_string(),
                        dst: self.new_dst.trim().to_string(),
                        case_sensitive: false,
                    });
                    self.new_src.clear();
                    self.new_dst.clear();
                    changed = true;
                }
            });

            ui.add_space(6.0);
            let mut del_entry: Option<usize> = None;
            for (idx, e) in dict.entries.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    if ui.text_edit_singleline(&mut e.src).changed() {
                        changed = true;
                    }
                    ui.label("→");
                    if ui.text_edit_singleline(&mut e.dst).changed() {
                        changed = true;
                    }
                    if ui.button("✖").clicked() {
                        del_entry = Some(idx);
                    }
                });
            }
            if let Some(idx) = del_entry {
                dict.entries.remove(idx);
                changed = true;
            }
        }

        if del_dict {
            self.cfg.dictionaries.remove(self.selected_dict);
            self.selected_dict = 0;
            changed = true;
        }
        if changed {
            self.sync_and_save(false);
        }
    }

    fn ui_help(&self, ui: &mut egui::Ui) {
        ui.heading("Как пользоваться за 30 секунд");
        ui.add_space(6.0);
        ui.label("1. Программа запускается от администратора, чтобы горячие клавиши работали даже поверх игр.");
        ui.label("2. Запустите Honkai Impact 3rd (лучше в режиме без рамки / Borderless).");
        ui.label("3. Нажмите F8 (или Alt + T) — весь экран переведётся прямо поверх английских кнопок. Повторное нажатие скрывает плашки.");
        ui.label("4. Нажмите F9 — сразу обновить перевод для нового диалога или меню.");
        ui.label("5. При сворачивании игры или Alt+Tab плашки автоматически прячутся и возвращаются обратно в игре.");
        ui.add_space(10.0);
        ui.heading("Зачем нужны Мини-области?");
        ui.label("• Можно выделить от 1 до 10+ нужных зон во вкладке «Мини-области».");
        ui.label("• При нажатии F8 они склеиваются в ОДИН компактный коллаж и отправляются в Google Lens одним запросом.");
        ui.add_space(10.0);
        ui.heading("Форматы импорта словарей");
        ui.label("• Текстовый (.txt):  Herrscher = Херршер   или   Schicksal -> Шиксал");
        ui.label("• Словари MORT (.txt):  /s + оригинал + перевод с новой строки");
        ui.label("• JSON:  {\"Herrscher\": \"Херршер\"}");
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("sysfont".to_owned(), egui::FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "sysfont".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "sysfont".to_owned());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn main() -> eframe::Result<()> {
    let cfg = load_config();
    let shared = SharedRuntime::new(cfg);
    spawn_overlay_thread(Arc::clone(&shared));

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([780.0, 600.0])
            .with_min_inner_size([640.0, 460.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_title("HI3 Lens Переводчик"),
        ..Default::default()
    };

    eframe::run_native(
        "HI3 Lens Переводчик",
        options,
        Box::new(move |cc| Ok(Box::new(LensGuiApp::new(cc, shared)))),
    )
}
