//! Налаштування: %APPDATA%\STRILA\settings.json (з міграцією з Uluelu та старої Python-версії LiveTranslatorUA).
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_NAME: &str = "STRILA";
/// Версія для показу: «0.1.2 beta».
pub fn version_label() -> String {
    let v = APP_VERSION;
    let core = v.split('-').next().unwrap_or(v);
    if v.contains("beta") { format!("{core} beta") } else { core.to_string() }
}
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Короткий хеш коміту збірки (задається в GitHub Actions через GITHUB_SHA), щоб розрізняти збірки.
pub fn build_id() -> &'static str {
    match option_env!("GITHUB_SHA") {
        Some(sha) if sha.len() >= 7 => &sha[..7],
        _ => "local",
    }
}

/// Спеціальні значення пристроїв (зберігаються в налаштуваннях; показуються локалізовано).
pub const DEV_DEFAULT: &str = "";
pub const DEV_NONE: &str = "-";
pub const DEV_SAME: &str = "=";

pub const BACKEND_GEMINI_KEY: &str = "gemini_key";
pub const BACKEND_VERTEX_ADC: &str = "vertex_adc";
pub const BACKEND_VERTEX_SA: &str = "vertex_sa";
pub const BACKEND_VERTEX_EXPRESS: &str = "vertex_express";

