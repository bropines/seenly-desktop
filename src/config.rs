use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureMode {
    WholeScreen,
    Regions,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScreenRegion {
    pub name: String,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DictEntry {
    pub src: String,
    pub dst: String,
    #[serde(default)]
    pub case_sensitive: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dictionary {
    pub name: String,
    pub enabled: bool,
    pub entries: Vec<DictEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    pub ocr_lang: String,
    pub target_lang: String,
    pub capture_mode: CaptureMode,
    pub regions: Vec<ScreenRegion>,
    pub toggle_vk: u32,
    pub alt_t_enabled: bool,
    pub refresh_vk: u32,
    pub overlay_alpha: u8,
    pub font_scale: f32,
    pub dictionaries: Vec<Dictionary>,
    pub start_minimized: bool,
    #[serde(default = "default_true")]
    pub bind_window_enabled: bool,
    #[serde(default = "default_bind_proc")]
    pub bind_process_name: String,
}

fn default_true() -> bool {
    true
}

fn default_bind_proc() -> String {
    "auto".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ocr_lang: "en".to_string(),
            target_lang: "ru".to_string(),
            capture_mode: CaptureMode::WholeScreen,
            regions: vec![
                ScreenRegion {
                    name: "Диалоги снизу (пример 1920x1080)".to_string(),
                    enabled: true,
                    x: 260,
                    y: 780,
                    w: 1400,
                    h: 240,
                },
            ],
            toggle_vk: 0x77, // VK_F8
            alt_t_enabled: true,
            refresh_vk: 0x78, // VK_F9
            overlay_alpha: 238,
            font_scale: 1.0,
            dictionaries: vec![default_hi3_dictionary()],
            start_minimized: false,
            bind_window_enabled: true,
            bind_process_name: "auto".to_string(),
        }
    }
}

pub fn default_hi3_dictionary() -> Dictionary {
    let pairs = [
        ("Schicksal", "Шиксал"),
        ("Anti-Entropy", "Анти-Энтропия"),
        ("World Serpent", "Мировой Змей"),
        ("Herrscher", "Херршер"),
        ("Stigmata", "Стигматы"),
        ("Stigma", "Стигма"),
        ("Valkyries", "Валькирии"),
        ("Valkyrie", "Валькирия"),
        ("Hyperion", "Гиперион"),
        ("Honkai", "Хонкай"),
        ("Flame-Chasers", "Охотники за Пламенем"),
        ("Sea of Quanta", "Море Квантов"),
        ("Imaginary Tree", "Воображаемое Древо"),
        ("Kiana", "Киана"),
        ("Raiden Mei", "Райдэн Мэй"),
        ("Bronya", "Броня"),
        ("Theresa", "Тереза"),
        ("Himeko", "Химеко"),
        ("Fu Hua", "Фу Хуа"),
        ("Seele", "Сееле"),
        ("Durandal", "Дюрандаль"),
        ("Elysia", "Элизия"),
        ("Armada", "Армада"),
        ("Dorm", "Общежитие"),
        ("Supply", "Снабжение"),
        ("Equip", "Снаряжение"),
        ("AstralOp", "АстралОп"),
    ];
    Dictionary {
        name: "Honkai Impact 3rd (Базовый)".to_string(),
        enabled: true,
        entries: pairs
            .into_iter()
            .map(|(s, d)| DictEntry {
                src: s.to_string(),
                dst: d.to_string(),
                case_sensitive: false,
            })
            .collect(),
    }
}

pub fn config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("seenly_desktop_config.json");
        }
    }
    PathBuf::from("seenly_desktop_config.json")
}

pub fn load_config() -> AppConfig {
    let p = config_path();
    if let Ok(data) = std::fs::read_to_string(&p) {
        if let Ok(cfg) = serde_json::from_str::<AppConfig>(&data) {
            return cfg;
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) {
    let p = config_path();
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(p, json);
    }
}

pub fn apply_dictionaries(input: &str, dicts: &[Dictionary]) -> String {
    let mut out = input.to_string();
    for dict in dicts {
        if !dict.enabled {
            continue;
        }
        for entry in &dict.entries {
            if entry.src.is_empty() || entry.dst.is_empty() {
                continue;
            }
            if entry.case_sensitive {
                if out.contains(&entry.src) {
                    out = out.replace(&entry.src, &entry.dst);
                }
            } else {
                out = replace_case_insensitive(&out, &entry.src, &entry.dst);
            }
        }
    }
    out
}

fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    let lower_h = haystack.to_lowercase();
    let lower_n = needle.to_lowercase();
    if !lower_h.contains(&lower_n) {
        return haystack.to_string();
    }
    // Safe fallback if lowercase changes byte lengths
    if lower_h.len() != haystack.len() {
        return haystack.replace(needle, replacement);
    }
    let mut result = String::with_capacity(haystack.len());
    let mut i = 0;
    let bytes_h = lower_h.as_bytes();
    let bytes_n = lower_n.as_bytes();
    while i < haystack.len() {
        if i + bytes_n.len() <= haystack.len() && &bytes_h[i..i + bytes_n.len()] == bytes_n {
            result.push_str(replacement);
            i += bytes_n.len();
        } else {
            let ch = haystack[i..].chars().next().unwrap();
            result.push(ch);
            i += ch.len_utf8();
        }
    }
    result
}