pub fn app_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let p = base.join(APP_NAME);
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn default_output_dir() -> PathBuf {
    dirs::document_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_NAME)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // інтерфейс
    pub ui_lang: String,
    pub dark_theme: bool,
    // підключення
    pub backend: String,
    pub vertex_project: String,
    pub vertex_location: String,
    pub vertex_sa_file: String,
    pub model: String,
    pub api_version: String,
    // мови
    pub source_lang: String,
    pub target_lang: String,
    pub echo_target: bool,
    // сесії
    pub session_strategy: String,
    pub use_compression: bool,
    pub compression_trigger_tokens: u64,
    pub rotate_soft_min: f64,
    pub rotate_hard_min: f64,
    pub overlap_drain_s: f64,
    pub silence_db: f32,
    // аудіо
    pub input_kind: String,
    pub input_device: String,
    pub loopback_device: String,
    pub input_file: String,
    pub file_loop: bool,
    pub file_play_source: bool,
    pub file_source_volume: f32,
    pub input_channel: String,
    pub input_gain_db: f32,
    pub output_device: String,
    pub output_volume: f32,
    pub monitor_device: String,
    pub monitor_volume: f32,
    pub voice_enabled: bool,
    pub max_voice_backlog_s: f32,
    pub max_input_buffer_s: f32,
    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub gate_hang_ms: u64,
    // зворотний переклад
    pub direction: String,
    pub reverse_input_device: String,
    pub reverse_output_device: String,
    pub reverse_monitor_device: String,
    // віртуальний мікрофон: голос перекладу йде у віртуальний кабель, який учасники зустрічі чують як мікрофон
    pub vmic_enabled: bool,
    /// вихід віртуального кабелю (наприклад, «CABLE Input»); порожньо = знайти автоматично
    pub vmic_device: String,
    /// "reverse" = лише зворотний переклад (моє мовлення для співрозмовників), "both" = обидва напрямки
    pub vmic_route: String,
    pub vmic_volume: f32,
    /// передавати в кабель і мій живий голос з мікрофона
    pub vmic_own_voice: bool,
    pub vmic_own_device: String,
    pub vmic_own_volume: f32,
    /// частка мого голосу під час зворотного перекладу (0 = лише переклад)
    pub vmic_own_reverse: f32,
    /// приглушувати мій голос, поки звучить переклад
    pub vmic_duck: bool,
    // плаваюча панель
    pub floating_enabled: bool,
    pub floating_show_rotation: bool,
    pub floating_show_cost: bool,
    pub floating_show_elapsed: bool,
    pub floating_x: f32,
    pub floating_y: f32,
    // субтитри
    pub overlay_enabled: bool,
    pub overlay_font: String,
    pub overlay_font_size: f32,
    pub overlay_bold: bool,
    pub overlay_fg: String,
    pub overlay_text_alpha: f32,
    pub overlay_bg: String,
    pub overlay_bg_alpha: f32,
    pub overlay_outline_px: f32,
    pub overlay_outline_fg: String,
    pub overlay_shadow: bool,
    pub overlay_align: String,
    pub overlay_lines: u32,
    pub overlay_width: f32,
    pub overlay_padding: f32,
    pub overlay_corner: f32,
    pub overlay_line_spacing: f32,
    pub overlay_show_partial: bool,
    pub overlay_partial_dim: bool,
    pub overlay_show_source: bool,
    pub overlay_source_pos: String,
    pub overlay_source_fg: String,
    pub overlay_source_scale: f32,
    pub overlay_clear_after_s: f32,
    pub overlay_x: f32,
    pub overlay_y: f32,
    pub overlay_click_through: bool,
    pub line_timeout_s: f64,
    pub max_line_chars: usize,
    // діалог
    pub output_dir: String,
    pub record_output_wav: bool,
    pub record_input_wav: bool,
    pub export_formats: String,
    // ціни
    pub audio_tokens_per_sec: f64,
    pub price_in_per_m: f64,
    pub price_out_per_m: f64,
    // діагностика / вікно
    pub verbose_log: bool,
    pub window_w: f32,
    pub window_h: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ui_lang: "uk".into(),
            dark_theme: false,
            backend: BACKEND_GEMINI_KEY.into(),
            vertex_project: String::new(),
            vertex_location: "global".into(),
            vertex_sa_file: String::new(),
            model: "gemini-3.5-live-translate-preview".into(),
            api_version: String::new(),
            source_lang: "en".into(),
            target_lang: "uk".into(),
            echo_target: false,
            session_strategy: "overlap".into(),
            use_compression: true,
            compression_trigger_tokens: 0,
            rotate_soft_min: 8.0,
            rotate_hard_min: 9.3,
            overlap_drain_s: 3.0,
            silence_db: -45.0,
            input_kind: "device".into(),
            input_device: DEV_DEFAULT.into(),
            loopback_device: DEV_DEFAULT.into(),
            input_file: String::new(),
            file_loop: false,
            file_play_source: true,
            file_source_volume: 0.35,
            input_channel: "mix".into(),
            input_gain_db: 0.0,
            output_device: DEV_DEFAULT.into(),
            output_volume: 1.0,
            monitor_device: DEV_NONE.into(),
            monitor_volume: 0.7,
            voice_enabled: true,
            max_voice_backlog_s: 6.0,
            max_input_buffer_s: 30.0,
            gate_enabled: false,
            gate_threshold_db: -50.0,
            gate_hang_ms: 1500,
            direction: "forward".into(),
            reverse_input_device: DEV_SAME.into(),
            reverse_output_device: DEV_SAME.into(),
            reverse_monitor_device: DEV_SAME.into(),
            vmic_enabled: false,
            vmic_device: String::new(),
            vmic_route: "reverse".into(),
            vmic_volume: 1.0,
            vmic_own_voice: true,
            vmic_own_device: DEV_DEFAULT.into(),
            vmic_own_volume: 1.0,
            vmic_own_reverse: 0.0,
            vmic_duck: true,
            floating_enabled: true,
            floating_show_rotation: true,
            floating_show_cost: true,
            floating_show_elapsed: false,
            floating_x: -1.0,
            floating_y: -1.0,
            overlay_enabled: true,
            overlay_font: "Segoe UI".into(),
            overlay_font_size: 30.0,
            overlay_bold: true,
            overlay_fg: "#FFFFFF".into(),
            overlay_text_alpha: 1.0,
            overlay_bg: "#101010".into(),
            overlay_bg_alpha: 0.8,
            overlay_outline_px: 0.0,
            overlay_outline_fg: "#000000".into(),
            overlay_shadow: false,
            overlay_align: "center".into(),
            overlay_lines: 2,
            overlay_width: 1200.0,
            overlay_padding: 16.0,
            overlay_corner: 0.0,
            overlay_line_spacing: 4.0,
            overlay_show_partial: true,
            overlay_partial_dim: true,
            overlay_show_source: false,
            overlay_source_pos: "above".into(),
            overlay_source_fg: "#B0B0B0".into(),
            overlay_source_scale: 0.6,
            overlay_clear_after_s: 0.0,
            overlay_x: -1.0,
            overlay_y: -1.0,
            overlay_click_through: false,
            line_timeout_s: 2.5,
            max_line_chars: 140,
            output_dir: default_output_dir().to_string_lossy().into_owned(),
            record_output_wav: false,
            record_input_wav: false,
            export_formats: "html,md,srt".into(),
            audio_tokens_per_sec: 25.0,
            price_in_per_m: 3.50,
            price_out_per_m: 21.00,
            verbose_log: false,
            window_w: 1240.0,
            window_h: 820.0,
        }
    }
}

fn strip_api_suffix(s: &str) -> String {
    // «Назва [WASAPI]» зі старої версії -> «Назва»
    if let Some(i) = s.rfind(" [") {
        if s.ends_with(']') {
            return s[..i].to_string();
        }
    }
    s.to_string()
}

fn migrate_device(s: &str) -> String {
    match s {
        "(вимкнено)" => DEV_NONE.into(),
        "(системний за замовчуванням)" => DEV_DEFAULT.into(),
        "(як у прямому напрямку)" => DEV_SAME.into(),
        other => strip_api_suffix(other.trim_start_matches("🔁 ")),
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        app_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let p = Self::path();
        if let Ok(txt) = std::fs::read_to_string(&p) {
            if let Ok(s) = serde_json::from_str::<Settings>(&txt) {
                return s.sanitised();
            }
        }
        // міграція з Uluelu (попередня назва Rust-версії)
        let prev = dirs::config_dir().unwrap_or_default().join("Uluelu").join("settings.json");
        if let Ok(txt) = std::fs::read_to_string(&prev) {
            if let Ok(mut s) = serde_json::from_str::<Settings>(&txt) {
                let old_docs = dirs::document_dir().unwrap_or_default().join("Uluelu");
                if std::path::Path::new(&s.output_dir) == old_docs {
                    s.output_dir = default_output_dir().to_string_lossy().into_owned();
                }
                log::info!("Налаштування перенесено з {}", prev.display());
                return s.sanitised();
            }
        }
        // міграція з Python-версії (LiveTranslatorUA)
        let old = dirs::config_dir().unwrap_or_default().join("LiveTranslatorUA").join("settings.json");
        if let Ok(txt) = std::fs::read_to_string(&old) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                if let Ok(mut s) = serde_json::from_value::<Settings>(v.clone()) {
                    for f in [&mut s.input_device, &mut s.output_device, &mut s.monitor_device, &mut s.loopback_device,
                              &mut s.reverse_input_device, &mut s.reverse_output_device, &mut s.reverse_monitor_device] {
                        *f = migrate_device(f);
                    }
                    if s.reverse_input_device.is_empty() { s.reverse_input_device = DEV_SAME.into(); }
                    if s.reverse_output_device.is_empty() { s.reverse_output_device = DEV_SAME.into(); }
                    if s.reverse_monitor_device.is_empty() { s.reverse_monitor_device = DEV_SAME.into(); }
                    let transparent = v.get("overlay_transparent_bg").and_then(|x| x.as_bool()).unwrap_or(false);
                    let alpha = v.get("overlay_alpha").and_then(|x| x.as_f64()).unwrap_or(0.85) as f32;
                    s.overlay_bg_alpha = if transparent { 0.0 } else { alpha };
                    s.overlay_x = -1.0;
                    s.overlay_y = -1.0;
                    s.floating_x = -1.0;
                    s.floating_y = -1.0;
                    s.output_dir = default_output_dir().to_string_lossy().into_owned();
                    log::info!("Налаштування перенесено з {}", old.display());
                    return s.sanitised();
                }
            }
        }
        Settings::default()
    }

    fn sanitised(mut self) -> Self {
        if ![BACKEND_GEMINI_KEY, BACKEND_VERTEX_ADC, BACKEND_VERTEX_SA, BACKEND_VERTEX_EXPRESS].contains(&self.backend.as_str()) {
            self.backend = BACKEND_GEMINI_KEY.into();
        }
        if self.output_dir.trim().is_empty() {
            self.output_dir = default_output_dir().to_string_lossy().into_owned();
        }
        self.overlay_lines = self.overlay_lines.clamp(1, 10);
        self.overlay_font_size = self.overlay_font_size.clamp(10.0, 120.0);
        self.overlay_width = self.overlay_width.clamp(300.0, 5000.0);
        self.window_w = self.window_w.clamp(900.0, 5000.0);
        self.window_h = self.window_h.clamp(600.0, 4000.0);
        self
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, p)
    }

    pub fn is_reverse(&self) -> bool {
        self.direction == "reverse"
    }

    /// Налаштування для запуску з урахуванням напрямку.
    pub fn effective(&self) -> Settings {
        let mut e = self.clone();
        if self.is_reverse() {
            std::mem::swap(&mut e.source_lang, &mut e.target_lang);
            if self.reverse_input_device != DEV_SAME {
                e.input_kind = "device".into();
                e.input_device = self.reverse_input_device.clone();
            }
            if self.reverse_output_device != DEV_SAME {
                e.output_device = self.reverse_output_device.clone();
            }
            if self.reverse_monitor_device != DEV_SAME {
                e.monitor_device = self.reverse_monitor_device.clone();
            }
        }
        e
    }

    #[allow(dead_code)]
    pub fn is_vertex(&self) -> bool {
        self.backend != BACKEND_GEMINI_KEY
    }
}