pub fn import_dictionary(path: &Path) -> Result<Dictionary, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("Не удалось прочитать файл: {e}"))?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Импорт")
        .to_string();

    // 1. Try JSON Dictionary
    if let Ok(dict) = serde_json::from_str::<Dictionary>(&raw) {
        return Ok(dict);
    }
    // 2. Try JSON map {"src": "dst"}
    if let Ok(map) = serde_json::from_str::<std::collections::BTreeMap<String, String>>(&raw) {
        let entries = map
            .into_iter()
            .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
            .map(|(k, v)| DictEntry {
                src: k,
                dst: v,
                case_sensitive: false,
            })
            .collect();
        return Ok(Dictionary {
            name,
            enabled: true,
            entries,
        });
    }

    // 3. Try MORT format (/s\nsrc\ndst) or line-based (=, ->, \t, ;)
    let mut entries = Vec::new();
    let lines: Vec<&str> = raw.lines().map(|l| l.trim()).collect();
    if lines.iter().any(|l| *l == "/s") {
        let mut i = 0;
        while i < lines.len() {
            if lines[i] == "/s" && i + 2 < lines.len() {
                let s = lines[i + 1];
                let d = lines[i + 2];
                if !s.is_empty() && !d.is_empty() {
                    entries.push(DictEntry {
                        src: s.to_string(),
                        dst: d.to_string(),
                        case_sensitive: false,
                    });
                }
                i += 3;
            } else {
                i += 1;
            }
        }
    } else {
        for line in lines {
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let pair = line
                .split_once("->")
                .or_else(|| line.split_once('\t'))
                .or_else(|| line.split_once('='))
                .or_else(|| line.split_once(';'));
            if let Some((s, d)) = pair {
                let s = s.trim();
                let d = d.trim();
                if !s.is_empty() && !d.is_empty() {
                    entries.push(DictEntry {
                        src: s.to_string(),
                        dst: d.to_string(),
                        case_sensitive: false,
                    });
                }
            }
        }
    }

    if entries.is_empty() {
        return Err("В файле не найдено записей. Поддерживаются: JSON, 'слово = перевод', 'слово -> перевод', TAB, ; или MORT (/s).".into());
    }

    Ok(Dictionary {
        name,
        enabled: true,
        entries,
    })
}

pub fn export_dictionary(dict: &Dictionary, path: &Path) -> Result<(), String> {
    if path.extension().and_then(|e| e.to_str()) == Some("txt") {
        let mut out = String::new();
        for e in &dict.entries {
            out.push_str(&format!("{} = {}\n", e.src, e.dst));
        }
        std::fs::write(path, out).map_err(|e| e.to_string())
    } else {
        let json = serde_json::to_string_pretty(dict).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }
}

pub fn vk_name(vk: u32) -> &'static str {
    match vk {
        0x70 => "F1",
        0x71 => "F2",
        0x72 => "F3",
        0x73 => "F4",
        0x74 => "F5",
        0x75 => "F6",
        0x76 => "F7",
        0x77 => "F8",
        0x78 => "F9",
        0x79 => "F10",
        0x7A => "F11",
        0x7B => "F12",
        _ => "F8",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apply_dictionaries_case_insensitive_and_disabled() {
        let mut d = default_hi3_dictionary();
        let out = apply_dictionaries("The herrscher of Schicksal", std::slice::from_ref(&d));
        assert_eq!(out, "The Херршер of Шиксал");

        d.enabled = false;
        let out2 = apply_dictionaries("The herrscher of Schicksal", &[d]);
        assert_eq!(out2, "The herrscher of Schicksal");
    }

    #[test]
    fn test_import_mort_and_txt_and_json() {
        let dir = std::env::temp_dir();
        let mort_p = dir.join("hi3_test_mort.txt");
        std::fs::write(&mort_p, "/s\nHerrscher\nХерршер\n\n/s\nBronya\nБроня\n").unwrap();
        let d1 = import_dictionary(&mort_p).unwrap();
        assert_eq!(d1.entries.len(), 2);
        assert_eq!(d1.entries[0].src, "Herrscher");
        assert_eq!(d1.entries[1].dst, "Броня");
        let _ = std::fs::remove_file(&mort_p);

        let txt_p = dir.join("hi3_test_txt.txt");
        std::fs::write(&txt_p, "Schicksal = Шиксал\nStigmata -> Стигматы\n").unwrap();
        let d2 = import_dictionary(&txt_p).unwrap();
        assert_eq!(d2.entries.len(), 2);
        assert_eq!(d2.entries[1].dst, "Стигматы");
        let _ = std::fs::remove_file(&txt_p);

        let json_p = dir.join("hi3_test_json.json");
        std::fs::write(&json_p, r#"{"Valkyrie": "Валькирия"}"#).unwrap();
        let d3 = import_dictionary(&json_p).unwrap();
        assert_eq!(d3.entries.len(), 1);
        assert_eq!(d3.entries[0].dst, "Валькирия");
        let _ = std::fs::remove_file(&json_p);
    }
}