/// Готові стилі субтитрів.
pub struct OverlayPreset {
    pub name_uk: &'static str,
    pub name_en: &'static str,
    pub fg: &'static str,
    pub bg: &'static str,
    pub bg_alpha: f32,
    pub outline_px: f32,
    pub outline_fg: &'static str,
    pub shadow: bool,
    pub bold: bool,
    pub font_size: Option<f32>,
    pub source_fg: &'static str,
}

pub const PRESETS: &[OverlayPreset] = &[
    OverlayPreset { name_uk: "Класичні: біле на темному", name_en: "Classic: white on dark", fg: "#FFFFFF", bg: "#101010",
        bg_alpha: 0.82, outline_px: 0.0, outline_fg: "#000000", shadow: false, bold: true, font_size: None, source_fg: "#B0B0B0" },
    OverlayPreset { name_uk: "Кіно: жовті з обведенням", name_en: "Cinema: yellow with outline", fg: "#FFE14D", bg: "#000000",
        bg_alpha: 0.0, outline_px: 2.5, outline_fg: "#000000", shadow: true, bold: true, font_size: None, source_fg: "#E5E5E5" },
    OverlayPreset { name_uk: "Прозорі: білі з обведенням", name_en: "Transparent: white with outline", fg: "#FFFFFF", bg: "#000000",
        bg_alpha: 0.0, outline_px: 2.5, outline_fg: "#000000", shadow: true, bold: true, font_size: None, source_fg: "#D0D0D0" },
    OverlayPreset { name_uk: "Скло: напівпрозоре тло", name_en: "Glass: translucent background", fg: "#FFFFFF", bg: "#1E293B",
        bg_alpha: 0.45, outline_px: 1.0, outline_fg: "#0F172A", shadow: false, bold: true, font_size: None, source_fg: "#CBD5E1" },
    OverlayPreset { name_uk: "Світлі: темне на білому", name_en: "Light: dark on white", fg: "#111111", bg: "#F7F7F2",
        bg_alpha: 0.92, outline_px: 0.0, outline_fg: "#FFFFFF", shadow: false, bold: false, font_size: None, source_fg: "#555555" },
    OverlayPreset { name_uk: "Проєктор: великі, контрастні", name_en: "Projector: large, high contrast", fg: "#FFFFFF", bg: "#000000",
        bg_alpha: 1.0, outline_px: 0.0, outline_fg: "#000000", shadow: false, bold: true, font_size: Some(46.0), source_fg: "#BBBBBB" },
    OverlayPreset { name_uk: "Хромакей для OBS", name_en: "Chroma key for OBS", fg: "#FFFFFF", bg: "#00B140",
        bg_alpha: 1.0, outline_px: 2.0, outline_fg: "#000000", shadow: false, bold: true, font_size: None, source_fg: "#FFFFFF" },
];

impl Settings {
    pub fn apply_preset(&mut self, p: &OverlayPreset) {
        self.overlay_fg = p.fg.into();
        self.overlay_bg = p.bg.into();
        self.overlay_bg_alpha = p.bg_alpha;
        self.overlay_outline_px = p.outline_px;
        self.overlay_outline_fg = p.outline_fg.into();
        self.overlay_shadow = p.shadow;
        self.overlay_bold = p.bold;
        self.overlay_source_fg = p.source_fg.into();
        self.overlay_text_alpha = 1.0;
        if let Some(fs) = p.font_size {
            self.overlay_font_size = fs;
        }
    }
}

pub fn parse_hex(s: &str) -> [u8; 3] {
    let h = s.trim_start_matches('#');
    if h.len() >= 6 {
        let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(255);
        [p(0), p(2), p(4)]
    } else {
        [255, 255, 255]
    }
}

pub fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_effective() {
        let mut s = Settings::default();
        s.input_kind = "loopback".into();
        s.reverse_output_device = "CABLE Input".into();
        let e = s.effective();
        assert_eq!((e.source_lang.as_str(), e.target_lang.as_str()), ("en", "uk"));
        s.direction = "reverse".into();
        let e = s.effective();
        assert_eq!((e.source_lang.as_str(), e.target_lang.as_str(), e.input_kind.as_str()), ("uk", "en", "loopback"));
        assert_eq!(e.output_device, "CABLE Input");
        s.reverse_input_device = "Headset".into();
        assert_eq!(s.effective().input_kind, "device");
    }
    #[test]
    fn migration_helpers() {
        assert_eq!(migrate_device("(вимкнено)"), DEV_NONE);
        assert_eq!(migrate_device("CABLE Output (VB-Audio Virtual Cable) [WASAPI]"), "CABLE Output (VB-Audio Virtual Cable)");
        assert_eq!(parse_hex("#FFE14D"), [255, 225, 77]);
        assert_eq!(to_hex([1, 2, 255]), "#0102FF");
    }
}
